//! The priced bill (ADR-0007), laid out cell by cell for [`crate::xlsx`] to
//! write: the office's item list row by row, measured quantities as formulas
//! on their blocks of the take-off sheet, an amount on every item, a total
//! under each section, a block of general items, the total, and VAT.
//!
//! Every total is `SUBTOTAL(9, …)` from a row holding no amount (the
//! section's heading) down to `INDEX(F:F,ROW()-1)`, the row just above it. A
//! row the engineer inserts anywhere inside, even right above the total, is
//! counted; a deleted one leaves no `#REF!`; and the total of everything
//! skips the totals inside it. Amounts read quantity and price through
//! `N()`, so "-" or "مشمول" typed in either gives 0, never `#VALUE!`.
//! Quantities and amounts are rounded to two decimals, so the printed figures
//! add up to the halala. Each formula carries the result Excel gives it, for
//! viewers that show results without working them out.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::boq::{Binding, Check, Line, Measure, Part, Setup, TakeOff, natural, take_off};
use crate::items::{BillRow, ItemKey, ItemList, UnitKind, ascii_digit, item_key, item_label, short_text, unit_kind};
use crate::repeats::Repeat;
use crate::{Found, Label, Room};

/// The bill's sheet.
pub const BILL_SHEET: &str = "جدول الكميات";
/// The sheet of take-off blocks the bill's quantities come from.
pub const TAKE_OFF_SHEET: &str = "حصر الكميات";
/// The bill's column headings, A to F.
pub const HEADINGS: [&str; 6] = ["البند", "وصف البند", "الكمية", "الوحدة", "سعر الوحدة", "الإجمالي"];
/// The row [`HEADINGS`] are on; [`Bill::rows`] start under it.
pub const HEADINGS_ROW: u32 = 9;
/// The take-off sheet's column headings, A to I, on its first row.
pub const TAKE_OFF_HEADINGS: [&str; 9] =
    ["رقم البند", "رقم الغرفة", "اسم الغرفة", "القياس", "العدد", "الطول (م)", "المساحة (م²)", "الارتفاع (م)", "الكمية"];
/// Above the engineer's notes, which print nowhere.
pub const NOTES_HEADING: &str = "ملاحظات للمهندس (لا تُطبع)";
/// The VAT rate a new bill starts with, typed in its rate cell.
pub const VAT_RATE: f64 = 0.15;

pub(crate) const GENERAL: &str = "بنود عامة";
const EXTRAS: &str = "بنود مقاسة خارج قائمة البنود";
pub(crate) const VAT: &str = "ضريبة القيمة المضافة";
const WITH_VAT: &str = "الإجمالي شامل ضريبة القيمة المضافة";
const HEADER_LABELS: [&str; 3] = ["المشروع /", "الموقع /", "المرحلة /"];
const FLOOR_LABEL: &str = "الدور /";
const TOTAL_LABEL: &str = "إجمالي تكلفة الأعمال المعمارية:";
const BAND: &str = "الأعمال المعمارية";
/// What an export over this file keeps.
const KEPT: &str = "عند التصدير من جديد إلى هذا الملف يبقى ما كُتب يدويًا في «جدول الكميات»: الأسعار، وكميات البنود التي لا يقيسها البرنامج، والبنود العامة، ونسبة الضريبة، وبيانات المشروع أعلى الجدول. أما ورقة «حصر الكميات» فتُكتب من جديد، فلا يبقى ما يُعدَّل فيها.";
/// What the two highlights of the writer mean ([`crate::xlsx`]).
const RED_CELLS: &str = "الخلية الحمراء في عمود «الإجمالي» معادلتها ناقصة أو كُتب فوقها. والخلية الحمراء في «الكمية» أو «سعر الوحدة» رقم مخزّن كنص فلا يدخل في الإجمالي؛ اكتبه من جديد.";
const BASIS: &str = "أساس الحساب: الكميات المقاسة مقرّبة إلى منزلتين عشريتين، وإجمالي كل بند هو الكمية × سعر الوحدة مقرّبًا إلى منزلتين، والمبالغ بالريال السعودي. المساحة داخل الجدران حتى خطوطها ولا تُخصم الأعمدة داخل الغرفة، والجدران محيط الغرفة ما عدا الحدود المرسومة يدويًا، دون خصم الفتحات (الأبواب والشبابيك). تفصيل كل كمية مقاسة في ورقة «حصر الكميات».";

/// What a cell holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Cell {
    #[default]
    Empty,
    Text(String),
    Number(f64),
    /// A formula, and the result Excel gives it.
    Formula(String, Value),
}

/// A formula's result.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Number(f64),
    Text(String),
}

impl Cell {
    /// `s` as written, or nothing when it is blank.
    pub fn text(s: &str) -> Cell {
        if s.trim().is_empty() { Cell::Empty } else { Cell::Text(s.to_string()) }
    }

    /// The cell as `N()` reads it: its number, else 0.
    pub fn n(&self) -> f64 {
        match self {
            Cell::Number(x) | Cell::Formula(_, Value::Number(x)) => *x,
            _ => 0.0,
        }
    }

    /// What was typed, as the engineer would read it back: "416", "=52*2.5".
    fn typed(&self) -> String {
        match self {
            Cell::Empty => String::new(),
            Cell::Text(s) => s.clone(),
            Cell::Number(x) => format!("{x}"),
            Cell::Formula(f, _) => f.clone(),
        }
    }
}

/// What a row is, which decides how it looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A section of the list: its number and title.
    Section,
    /// A sub-heading of the list.
    Heading,
    /// Words of the list's that price nothing.
    Clause,
    /// An item: quantity, unit, price and amount. `measured` when its
    /// quantity is a formula on its take-off block; otherwise it is typed.
    Item { measured: bool },
    /// A row of general items, typed throughout.
    General,
    /// The heading of the general items, or of the measured items the list
    /// doesn't have.
    Block,
    /// The total of a section or block.
    Subtotal,
    /// The total before VAT.
    Total,
    /// The VAT: its rate and amount.
    Vat,
    /// The total with VAT.
    WithVat,
    /// A take-off block's heading: the item's number, description and unit.
    TakeOffItem,
    /// A room's share of the item, on the take-off sheet.
    Part,
    /// A take-off block's total, which the bill's quantity rounds.
    TakeOffTotal,
    /// The empty row between take-off blocks.
    Blank,
}

/// A row: six cells (A to F) on the bill, nine (A to I) on the take-off
/// sheet, none when blank.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub kind: Kind,
    pub cells: Vec<Cell>,
}

/// Where the general items go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GeneralBlock {
    /// Before the list's first section, as preliminaries come first.
    #[default]
    Top,
    /// After the list's rows, before the total.
    Bottom,
    /// Nowhere.
    None,
}

/// What a bill is laid out for, besides its rooms.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options<'a> {
    /// The drawing's file name, in the source line.
    pub source: &'a str,
    /// The floor it is for, in the header and the source line; may be empty.
    pub floor: &'a str,
    /// When it was exported ("2026-12-09 14:30"), in the source line, so
    /// printed copies can be told apart. The CLI leaves it out.
    pub date: Option<&'a str>,
    /// Room numbers found more than once
    /// ([`crate::repeats::repeated_numbers`]), warned of above the header.
    pub repeats: &'a [Repeat],
    pub general: GeneralBlock,
    /// Where the rooms were measured, in drawing units: x0, y0, x1, y1. The
    /// workbook records it, so what is typed for one floor is never taken
    /// for another's.
    pub area: Option<[f64; 4]>,
    /// What was typed comes from another bill of the drawing, not from a
    /// file this one replaces: a new floor's bill starting with the prices
    /// of the last. That bill's rows that this one hasn't are still in it,
    /// so they aren't reported as lost.
    pub from_other_bill: bool,
}

/// A header value as the workbook records it: without the spaces around
/// it, and no longer than Excel shows of a document property.
fn recorded(value: &str) -> String {
    value.trim().chars().take(255).collect()
}

/// A bill row as what was typed on it is kept: by its number and the kind
/// of its unit, or by its words when it has no number. Never by position,
/// since rows move when the list changes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RowKey {
    pub key: ItemKey,
    pub kind: UnitKind,
}

impl RowKey {
    /// The key of a row with `number` in A, `text` in B and `unit` in D.
    pub fn of(number: &str, text: &str, unit: &str) -> RowKey {
        let key = match item_key(number) {
            // With its letters: 7-1-أ is not 7-1.
            Some(ItemKey::Number(_)) => ItemKey::Number(whole_number(number)),
            // A mark many rows have ("-", "أ"): with the row's words.
            Some(ItemKey::Text(mark)) => ItemKey::Text(joined(&format!("{mark} {text}"))),
            None => ItemKey::Text(joined(text)),
        };
        RowKey { key, kind: unit_kind(unit) }
    }
}

/// An item's number as typed, letters and all, however its digits and
/// separators were typed: "٤-١-أ" and "4.1-أ" are "4-1-أ".
fn whole_number(number: &str) -> String {
    let number: String = number
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '.' | '/' | '–' | '—' => '-',
            c => ascii_digit(c).unwrap_or(c),
        })
        .collect();
    number.trim_end_matches('-').to_string()
}

/// What the engineer typed in the bill being replaced, kept in the new one.
/// `Previous::default()` is a new bill: nothing typed, and VAT at
/// [`VAT_RATE`].
#[derive(Clone, Debug, PartialEq)]
pub struct Previous {
    /// Prices typed in E.
    pub prices: HashMap<RowKey, Cell>,
    /// Quantities typed in C: kept on rows the app doesn't measure.
    pub quantities: HashMap<RowKey, Cell>,
    /// B3 to B6 as they were. A new bill takes the list's values.
    pub header: Option<[Cell; 4]>,
    /// What the item list gave for B3 to B5 when that bill was written
    /// ([`Bill::listed`]): tells a cell the engineer changed or cleared
    /// from one the list filled.
    pub listed: [String; 3],
    /// The general items, A to E as typed.
    pub general: Vec<[Cell; 5]>,
    /// The VAT rate as typed; `None` when the VAT rows were deleted.
    pub vat: Option<Cell>,
}

impl Default for Previous {
    fn default() -> Previous {
        Previous {
            prices: HashMap::new(),
            quantities: HashMap::new(),
            header: None,
            listed: Default::default(),
            general: Vec::new(),
            vat: Some(Cell::Number(VAT_RATE)),
        }
    }
}

/// What a bill took from the one it replaces ([`Previous`]), for the app to
/// say after an export.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Carried {
    /// Rows that kept a typed price.
    pub prices: usize,
    /// Rows the app doesn't measure that kept a typed quantity.
    pub quantities: usize,
    /// Items measured now whose quantity had been typed: the item, and
    /// what was typed. The formula replaced it.
    pub replaced: Vec<(String, String)>,
    /// Rows with a typed price or quantity that are no row of this bill,
    /// by number or words: not kept.
    pub unmatched: Vec<String>,
}

/// The bill and its take-off sheet, cell by cell.
#[derive(Clone, Debug, PartialEq)]
pub struct Bill {
    /// B2, above the header: room numbers found more than once.
    pub warning: Option<String>,
    /// A3:B6, labels and values: the project's three, then the floor.
    pub header: Vec<(String, Cell)>,
    /// What the item list gives for B3 to B5, empty for what it doesn't:
    /// recorded in the workbook for the next export ([`Previous::listed`]).
    pub listed: [String; 3],
    /// B7, beside the total before VAT.
    pub total_label: String,
    /// C7: the total before VAT.
    pub total: Cell,
    /// B8, the band above the headings.
    pub band: String,
    /// From the row under [`HEADINGS_ROW`] to the last total.
    pub rows: Vec<Row>,
    /// In B, a row under the last total: how it was worked out, and from
    /// what. These print.
    pub printed: Vec<String>,
    /// In B under [`NOTES_HEADING`], below what prints: what the engineer
    /// should look at.
    pub notes: Vec<String>,
    /// The take-off sheet under its headings: a block per measured row of
    /// the bill, in the bill's order.
    pub take_off: Vec<Row>,
    /// What was kept of the bill this one replaces.
    pub carried: Carried,
}

impl Bill {
    /// The row (from 1) of `rows[i]`.
    pub fn row(i: usize) -> u32 {
        HEADINGS_ROW + 1 + i as u32
    }

    /// The take-off sheet's row (from 1) of `take_off[i]`.
    pub fn take_off_row(i: usize) -> u32 {
        i as u32 + 2
    }

    /// The row of the total before VAT.
    pub fn total_row(&self) -> u32 {
        self.rows.iter().position(|r| r.kind == Kind::Total).map_or(0, Bill::row)
    }

    /// The first item's row, where pricing starts.
    pub fn first_item(&self) -> Option<u32> {
        self.rows.iter().position(|r| matches!(r.kind, Kind::Item { .. })).map(Bill::row)
    }

    /// The last row that prints: the last of [`Bill::printed`].
    pub fn last_printed(&self) -> u32 {
        Bill::row(self.rows.len()) + self.printed.len() as u32
    }

    /// The row of [`NOTES_HEADING`], with a row between it and what prints.
    pub fn notes_row(&self) -> u32 {
        self.last_printed() + 2
    }
}

/// The bill of `found`'s rooms with `setup`, its item list's rows in order
/// when it has one, else its measured items in order of number. `labels` are
/// the plan's tags, to name those not measured; `previous` is what was typed
/// in the bill being replaced.
pub fn lay_out(found: &Found, labels: &[Label], setup: &Setup, previous: &Previous, options: &Options) -> Bill {
    let take = take_off(found, setup);
    let list = setup.item_list.as_deref();
    let mut l = Layout {
        found,
        previous,
        rows: Vec::new(),
        take_off: Vec::new(),
        retyped: Vec::new(),
        used: HashSet::new(),
        carried: Carried::default(),
    };
    if options.general == GeneralBlock::Top {
        l.general();
    }
    match list {
        Some(list) => l.list(list, &take.lines),
        None => {
            for line in numbered_first(take.lines.iter().collect()) {
                l.extra(line, None);
            }
        }
    }
    if options.general == GeneralBlock::Bottom {
        l.general();
    }

    let label = |s: &str, default: &str| if s.trim().is_empty() { default.to_string() } else { s.to_string() };
    let total_label = label(list.map_or("", |l| l.total_label.as_str()), TOTAL_LABEL);
    let g = l.next();
    l.total(Kind::Total, plain(&total_label), HEADINGS_ROW);
    let total = l.rows[l.rows.len() - 1].cells[5].n();
    if let Some(rate) = &previous.vat {
        let v = l.next();
        let vat = excel_round(total * rate.n(), 2);
        let e = || Cell::Empty;
        let amount = formula(format!("=ROUND(F{g}*N(E{v}),2)"), vat);
        l.push(Kind::Vat, [e(), Cell::text(VAT), e(), e(), rate.clone(), amount]);
        let with = formula(format!("=F{g}+F{v}"), total + vat);
        l.push(Kind::WithVat, [e(), Cell::text(WITH_VAT), e(), e(), e(), with]);
    }

    let listed = list.map_or(&[][..], |l| &l.header[..]);
    let mut header: Vec<(String, Cell)> = HEADER_LABELS
        .iter()
        .enumerate()
        .map(|(i, default)| {
            let (name, value) = listed.get(i).map_or(("", ""), |(n, v)| (n.as_str(), v.as_str()));
            // A cell follows the list until the engineer changes it: what
            // they typed stays, and so does a cell they cleared. One still
            // as the list gave it, or empty when it gave nothing, takes
            // what the list gives now, so a list imported later shows.
            let value = match previous.header.as_ref().map(|old| &old[i]) {
                Some(old) if recorded(&old.typed()) != previous.listed[i] => old.clone(),
                _ => Cell::text(value),
            };
            (label(name, default), value)
        })
        .collect();
    let given = std::array::from_fn(|i| listed.get(i).map_or_else(String::new, |(_, value)| recorded(value)));
    let floor = match (options.floor.trim(), &previous.header) {
        ("", Some(old)) => old[3].clone(),
        (floor, _) => Cell::text(floor),
    };
    let source = source_line(options, &floor.typed(), list);
    header.push((FLOOR_LABEL.to_string(), floor));

    // What was typed on rows this bill doesn't have is said, never
    // dropped in silence.
    let mut unmatched: Vec<&RowKey> =
        previous.prices.keys().chain(previous.quantities.keys()).filter(|key| !l.used.contains(*key)).collect();
    if options.from_other_bill {
        unmatched.clear();
    }
    unmatched.sort_by_cached_key(|key| (matches!(key.key, ItemKey::Text(_)), natural(key.key.as_str())));
    unmatched.dedup();
    let mut carried = l.carried;
    carried.unmatched = unmatched.iter().map(|key| key.key.as_str().to_string()).collect();
    carried.unmatched.dedup();
    carried.replaced = l.retyped.clone();
    let notes = notes(found, labels, setup, &take, &l.retyped, &carried.unmatched);
    Bill {
        warning: repeats_note(options.repeats),
        header,
        listed: given,
        total_label,
        total: formula(format!("=F{g}"), total),
        band: label(list.map_or("", |l| l.band.as_str()), BAND),
        rows: l.rows,
        printed: vec![BASIS.to_string(), source],
        notes,
        take_off: l.take_off,
        carried,
    }
}

/// A section being laid out.
struct Open {
    /// Its heading's row.
    row: u32,
    /// Its index in the list.
    at: usize,
    title: String,
    number: String,
    items: usize,
}

struct Layout<'a> {
    found: &'a Found,
    previous: &'a Previous,
    rows: Vec<Row>,
    take_off: Vec<Row>,
    /// Items measured now whose quantity had been typed: number, and what.
    retyped: Vec<(String, String)>,
    /// The rows of the old bill that are rows of this one.
    used: HashSet<RowKey>,
    carried: Carried,
}

impl Layout<'_> {
    /// The row the next one goes on.
    fn next(&self) -> u32 {
        Bill::row(self.rows.len())
    }

    fn push(&mut self, kind: Kind, cells: [Cell; 6]) {
        self.rows.push(Row { kind, cells: cells.into() });
    }

    /// A row with a quantity and price, and its amount: their product,
    /// rounded.
    fn priced(&mut self, kind: Kind, [a, b, c, d, e]: [Cell; 5]) {
        let r = self.next();
        let amount = formula(format!("=ROUND(N(C{r})*N(E{r}),2)"), excel_round(c.n() * e.n(), 2));
        self.push(kind, [a, b, c, d, e, amount]);
    }

    /// The total, labelled `label`, of the amounts from row `from` (which
    /// holds none) to the row above.
    fn total(&mut self, kind: Kind, label: String, from: u32) {
        let sum: f64 = self
            .rows
            .iter()
            .enumerate()
            .filter(|&(i, r)| Bill::row(i) > from && matches!(r.kind, Kind::Item { .. } | Kind::General))
            .map(|(_, r)| r.cells[5].n())
            .sum();
        let e = Cell::Empty;
        let total = formula(format!("=SUBTOTAL(9,F{from}:INDEX(F:F,ROW()-1))"), sum);
        self.push(kind, [e.clone(), Cell::Text(label), e.clone(), e.clone(), e, total]);
    }

    /// The general items: the rows typed in the bill being replaced, at
    /// least three.
    fn general(&mut self) {
        let from = self.next();
        let e = || Cell::Empty;
        self.push(Kind::Block, [e(), Cell::text(GENERAL), e(), e(), e(), e()]);
        let typed = self.previous.general.clone();
        for i in 0..typed.len().max(3) {
            self.priced(Kind::General, typed.get(i).cloned().unwrap_or_default());
        }
        self.total(Kind::Subtotal, "إجمالي البنود العامة".to_string(), from);
    }

    /// The list's rows in order, a total after each section that has items,
    /// and the measured `lines` it has no row for: at the end of their
    /// section when their number has one, else in a block of their own
    /// after the list.
    fn list(&mut self, list: &ItemList, lines: &[Line]) {
        let mut in_section: BTreeMap<usize, Vec<&Line>> = BTreeMap::new();
        let mut extras: Vec<&Line> = Vec::new();
        for line in lines {
            match (line.binding, list.section_for(line.key.as_str())) {
                (Binding::Bound { .. }, _) => {}
                (Binding::NotInList, Some(section)) => in_section.entry(section).or_default().push(line),
                _ => extras.push(line),
            }
        }
        let mut open: Option<Open> = None;
        let e = || Cell::Empty;
        for (at, row) in list.rows.iter().enumerate() {
            match row {
                BillRow::Section { number, title } => {
                    self.close(open.take(), &mut in_section, list);
                    let row = self.next();
                    open = Some(Open { row, at, title: title.clone(), number: number.clone(), items: 0 });
                    self.push(Kind::Section, [Cell::text(number), Cell::text(title), e(), e(), e(), e()]);
                }
                BillRow::Heading { number, title } => {
                    self.push(Kind::Heading, [Cell::text(number), Cell::text(title), e(), e(), e(), e()]);
                }
                BillRow::Clause { number, text } => {
                    self.push(Kind::Clause, [Cell::text(number), Cell::text(text), e(), e(), e(), e()]);
                }
                BillRow::Item { number, text, unit, price } => {
                    // A whole number is an item of its own, in no section (a
                    // list's last items, after its sections).
                    if matches!(item_key(number), Some(ItemKey::Number(n)) if !n.contains('-')) {
                        self.close(open.take(), &mut in_section, list);
                    }
                    let line = lines.iter().find(|l| l.binding == Binding::Bound { row: at });
                    self.item(line, number, text, unit, *price);
                    if let Some(open) = &mut open {
                        open.items += 1;
                    }
                }
            }
        }
        self.close(open, &mut in_section, list);
        // Every section was closed, so nothing is left; were it, it would
        // still be billed.
        let mut left: Vec<&Line> = in_section.into_values().flatten().collect();
        extras.append(&mut left);
        if !extras.is_empty() {
            let from = self.next();
            self.push(Kind::Block, [e(), Cell::text(EXTRAS), e(), e(), e(), e()]);
            for line in numbered_first(extras) {
                self.extra(line, Some(list));
            }
            self.total(Kind::Subtotal, format!("إجمالي {EXTRAS}"), from);
        }
    }

    /// Ends a section: the measured items the list doesn't have that are
    /// numbered in it, then its total when it has items.
    fn close(&mut self, open: Option<Open>, in_section: &mut BTreeMap<usize, Vec<&Line>>, list: &ItemList) {
        let Some(mut open) = open else { return };
        for line in in_section.remove(&open.at).unwrap_or_default() {
            self.extra(line, Some(list));
            open.items += 1;
        }
        if open.items > 0 {
            let title = plain(&open.title);
            let title = if title.is_empty() { format!("القسم {}", open.number.trim()) } else { title };
            self.total(Kind::Subtotal, format!("إجمالي {title}"), open.row);
        }
    }

    /// An item of the list: measured when `line` is bound to it, else
    /// with its quantity as typed. Its price is the one typed, else the
    /// list's.
    fn item(&mut self, line: Option<&Line>, number: &str, text: &str, unit: &str, price: Option<f64>) {
        let key = RowKey::of(number, text, unit);
        let typed = self.previous.quantities.get(&key).cloned();
        self.used.insert(key.clone());
        let quantity = match line {
            Some(line) => {
                if let Some(typed) = typed {
                    self.retyped.push((number.trim().to_string(), typed.typed()));
                }
                self.measured(line, number, text, unit)
            }
            None => {
                self.carried.quantities += usize::from(typed.is_some());
                match typed {
                    // On the take-off sheet, which is written again without
                    // this item: what it gave stays, not a row of that sheet
                    // that is now another item's.
                    Some(Cell::Formula(f, Value::Number(x))) if f.contains(TAKE_OFF_SHEET) => Cell::Number(x),
                    typed => typed.unwrap_or_default(),
                }
            }
        };
        let price = self.price(key).or(price.map(Cell::Number)).unwrap_or_default();
        let kind = Kind::Item { measured: line.is_some() };
        self.priced(kind, [Cell::text(number), Cell::text(text), quantity, Cell::text(unit), price]);
    }

    /// A measured line the list has no row for, or any line without a
    /// list: its number, its words as the finish wrote them, and the unit
    /// it was measured in.
    fn extra(&mut self, line: &Line, list: Option<&ItemList>) {
        let first = line.texts.first().map_or(line.item.as_str(), String::as_str);
        let (number, mut text) = match &line.key {
            ItemKey::Number(n) => (n.as_str(), item_label(first).to_string()),
            ItemKey::Text(t) => ("", t.clone()),
        };
        if let Binding::UnitDiffers { row } = line.binding
            && let Some(BillRow::Item { unit, .. }) = list.and_then(|l| l.rows.get(row))
        {
            text = format!("{text} (البند في القائمة بوحدة {})", unit.trim());
        }
        let unit = bill_unit(line.unit);
        let key = RowKey::of(number, &text, unit);
        if let Some(typed) = self.previous.quantities.get(&key) {
            self.retyped.push((if number.is_empty() { text.clone() } else { number.to_string() }, typed.typed()));
        }
        self.used.insert(key.clone());
        let quantity = self.measured(line, number, &text, unit);
        let price = self.price(key).unwrap_or_default();
        self.priced(
            Kind::Item { measured: true },
            [Cell::text(number), Cell::text(&text), quantity, Cell::text(unit), price],
        );
    }

    /// The price typed on the old bill's row `key`, which is a row of this
    /// bill.
    fn price(&mut self, key: RowKey) -> Option<Cell> {
        let price = self.previous.prices.get(&key).cloned();
        self.carried.prices += usize::from(price.is_some());
        self.used.insert(key);
        price
    }

    /// `line`'s block on the take-off sheet, headed by the item's `number`,
    /// `description` and `unit`, a row per room in order of number, and its
    /// total; and the bill's quantity, that total rounded.
    fn measured(&mut self, line: &Line, number: &str, description: &str, unit: &str) -> Cell {
        if !self.take_off.is_empty() {
            self.take_off.push(Row { kind: Kind::Blank, cells: Vec::new() });
        }
        let head = Bill::take_off_row(self.take_off.len());
        let mut cells = vec![Cell::Empty; 9];
        cells[0] = Cell::text(number);
        cells[2] = Cell::text(&headline(description, 100));
        cells[3] = Cell::text(unit);
        self.take_off.push(Row { kind: Kind::TakeOffItem, cells });
        let mut parts: Vec<&Part> = line.parts.iter().collect();
        parts.sort_by_cached_key(|p| room_order(&self.found.rooms[p.room]));
        let mut total = 0.0;
        for p in parts {
            let r = Bill::take_off_row(self.take_off.len());
            let room = &self.found.rooms[p.room];
            let mut cells = vec![Cell::Empty; 9];
            cells[1] = Cell::text(&room.number);
            cells[2] = Cell::text(&joined(&room.name));
            cells[4] = Cell::Number(1.0);
            let (how, quantity) = match p.measure {
                Measure::Floor | Measure::Ceiling => {
                    cells[6] = Cell::Number(room.area_m2);
                    let how = if p.measure == Measure::Floor {
                        "أرضية: المساحة"
                    } else {
                        "سقف: المساحة"
                    };
                    (how, format!("=E{r}*G{r}"))
                }
                Measure::Walls { height_m } => {
                    cells[5] = Cell::Number(room.wall_m);
                    cells[7] = Cell::Number(height_m);
                    ("جدران: الطول × الارتفاع", format!("=E{r}*F{r}*H{r}"))
                }
                Measure::WallLength => {
                    cells[5] = Cell::Number(room.wall_m);
                    ("طول الجدران", format!("=E{r}*F{r}"))
                }
            };
            cells[3] = Cell::text(how);
            cells[8] = formula(quantity, p.quantity);
            total += p.quantity;
            self.take_off.push(Row { kind: Kind::Part, cells });
        }
        let t = Bill::take_off_row(self.take_off.len());
        let mut cells = vec![Cell::Empty; 9];
        cells[2] = Cell::text("إجمالي كمية البند");
        cells[8] = formula(format!("=SUM(I{head}:INDEX(I:I,ROW()-1))"), total);
        self.take_off.push(Row { kind: Kind::TakeOffTotal, cells });
        formula(format!("=ROUND('{TAKE_OFF_SHEET}'!$I${t},2)"), excel_round(total, 2))
    }
}

/// Numbered lines first, in order of number, then those named in words;
/// lines of one number in the order given.
fn numbered_first(mut lines: Vec<&Line>) -> Vec<&Line> {
    lines.sort_by_cached_key(|l| (matches!(l.key, ItemKey::Text(_)), natural(l.key.as_str())));
    lines
}

/// A formula giving a number.
fn formula(text: String, value: f64) -> Cell {
    Cell::Formula(text, Value::Number(value))
}

/// Spaces trimmed and joined.
fn joined(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A title as a total names it: one line, without a trailing colon.
fn plain(title: &str) -> String {
    joined(title).trim_end_matches([':', ' ']).to_string()
}

/// The first line of `text`, cut after a word to at most `max` characters,
/// with "…" when anything is left out.
fn headline(text: &str, max: usize) -> String {
    let short = short_text(text, max);
    if short.chars().count() < joined(text).chars().count() { format!("{short} …") } else { short }
}

/// The bill's unit for a measured line's: "م2" or "م.ط".
fn bill_unit(unit: &str) -> &'static str {
    if unit == "m" { "م.ط" } else { "م2" }
}

/// Rooms in order of number ("G-2" before "G-10"), then those with only a
/// name, by name.
fn room_order(room: &Room) -> (bool, Vec<(u64, String)>, String) {
    match room.number.trim() {
        "" => (true, Vec::new(), joined(&room.name)),
        number => (false, natural(number), String::new()),
    }
}

/// The printed line naming what the bill was made from: the drawing, the
/// `floor` in its header, the item list, the app and when.
fn source_line(options: &Options, floor: &str, list: Option<&ItemList>) -> String {
    let mut parts = Vec::new();
    if !options.source.trim().is_empty() {
        parts.push(options.source.trim().to_string());
    }
    match joined(floor) {
        f if f.is_empty() => {}
        f if f.starts_with("الدور") || f.starts_with("دور") => parts.push(f),
        // Right for any name: "الدور: الأرضي", "الدور: السطح".
        f => parts.push(format!("الدور: {f}")),
    }
    if let Some(list) = list {
        parts.push(match list.source.trim() {
            "" => "قائمة البنود".to_string(),
            name => format!("قائمة البنود «{name}»"),
        });
    }
    parts.push(format!("Etqan Toolkit {}", env!("CARGO_PKG_VERSION")));
    if let Some(date) = options.date {
        parts.push(date.to_string());
    }
    format!("المصدر: {}.", parts.join("، "))
}

/// The engineer's notes: what counts towards no item, what the list
/// doesn't match, and how to work the bill.
fn notes(
    found: &Found,
    labels: &[Label],
    setup: &Setup,
    take: &TakeOff,
    retyped: &[(String, String)],
    unmatched: &[String],
) -> Vec<String> {
    let list = setup.item_list.as_deref();
    let outside = format!("«{EXTRAS}»");
    let quoted = |t: &str| format!("«{t}»");
    let mut notes = Vec::new();
    if !take.untyped.is_empty() {
        notes.push(format!("لم يُحدَّد نوع هذه الغرف فلم تدخل في أي بند: {}", take.untyped_rooms(found).join("، ")));
    }
    if !found.untagged.is_empty() {
        let area: f64 = found.untagged.iter().map(|s| s.area_m2).sum();
        notes.push(format!(
            "مساحات مغلقة بلا رقم ولا اسم لم تدخل في أي بند: عددها {} ومجموعها {area:.2} م² (ورقة «مساحات بلا اسم»).",
            found.untagged.len()
        ));
    }
    if let Some(text) = open_note(found, labels) {
        notes.push(text);
    }
    let checks = take.checks(list);
    let lines_of = |want: fn(&Check) -> bool| -> Vec<&Line> {
        checks.iter().filter(|c| want(c)).map(|c| &take.lines[c.line()]).collect()
    };
    for l in lines_of(|c| matches!(c, Check::WrittenTwoWays { .. })) {
        let ways: Vec<String> = l.texts.iter().map(|t| quoted(t)).collect();
        notes.push(format!(
            "كُتب البند {} بأكثر من صيغة في أنواع الغرف ({}) فجُمعت كمياته في سطر واحد.",
            l.key.as_str(),
            ways.join("، ")
        ));
    }
    let missing = numbered_first(lines_of(|c| matches!(c, Check::NotInList { .. } | Check::Unnumbered { .. })));
    if !missing.is_empty() {
        let in_sections = missing
            .iter()
            .filter(|l| {
                l.binding == Binding::NotInList && list.and_then(|list| list.section_for(l.key.as_str())).is_some()
            })
            .count();
        let place = if in_sections == missing.len() {
            "في آخر أقسامها".to_string()
        } else if in_sections == 0 {
            format!("تحت {outside}")
        } else {
            format!("في آخر أقسامها أو تحت {outside}")
        };
        let names: Vec<&str> = missing.iter().map(|l| l.key.as_str()).collect();
        notes.push(format!("بنود مقاسة ليست في قائمة البنود، كُتبت {place}: {}.", names.join("، ")));
    }
    let row_of = |l: &Line| match l.binding {
        Binding::NotAnItem { row } | Binding::UnitDiffers { row } | Binding::Bound { row } => {
            list.and_then(|list| list.rows.get(row))
        }
        _ => None,
    };
    for l in lines_of(|c| matches!(c, Check::NotAnItem { .. })) {
        let what = match row_of(l) {
            Some(BillRow::Section { .. }) => "قسم",
            Some(BillRow::Clause { .. }) => "فقرة وصفية",
            _ => "عنوان فرعي",
        };
        notes.push(format!("الرقم {} {what} في قائمة البنود وليس بندًا، فكُتبت كميته تحت {outside}.", l.key.as_str()));
    }
    for l in lines_of(|c| matches!(c, Check::UnitDiffers { .. })) {
        let unit = match row_of(l) {
            Some(BillRow::Item { unit, .. }) => unit.trim(),
            _ => "",
        };
        let how = if l.unit == "m" { "طولًا" } else { "مساحةً" };
        let mut types: Vec<&str> = Vec::new();
        for p in &l.parts {
            if let Some(t) = setup.type_of(&found.rooms[p.room])
                && !types.contains(&t.name.as_str())
            {
                types.push(&t.name);
            }
        }
        let types: Vec<String> = types.iter().map(|t| quoted(t)).collect();
        let types = match types.len() {
            1 => format!("في نوع الغرفة {}", types[0]),
            _ => format!("في أنواع الغرف {}", types.join("، ")),
        };
        notes.push(format!(
            "البند {} في القائمة بوحدة {unit}، وقيس {how} {types} ({:.2} {})، فكُتب تحت {outside}.",
            l.key.as_str(),
            l.quantity,
            bill_unit(l.unit)
        ));
    }
    for c in &checks {
        if let Check::LabelDiffers { line, text } = *c {
            let l = &take.lines[line];
            let listed = row_of(l).map_or("", BillRow::text);
            notes.push(format!(
                "وصف البند {} في القائمة ({}) لا يشبه ما كُتب في أنواع الغرف ({})؛ تأكّد من الرقم.",
                l.key.as_str(),
                quoted(&headline(listed, 40)),
                quoted(l.texts.get(text).map_or("", String::as_str))
            ));
        }
    }
    if let Some(list) = list {
        let measured = |at: usize| take.lines.iter().any(|l| l.binding == Binding::Bound { row: at });
        let unmeasured: Vec<&str> = list
            .rows
            .iter()
            .enumerate()
            .filter_map(|(at, r)| match r {
                BillRow::Item { unit, .. } if !measured(at) => Some(unit.as_str()),
                _ => None,
            })
            .collect();
        if !unmeasured.is_empty() {
            let lumps = if unmeasured.iter().any(|u| unit_kind(u) == UnitKind::Lump) {
                " لبنود المقطوعية اكتب 1 في الكمية والمبلغ في سعر الوحدة."
            } else {
                ""
            };
            notes.push(format!("عدد البنود التي لم يقسها البرنامج: {}، وتُكتب كمياتها يدويًا.{lumps}", unmeasured.len()));
        }
    }
    if !unmatched.is_empty() {
        notes.push(format!(
            "صفوف كُتب فيها سعر أو كمية في الملف السابق ولا تطابق أي صف هنا، فلم تُنقل: {}.",
            unmatched.join("، ")
        ));
    }
    for (number, typed) in retyped {
        let typed = crate::rtl::formula(typed);
        notes.push(format!("أُعيدت معادلة الكمية في البند {number}، وكانت مكتوبة يدويًا: {typed}."));
    }
    notes.push(KEPT.to_string());
    let from = if list.is_some() { " من القسم نفسه" } else { "" };
    notes.push(format!(
        "لإضافة بند: انسخ صفًا كاملًا{from} ثم اختر «إدراج الخلايا المنسوخة»، فتُنسخ معادلة الإجمالي معه، ثم اكتب فوق المنسوخ رقم البند ووصفه وكميته وسعره."
    ));
    notes.push(RED_CELLS.to_string());
    if list.is_none() {
        notes.push("لا توجد قائمة بنود: الأوصاف كما كُتبت في أنواع الغرف ولا تظهر الأقسام.".to_string());
    }
    notes
}

/// The warning for room numbers found more than once ([`crate::repeats`]),
/// which may be rooms counted twice.
pub(crate) fn repeats_note(repeats: &[Repeat]) -> Option<String> {
    let numbers: Vec<&str> = repeats.iter().map(|r| r.number.as_str()).collect();
    let list = crate::repeats::number_list(&numbers, " إلى ", "، ", "، ");
    let times = if repeats.iter().all(|r| r.times == 2) { "مرتين" } else { "أكثر من مرة" };
    match repeats.len() {
        0 => None,
        1 => Some(format!("تنبيه: ظهر رقم الغرفة {list} {times} عند القياس، فقد تكون الغرفة محسوبة {times}.")),
        _ => Some(format!("تنبيه: ظهرت أرقام الغرف {list} {times} عند القياس، فقد تكون بعض الغرف محسوبة {times}.")),
    }
}

/// The note on tags that weren't measured: said, never dropped, with why.
pub(crate) fn open_note(found: &Found, labels: &[Label]) -> Option<String> {
    let open: Vec<&str> = found.open_tags.iter().filter_map(|&i| labels.get(i)).map(|l| l.text.trim()).collect();
    // Detection stopped at lines packed like hatching: only the engineer's
    // outlines were measured, and an outline isn't missing around these.
    let why = if found.crowded {
        "خطوط الجدران متراصة كالتهشير"
    } else {
        "حدودها غير مغلقة"
    };
    (!open.is_empty()).then(|| format!("لم تُقَس هذه الغرف لأن {why}: {}", open.join("، ")))
}

/// `x` rounded to `digits` decimals as Excel's ROUND does it: first to the
/// 15 significant digits Excel works in, then half away from zero. So
/// 13325.9 × 0.15, which is 1998.8849999999998 in binary, gives 1998.89, as
/// in Excel, where rounding the binary value gives 1998.88.
pub fn excel_round(x: f64, digits: i32) -> f64 {
    if x == 0.0 {
        return 0.0;
    }
    if !x.is_finite() {
        return x;
    }
    let fifteen = format!("{:.14e}", x.abs());
    let (mantissa, exp) = fifteen.split_once('e').unwrap_or((&fifteen, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let figures: Vec<u64> = mantissa.bytes().filter(u8::is_ascii_digit).map(|b| u64::from(b - b'0')).collect();
    // How many of the 15 figures are kept.
    let keep = exp + 1 + digits;
    let magnitude = if keep >= figures.len() as i32 {
        format!("{mantissa}e{exp}").parse().unwrap_or(x.abs())
    } else if keep < 0 {
        0.0
    } else {
        let keep = keep as usize;
        let n = figures[..keep].iter().fold(0, |n, d| n * 10 + d) + u64::from(figures[keep] >= 5);
        format!("{n}e{}", -digits).parse().unwrap_or(0.0)
    };
    if magnitude == 0.0 {
        0.0
    } else if x < 0.0 {
        -magnitude
    } else {
        magnitude
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::Space;
    use crate::boq::{Finish, RoomType};

    fn room(number: &str, name: &str, area_m2: f64, wall_m: f64) -> Room {
        Room { number: number.into(), name: name.into(), area_m2, perimeter_m: wall_m, wall_m, ..Room::default() }
    }

    fn section(number: &str, title: &str) -> BillRow {
        BillRow::Section { number: number.into(), title: title.into() }
    }

    fn item(number: &str, text: &str, unit: &str) -> BillRow {
        BillRow::Item { number: number.into(), text: text.into(), unit: unit.into(), price: None }
    }

    /// A short list shaped like the office's: sections with clauses, one
    /// with clauses only, a sub-heading, counted and lump items, and an
    /// item numbered as a whole number after the sections.
    fn list() -> ItemList {
        ItemList {
            source: "list.xlsx".into(),
            sheet: "bill".into(),
            header: vec![
                ("المشروع  /".into(), "مبنى تجريبي".into()),
                ("الموقع     /".into(), "".into()),
                ("المرحلة   /".into(), "الأولى".into()),
            ],
            total_label: "إجمالي تكلفة الاعمال المعمارية:".into(),
            band: "الأعمال المعمارية".into(),
            rows: vec![
                section("1", "أعمال اللياسة"),
                BillRow::Clause {
                    number: "-".into(), text: "تشمل الأسعار المواد والعمالة".into()
                },
                item("1-1", "لياسة داخلية للجدران\nبمونة الأسمنت والرمل", "م2"),
                item("1-2", "لياسة خارجية", "م2"),
                section("2", "أعمال العزل"),
                BillRow::Clause { number: "".into(), text: "يعزل السطح حسب المواصفات".into() },
                section("4", "أعمال تبليط الأرضيات"),
                item("4-1", "توريد وتركيب بلاط تيرازو", "م2"),
                item("4-2", "وزرة رخام", "م.ط"),
                section("7", "الأبواب :"),
                BillRow::Heading { number: "7-1".into(), title: "الأبواب المعدنية :".into() },
                item("7-1-1", "باب حديد", "عدد"),
                item("7-1-2", "أقفال الأبواب", "مقطوعة"),
                item("11", "تنظيف الموقع", "مقطوعية"),
            ],
            issues: vec![],
        }
    }

    /// Two rooms finished alike: walls plastered 3 m up, floors tiled.
    fn setup(finishes: &[(&str, Measure)], list: Option<ItemList>) -> (Found, Setup) {
        let found = Found {
            rooms: vec![room("G-10", "مكتب", 20.0, 18.0), room("G-2", "ممر", 10.0, 13.0)],
            ..Found::default()
        };
        let mut setup = Setup { item_list: list.map(Arc::new), ..Setup::default() };
        let finishes = finishes.iter().map(|&(item, measure)| Finish { item: item.into(), measure }).collect();
        setup.types.push(RoomType { name: "غرفة".into(), finishes });
        for number in ["G-10", "G-2"] {
            setup.assign.insert(number.into(), "غرفة".into());
        }
        (found, setup)
    }

    const PLASTER_AND_TILES: [(&str, Measure); 2] =
        [("1-1 لياسة", Measure::Walls { height_m: 3.0 }), ("4-1 بلاط", Measure::Floor)];

    fn bill(found: &Found, setup: &Setup, previous: &Previous) -> Bill {
        lay_out(found, &[], setup, previous, &Options { source: "D01.dwg", ..Options::default() })
    }

    /// The row on `row` (from 1).
    fn at(bill: &Bill, row: u32) -> &Row {
        &bill.rows[(row - HEADINGS_ROW - 1) as usize]
    }

    fn texts(row: &Row) -> Vec<String> {
        row.cells
            .iter()
            .map(|c| match c {
                Cell::Empty => String::new(),
                Cell::Text(s) => s.clone(),
                Cell::Number(x) => format!("{x}"),
                Cell::Formula(f, _) => f.clone(),
            })
            .collect()
    }

    fn cached(cell: &Cell) -> f64 {
        match cell {
            Cell::Formula(_, Value::Number(x)) => *x,
            other => panic!("not a formula: {other:?}"),
        }
    }

    fn price(number: &str, unit: &str, value: Cell) -> (RowKey, Cell) {
        (RowKey::of(number, "", unit), value)
    }

    #[test]
    fn rows_follow_the_list_with_a_subtotal_per_section() {
        let (found, setup) = setup(&PLASTER_AND_TILES, Some(list()));
        let bill = bill(&found, &setup, &Previous::default());
        let kinds: Vec<(Kind, String, String)> = bill
            .rows
            .iter()
            .map(|r| {
                let t = texts(r);
                (r.kind, t[0].clone(), t[1].clone())
            })
            .collect();
        let item = |measured| Kind::Item { measured };
        let expected = [
            (Kind::Block, "", "بنود عامة"),
            (Kind::General, "", ""),
            (Kind::General, "", ""),
            (Kind::General, "", ""),
            (Kind::Subtotal, "", "إجمالي البنود العامة"),
            (Kind::Section, "1", "أعمال اللياسة"),
            (Kind::Clause, "-", "تشمل الأسعار المواد والعمالة"),
            (item(true), "1-1", "لياسة داخلية للجدران\nبمونة الأسمنت والرمل"),
            (item(false), "1-2", "لياسة خارجية"),
            (Kind::Subtotal, "", "إجمالي أعمال اللياسة"),
            // Clauses only: no total.
            (Kind::Section, "2", "أعمال العزل"),
            (Kind::Clause, "", "يعزل السطح حسب المواصفات"),
            (Kind::Section, "4", "أعمال تبليط الأرضيات"),
            (item(true), "4-1", "توريد وتركيب بلاط تيرازو"),
            (item(false), "4-2", "وزرة رخام"),
            (Kind::Subtotal, "", "إجمالي أعمال تبليط الأرضيات"),
            (Kind::Section, "7", "الأبواب :"),
            (Kind::Heading, "7-1", "الأبواب المعدنية :"),
            (item(false), "7-1-1", "باب حديد"),
            (item(false), "7-1-2", "أقفال الأبواب"),
            // The colon is dropped from the total's title.
            (Kind::Subtotal, "", "إجمالي الأبواب"),
            // An item of its own: counted only in the total.
            (item(false), "11", "تنظيف الموقع"),
            (Kind::Total, "", "إجمالي تكلفة الاعمال المعمارية"),
            (Kind::Vat, "", "ضريبة القيمة المضافة"),
            (Kind::WithVat, "", "الإجمالي شامل ضريبة القيمة المضافة"),
        ];
        let expected: Vec<(Kind, String, String)> =
            expected.iter().map(|&(k, a, b)| (k, a.to_string(), b.to_string())).collect();
        assert_eq!(kinds, expected);
        // The cursor starts on the list's first price, not the general items'.
        assert_eq!(bill.first_item(), Some(17));
        assert_eq!(bill.total_row(), 32);
        // Units as the list writes them.
        assert_eq!(texts(at(&bill, 28))[3], "عدد");
        assert_eq!(texts(at(&bill, 24))[3], "م.ط");
    }

    #[test]
    fn totals_are_insert_safe_formulas() {
        let (found, setup) = setup(&PLASTER_AND_TILES, Some(list()));
        let previous = Previous {
            prices: HashMap::from([
                price("1-1", "م2", Cell::Number(5.0)),
                price("4-1", "م2", Cell::Number(10.0)),
                price("11", "مقطوعية", Cell::Number(50.0)),
            ]),
            quantities: HashMap::from([price("11", "مقطوعية", Cell::Number(1.0))]),
            ..Previous::default()
        };
        let bill = bill(&found, &setup, &previous);
        let f = |row: u32| texts(at(&bill, row))[5].clone();
        assert_eq!(f(11), "=ROUND(N(C11)*N(E11),2)");
        assert_eq!(f(14), "=SUBTOTAL(9,F10:INDEX(F:F,ROW()-1))", "the general items, from their heading");
        assert_eq!(f(17), "=ROUND(N(C17)*N(E17),2)");
        assert_eq!(f(19), "=SUBTOTAL(9,F15:INDEX(F:F,ROW()-1))", "section 1, from its heading");
        assert_eq!(f(25), "=SUBTOTAL(9,F22:INDEX(F:F,ROW()-1))", "section 4");
        assert_eq!(f(32), "=SUBTOTAL(9,F9:INDEX(F:F,ROW()-1))", "everything, from the headings");
        assert_eq!(f(33), "=ROUND(F32*N(E33),2)");
        assert_eq!(f(34), "=F32+F33");
        assert_eq!(bill.total, formula("=F32".into(), 815.0));
        // Walls: (18 + 13) × 3 = 93 m² at 5; floors 30 m² at 10; a lump of 50.
        let value = |row: u32| cached(&at(&bill, row).cells[5]);
        assert_eq!([value(17), value(19), value(23), value(25), value(31)], [465.0, 465.0, 300.0, 300.0, 50.0]);
        assert_eq!([value(32), value(33), value(34)], [815.0, 122.25, 937.25]);
        assert_eq!(cached(&bill.total), 815.0);
        assert_eq!(at(&bill, 33).cells[4], Cell::Number(VAT_RATE));
    }

    #[test]
    fn amounts_ignore_text_in_quantity_and_price() {
        let (found, setup) = setup(&PLASTER_AND_TILES, Some(list()));
        let previous = Previous {
            prices: HashMap::from([
                price("7-1-1", "عدد", Cell::text("مشمول")),
                price("7-1-2", "مقطوعة", Cell::Number(300.0)),
            ]),
            quantities: HashMap::from([
                price("7-1-1", "عدد", Cell::Number(4.0)),
                price("7-1-2", "مقطوعة", Cell::text("-")),
            ]),
            general: vec![
                [Cell::Empty, Cell::text("تجهيز الموقع"), Cell::Number(1.0), Cell::text("مقطوعة"), Cell::Number(50.0)],
                // 2.675 is 2.67499… in binary: Excel's ROUND still gives 2.68.
                [Cell::Empty, Cell::text("أعمال إضافية"), Cell::Number(2.675), Cell::text("م2"), Cell::Number(1.0)],
            ],
            ..Previous::default()
        };
        let bill = bill(&found, &setup, &previous);
        for row in [28, 29] {
            assert_eq!(texts(at(&bill, row))[5], format!("=ROUND(N(C{row})*N(E{row}),2)"));
            assert_eq!(cached(&at(&bill, row).cells[5]), 0.0, "row {row}");
        }
        assert_eq!(at(&bill, 28).cells[2], Cell::Number(4.0), "the count as typed");
        assert_eq!(at(&bill, 29).cells[2], Cell::text("-"));
        // Typed general items keep their words and add up; a third row is
        // left for typing.
        assert_eq!(texts(at(&bill, 11))[..5], ["", "تجهيز الموقع", "1", "مقطوعة", "50"]);
        assert_eq!(cached(&at(&bill, 11).cells[5]), 50.0);
        assert_eq!(cached(&at(&bill, 12).cells[5]), 2.68);
        assert_eq!(texts(at(&bill, 13))[..5], ["", "", "", "", ""]);
        assert!((cached(&at(&bill, 14).cells[5]) - 52.68).abs() < 1e-9);
    }

    #[test]
    fn numbered_extras_end_their_section_others_go_last() {
        let finishes = [
            ("4-1 بلاط", Measure::Floor),
            ("4-9 نعلة", Measure::WallLength),
            ("12-1 كسوة", Measure::Floor),
            ("وزرة خشب", Measure::WallLength),
            ("7-1 باب", Measure::Floor),
            ("4-2 وزرة", Measure::Walls { height_m: 0.1 }),
        ];
        let (found, setup) = setup(&finishes, Some(list()));
        let bill = bill(&found, &setup, &Previous::default());
        let rows: Vec<(Kind, Vec<String>)> = bill.rows.iter().map(|r| (r.kind, texts(r))).collect();
        let find = |a: &str, b: &str| rows.iter().position(|(_, t)| t[0] == a && t[1] == b).map(Bill::row);
        // 4-9 has a section: last in it, before its total, in metres.
        let nine = find("4-9", "نعلة").unwrap();
        assert_eq!(find("4-2", "وزرة رخام"), Some(nine - 1), "the list's 4-2 stays for typing");
        assert_eq!(at(&bill, nine).kind, Kind::Item { measured: true });
        assert_eq!(texts(at(&bill, nine))[3], "م.ط");
        assert_eq!(texts(at(&bill, nine + 1))[1], "إجمالي أعمال تبليط الأرضيات");
        // The rest under their own heading after the list, numbered first,
        // with their own total.
        let heading = find("", "بنود مقاسة خارج قائمة البنود").unwrap();
        assert_eq!(find("11", "تنظيف الموقع"), Some(heading - 1));
        let block: Vec<[String; 2]> = (heading + 1..heading + 6)
            .map(|r| {
                let t = texts(at(&bill, r));
                [t[0].clone(), t[1].clone()]
            })
            .collect();
        assert_eq!(
            block,
            [
                ["4-2".to_string(), "وزرة (البند في القائمة بوحدة م.ط)".to_string()],
                ["7-1".into(), "باب".into()],
                ["12-1".into(), "كسوة".into()],
                ["".into(), "وزرة خشب".into()],
                ["".into(), "إجمالي بنود مقاسة خارج قائمة البنود".into()],
            ]
        );
        assert_eq!(texts(at(&bill, heading + 1))[3], "م2", "in the unit it was measured in");
        assert_eq!(at(&bill, heading + 6).kind, Kind::Total);
        // Nothing measured goes unpriced: the total adds every measured row.
        let measured: f64 =
            bill.rows.iter().filter(|r| r.kind == (Kind::Item { measured: true })).map(|r| cached(&r.cells[2])).sum();
        let take = take_off(&found, &setup);
        let all: f64 = take.lines.iter().map(|l| excel_round(l.quantity, 2)).sum();
        assert!((measured - all).abs() < 1e-9 && take.lines.len() == 6, "{measured} {all}");
        let notes = bill.notes.join("\n");
        assert!(notes.contains("بنود مقاسة ليست في قائمة البنود، كُتبت في آخر أقسامها أو تحت «بنود مقاسة خارج قائمة البنود»: 4-9، 12-1، وزرة خشب."), "{notes}");
        assert!(notes.contains(
            "الرقم 7-1 عنوان فرعي في قائمة البنود وليس بندًا، فكُتبت كميته تحت «بنود مقاسة خارج قائمة البنود»."
        ));
        assert!(notes.contains("البند 4-2 في القائمة بوحدة م.ط، وقيس مساحةً في نوع الغرفة «غرفة» (3.10 م2)، فكُتب تحت «بنود مقاسة خارج قائمة البنود»."));
    }

    #[test]
    fn counts_and_lump_sums_are_left_blank() {
        let (found, setup) = setup(&PLASTER_AND_TILES, Some(list()));
        let bill = bill(&found, &setup, &Previous::default());
        for (row, number) in [(28, "7-1-1"), (29, "7-1-2"), (31, "11")] {
            let r = at(&bill, row);
            assert_eq!((r.kind, texts(r)[0].as_str()), (Kind::Item { measured: false }, number));
            assert_eq!(r.cells[2], Cell::Empty, "{number}: no 1 that would charge a lump once per floor");
        }
        let notes = bill.notes.join("\n");
        assert!(
            notes.contains(
                "عدد البنود التي لم يقسها البرنامج: 5، وتُكتب كمياتها يدويًا. لبنود المقطوعية اكتب 1 في الكمية والمبلغ في سعر الوحدة."
            ),
            "{notes}"
        );
        // A list without lump sums needs no word on them.
        let mut counted = list();
        counted.rows.retain(|r| !matches!(r, BillRow::Item { unit, .. } if unit_kind(unit) == UnitKind::Lump));
        let (found, setup) = self::setup(&PLASTER_AND_TILES, Some(counted));
        let bill = self::bill(&found, &setup, &Previous::default());
        assert!(bill.notes.contains(&"عدد البنود التي لم يقسها البرنامج: 3، وتُكتب كمياتها يدويًا.".to_string()));
    }

    #[test]
    fn prices_come_from_the_old_bill_then_the_list() {
        let mut list = list();
        for row in &mut list.rows {
            if let BillRow::Item { number, price, .. } = row {
                *price = match number.as_str() {
                    "1-1" => Some(12.0),
                    "4-1" => Some(30.0),
                    _ => None,
                };
            }
        }
        let (found, setup) = setup(&PLASTER_AND_TILES, Some(list));
        let previous = Previous {
            // Typed as ٤-١ in the old bill: the same item.
            prices: HashMap::from([price("٤-١", "م2", Cell::Number(25.0))]),
            quantities: HashMap::from([price("4-1", "م2", Cell::Number(416.0)), price("1-2", "م2", Cell::Number(7.0))]),
            ..Previous::default()
        };
        let bill = bill(&found, &setup, &previous);
        let e = |row: u32| at(&bill, row).cells[4].clone();
        assert_eq!([e(17), e(18), e(23)], [Cell::Number(12.0), Cell::Empty, Cell::Number(25.0)]);
        // A typed quantity stays where the app measures nothing; where it
        // measures now, its formula is back, and the notes say so.
        assert_eq!(at(&bill, 18).cells[2], Cell::Number(7.0));
        assert!(texts(at(&bill, 23))[2].starts_with("=ROUND('حصر الكميات'!"));
        assert!(bill.notes.contains(&"أُعيدت معادلة الكمية في البند 4-1، وكانت مكتوبة يدويًا: 416.".to_string()));
        // A typed formula that names a sheet is closed in, to be drawn whole.
        let typed = "=ROUND('حصر الكميات'!$I$5,2)*1.05";
        let previous = Previous {
            quantities: HashMap::from([price("4-1", "م2", Cell::Formula(typed.into(), Value::Number(31.5)))]),
            ..Previous::default()
        };
        let closed = crate::rtl::formula(typed);
        assert!(closed.starts_with('\u{202A}'));
        let note = format!("أُعيدت معادلة الكمية في البند 4-1، وكانت مكتوبة يدويًا: {closed}.");
        assert!(self::bill(&found, &setup, &previous).notes.contains(&note));
        // No old bill: the list's prices.
        let fresh = super::lay_out(&found, &[], &setup, &Previous::default(), &Options::default());
        assert_eq!(at(&fresh, 23).cells[4], Cell::Number(30.0));
    }

    #[test]
    fn the_header_comes_from_the_old_bill_then_the_list() {
        let (found, setup) = setup(&PLASTER_AND_TILES, Some(list()));
        let options = Options { floor: "الأرضي", ..Options::default() };
        let bill = lay_out(&found, &[], &setup, &Previous::default(), &options);
        let header: Vec<(String, Cell)> = vec![
            ("المشروع  /".into(), Cell::text("مبنى تجريبي")),
            ("الموقع     /".into(), Cell::Empty),
            ("المرحلة   /".into(), Cell::text("الأولى")),
            ("الدور /".into(), Cell::text("الأرضي")),
        ];
        assert_eq!(bill.header, header);
        assert_eq!(bill.total_label, "إجمالي تكلفة الاعمال المعمارية:");
        assert_eq!(bill.band, "الأعمال المعمارية");
        // The list's own values are recorded, whatever ends up in the cells.
        assert_eq!(bill.listed, ["مبنى تجريبي", "", "الأولى"]);
        // What was typed wins over the list, and a cell left empty takes
        // the list's value when the list gave nothing for it before; the
        // floor asked for wins over the old one, which stays when none is
        // given.
        let old = [Cell::text("مشروع آخر"), Cell::text("الرياض"), Cell::Empty, Cell::text("الأول")];
        let previous = Previous { header: Some(old.clone()), ..Previous::default() };
        let values = |previous: &Previous, options: &Options| -> Vec<Cell> {
            lay_out(&found, &[], &setup, previous, options).header.into_iter().map(|(_, v)| v).collect()
        };
        assert_eq!(
            values(&previous, &options),
            [old[0].clone(), old[1].clone(), Cell::text("الأولى"), Cell::text("الأرضي")]
        );
        assert_eq!(values(&previous, &Options::default())[3], Cell::text("الأول"));
        // A cell the engineer cleared stays cleared: the old bill records
        // that the list had filled it.
        let listed = ["مبنى تجريبي".to_string(), String::new(), "الأولى".to_string()];
        let cleared = Previous { listed: listed.clone(), ..previous.clone() };
        let bill = lay_out(&found, &[], &setup, &cleared, &options);
        assert_eq!(bill.header[2].1, Cell::Empty);
        assert_eq!(bill.listed, listed, "and the next export knows it too");
        // A cell still as an older list gave it follows the list; the
        // engineer's own words beside it stay.
        let old = [Cell::text(" مبنى قديم"), Cell::text("الرياض"), Cell::text("الثانية"), Cell::Empty];
        let listed = ["مبنى قديم".to_string(), String::new(), "الأولى".to_string()];
        let previous = Previous { header: Some(old.clone()), listed, ..Previous::default() };
        assert_eq!(
            values(&previous, &options),
            [Cell::text("مبنى تجريبي"), old[1].clone(), old[2].clone(), Cell::text("الأرضي")]
        );
        // A long value is compared as it was recorded.
        let long = "م".repeat(300);
        let mut renamed = setup.clone();
        Arc::make_mut(renamed.item_list.as_mut().unwrap()).header[0].1 = long.clone();
        let first = lay_out(&found, &[], &renamed, &Previous::default(), &options);
        assert_eq!(first.listed[0].chars().count(), 255);
        let previous = Previous {
            header: Some([Cell::Empty, Cell::Empty, Cell::text("الأولى"), Cell::Empty]),
            listed: first.listed.clone(),
            ..Previous::default()
        };
        assert_eq!(lay_out(&found, &[], &renamed, &previous, &options).header[0].1, Cell::Empty);
        let previous =
            Previous { header: Some([Cell::text(&long), Cell::Empty, Cell::Empty, Cell::Empty]), ..previous };
        assert_eq!(lay_out(&found, &[], &setup, &previous, &options).header[0].1, Cell::text("مبنى تجريبي"));
        // Without a list, the office's labels.
        let (found, setup) = self::setup(&PLASTER_AND_TILES, None);
        let bill = lay_out(&found, &[], &setup, &Previous::default(), &Options::default());
        let labels: Vec<&str> = bill.header.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(labels, ["المشروع /", "الموقع /", "المرحلة /", "الدور /"]);
        assert_eq!(bill.listed, ["", "", ""]);
        assert_eq!(
            (bill.total_label.as_str(), bill.band.as_str()),
            ("إجمالي تكلفة الأعمال المعمارية:", "الأعمال المعمارية")
        );
    }

    #[test]
    fn vat_follows_the_grand_total_and_can_be_left_out() {
        let (found, setup) = setup(&PLASTER_AND_TILES, Some(list()));
        let prices = HashMap::from([price("4-1", "م2", Cell::Number(10.0))]);
        let bill = bill(&found, &setup, &Previous { prices: prices.clone(), ..Previous::default() });
        let g = bill.total_row();
        assert_eq!(bill.rows.len() as u32, g + 2 - HEADINGS_ROW, "two rows after the total");
        assert_eq!(cached(&at(&bill, g + 1).cells[5]), 45.0);
        assert_eq!(cached(&at(&bill, g + 2).cells[5]), 345.0);
        // Deleted once, they stay deleted; a typed rate is kept.
        let without =
            self::bill(&found, &setup, &Previous { prices: prices.clone(), vat: None, ..Previous::default() });
        assert_eq!(without.rows.last().unwrap().kind, Kind::Total);
        assert_eq!(cached(&without.total), 300.0);
        let five = Previous { prices, vat: Some(Cell::Number(0.05)), ..Previous::default() };
        let bill = self::bill(&found, &setup, &five);
        assert_eq!(at(&bill, g + 1).cells[4], Cell::Number(0.05));
        assert_eq!(cached(&at(&bill, g + 1).cells[5]), 15.0);
    }

    #[test]
    fn the_general_block_can_go_last_or_be_left_out() {
        let (found, setup) = setup(&PLASTER_AND_TILES, Some(list()));
        let lay =
            |general| lay_out(&found, &[], &setup, &Previous::default(), &Options { general, ..Options::default() });
        let bottom = lay(GeneralBlock::Bottom);
        assert_eq!(bottom.rows[0].kind, Kind::Section);
        let g = bottom.total_row();
        assert_eq!(texts(at(&bottom, g - 1))[1], "إجمالي البنود العامة");
        assert_eq!(texts(at(&bottom, g - 5))[1], "بنود عامة");
        let none = lay(GeneralBlock::None);
        assert!(none.rows.iter().all(|r| r.kind != Kind::General && r.kind != Kind::Block));
        assert_eq!(none.first_item(), Some(12));
    }

    #[test]
    fn without_a_list_rows_follow_the_take_off() {
        let finishes = [
            ("وزرة خشب", Measure::WallLength),
            ("4-1 بلاط", Measure::Floor),
            ("1-1 لياسة", Measure::Walls { height_m: 3.0 }),
            ("4-1 بلاط", Measure::WallLength),
        ];
        let (found, setup) = setup(&finishes, None);
        let bill = bill(&found, &setup, &Previous::default());
        let rows: Vec<[String; 4]> = bill.rows[5..9]
            .iter()
            .map(|r| {
                let t = texts(r);
                [t[0].clone(), t[1].clone(), t[3].clone(), format!("{}", cached(&r.cells[2]))]
            })
            .collect();
        // In order of number, words last; an area and a length of one number
        // apart; quantities rounded.
        assert_eq!(
            rows,
            [
                ["1-1", "لياسة", "م2", "93"],
                ["4-1", "بلاط", "م2", "30"],
                ["4-1", "بلاط", "م.ط", "31"],
                ["", "وزرة خشب", "م.ط", "31"],
            ]
            .map(|r| r.map(String::from))
        );
        assert!(bill.rows[5..9].iter().all(|r| r.kind == Kind::Item { measured: true }));
        assert!(
            bill.rows
                .iter()
                .all(|r| !matches!(r.kind, Kind::Section | Kind::Subtotal) || texts(r)[1] == "إجمالي البنود العامة")
        );
        assert_eq!(bill.rows[9].kind, Kind::Total);
        assert_eq!(bill.rows[9].cells[1], Cell::text("إجمالي تكلفة الأعمال المعمارية"));
        assert!(bill.notes.last().unwrap().starts_with("لا توجد قائمة بنود"));
        // Without sections, a row is copied from anywhere.
        let add = &bill.notes[bill.notes.len() - 3];
        assert!(add.starts_with("لإضافة بند: انسخ صفًا كاملًا ثم اختر «إدراج الخلايا المنسوخة»"), "{add}");
        assert_eq!(bill.header[0].1, Cell::Empty);
    }

    #[test]
    fn measured_quantities_refer_to_their_take_off_block() {
        let (mut found, setup) = setup(&PLASTER_AND_TILES, Some(list()));
        found.rooms[1].area_m2 = 10.126;
        let bill = bill(&found, &setup, &Previous::default());
        let rows: Vec<(Kind, Vec<String>)> = bill.take_off.iter().map(|r| (r.kind, texts(r))).collect();
        let row = |cells: &[&str]| cells.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            rows,
            [
                // The description's first line, cut.
                (Kind::TakeOffItem, row(&["1-1", "", "لياسة داخلية للجدران …", "م2", "", "", "", "", ""])),
                // Rooms in order of number: G-2 before G-10.
                (Kind::Part, row(&["", "G-2", "ممر", "جدران: الطول × الارتفاع", "1", "13", "", "3", "=E3*F3*H3"])),
                (Kind::Part, row(&["", "G-10", "مكتب", "جدران: الطول × الارتفاع", "1", "18", "", "3", "=E4*F4*H4"])),
                (
                    Kind::TakeOffTotal,
                    row(&["", "", "إجمالي كمية البند", "", "", "", "", "", "=SUM(I2:INDEX(I:I,ROW()-1))"])
                ),
                (Kind::Blank, vec![]),
                (Kind::TakeOffItem, row(&["4-1", "", "توريد وتركيب بلاط تيرازو", "م2", "", "", "", "", ""])),
                (Kind::Part, row(&["", "G-2", "ممر", "أرضية: المساحة", "1", "", "10.126", "", "=E8*G8"])),
                (Kind::Part, row(&["", "G-10", "مكتب", "أرضية: المساحة", "1", "", "20", "", "=E9*G9"])),
                (
                    Kind::TakeOffTotal,
                    row(&["", "", "إجمالي كمية البند", "", "", "", "", "", "=SUM(I7:INDEX(I:I,ROW()-1))"])
                ),
            ]
        );
        assert_eq!(cached(&bill.take_off[3].cells[8]), 93.0);
        assert_eq!(at(&bill, 17).cells[2], formula("=ROUND('حصر الكميات'!$I$5,2)".into(), 93.0));
        // The take-off keeps every figure; the bill rounds.
        assert!((cached(&bill.take_off[8].cells[8]) - 30.126).abs() < 1e-9);
        assert_eq!(at(&bill, 23).cells[2], formula("=ROUND('حصر الكميات'!$I$10,2)".into(), 30.13));
    }

    #[test]
    fn only_the_basis_and_the_repeats_warning_print() {
        let (mut found, setup) = setup(&PLASTER_AND_TILES, Some(list()));
        found.rooms.push(room("G-3", "مخزن", 6.0, 10.0));
        found.untagged = vec![
            Space { outline: vec![], area_m2: 2.5, islands: vec![] },
            Space { outline: vec![], area_m2: 1.25, islands: vec![] },
        ];
        found.open_tags = vec![0];
        let labels = [Label { text: "مستودع".into(), at: [0.0, 0.0], height: 0.3 }];
        let repeats = [Repeat { number: "G-2".into(), times: 2 }];
        let options = Options {
            source: "D01.dwg",
            floor: "الأرضي",
            date: Some("2026-12-09 14:30"),
            repeats: &repeats,
            ..Options::default()
        };
        let bill = lay_out(&found, &labels, &setup, &Previous::default(), &options);
        assert_eq!(
            bill.warning.as_deref(),
            Some("تنبيه: ظهر رقم الغرفة G-2 مرتين عند القياس، فقد تكون الغرفة محسوبة مرتين.")
        );
        // Walls are measured through doors and windows alike.
        assert!(BASIS.contains("دون خصم الفتحات (الأبواب والشبابيك)."));
        let version = env!("CARGO_PKG_VERSION");
        assert_eq!(
            bill.printed,
            [
                BASIS.to_string(),
                format!(
                    "المصدر: D01.dwg، الدور: الأرضي، قائمة البنود «list.xlsx»، Etqan Toolkit {version}، 2026-12-09 14:30."
                )
            ]
        );
        // The engineer's checks sit below what prints, a row apart.
        assert_eq!(bill.last_printed(), Bill::row(bill.rows.len()) + 2);
        assert_eq!(bill.notes_row(), bill.last_printed() + 2);
        assert_eq!(
            bill.notes[..3],
            [
                "لم يُحدَّد نوع هذه الغرف فلم تدخل في أي بند: G-3",
                "مساحات مغلقة بلا رقم ولا اسم لم تدخل في أي بند: عددها 2 ومجموعها 3.75 م² (ورقة «مساحات بلا اسم»).",
                "لم تُقَس هذه الغرف لأن حدودها غير مغلقة: مستودع",
            ]
        );
        assert_eq!(
            bill.notes[bill.notes.len() - 2..],
            [
                "لإضافة بند: انسخ صفًا كاملًا من القسم نفسه ثم اختر «إدراج الخلايا المنسوخة»، فتُنسخ معادلة الإجمالي معه، ثم اكتب فوق المنسوخ رقم البند ووصفه وكميته وسعره.",
                RED_CELLS
            ]
        );
        // A floor named in full, no date and no list.
        let (found, setup) = self::setup(&PLASTER_AND_TILES, None);
        let options = Options { source: "D01.dwg", floor: "الدور الأول", ..Options::default() };
        let bill = lay_out(&found, &[], &setup, &Previous::default(), &options);
        assert_eq!(bill.printed[1], format!("المصدر: D01.dwg، الدور الأول، Etqan Toolkit {version}."));
        // The floor is the header's: the old bill's when none is asked for.
        let old = [Cell::Empty, Cell::Empty, Cell::Empty, Cell::text("السطح")];
        let previous = Previous { header: Some(old), ..Previous::default() };
        let bill = lay_out(&found, &[], &setup, &previous, &Options { source: "D01.dwg", ..Options::default() });
        assert_eq!(bill.printed[1], format!("المصدر: D01.dwg، الدور: السطح، Etqan Toolkit {version}."));
        assert_eq!(bill.notes[bill.notes.len() - 2], RED_CELLS);
        assert_eq!(bill.warning, None);
    }

    #[test]
    fn checks_become_notes_in_arabic() {
        let finishes =
            [("4-1 بلاط", Measure::Floor), ("4-1 بلاط تيرازو", Measure::Floor), ("1-1 دهان", Measure::Ceiling)];
        let (found, setup) = setup(&finishes, Some(list()));
        let bill = bill(&found, &setup, &Previous::default());
        assert!(
            bill.notes.contains(
                &"كُتب البند 4-1 بأكثر من صيغة في أنواع الغرف («4-1 بلاط»، «4-1 بلاط تيرازو») فجُمعت كمياته في سطر واحد."
                    .to_string()
            )
        );
        assert!(
            bill.notes.contains(
                &"وصف البند 1-1 في القائمة («لياسة داخلية للجدران …») لا يشبه ما كُتب في أنواع الغرف («1-1 دهان»)؛ تأكّد من الرقم."
                    .to_string()
            ),
            "{:#?}",
            bill.notes
        );
    }

    #[test]
    fn excel_round_matches_excel() {
        // Rounding the binary value would give 1998.88.
        assert_eq!((13325.9_f64 * 0.15 * 100.0).round() / 100.0, 1998.88);
        for (x, rounded) in [
            (13325.9 * 0.15, 1998.89),
            (13275.9 * 0.15, 1991.39),
            (13075.9 * 0.15, 1961.39),
            (1307.588, 1307.59),
            (1.005, 1.01),
            (2.675, 2.68),
            (-1.005, -1.01),
            (0.004, 0.0),
            (0.005, 0.01),
            (-0.001, 0.0),
            (12.0, 12.0),
            (1e20, 1e20),
        ] {
            assert_eq!(excel_round(x, 2), rounded, "{x}");
        }
        assert!(excel_round(-0.001, 2).is_sign_positive(), "no minus zero");
        assert_eq!(excel_round(2.5, 0), 3.0);
    }
}
