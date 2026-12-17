//! What the engineer typed in a bill the app wrote, read back before an
//! export replaces the file (ADR-0007): prices, the quantities of items the
//! app doesn't measure, the header, the general items and the VAT rate.
//!
//! Rows are known by what they hold, never by where they are: the engineer
//! inserts, deletes and moves rows. Prices follow the drawing; typed
//! quantities and general items follow the part of the drawing the bill was
//! measured in, so one floor's never land in another floor's bill.

use std::collections::HashMap;

use crate::bill::{
    BILL_SHEET, Cell, GENERAL, HEADINGS, HEADINGS_ROW, NOTES_HEADING, Previous, RowKey, TAKE_OFF_SHEET, VAT, Value,
};
use crate::xlsx::OWN_BILL;
use crate::xlsx_read::{self as read, Book, ReadError};

/// A bill the app wrote, as it is now.
#[derive(Clone, Debug, PartialEq)]
pub struct OldBill {
    /// Everything typed in it.
    pub typed: Previous,
    /// The file name of the drawing it was exported from.
    pub drawing: String,
    /// Where its rooms were measured, in drawing units: x0, y0, x1, y1.
    pub area: Option<[f64; 4]>,
}

/// How much of an old bill a new one keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept {
    /// The same part of the same drawing: everything typed.
    All,
    /// Another part of the drawing: prices, header and VAT, but not the
    /// typed quantities or the general items.
    NotQuantities,
    /// Another drawing, named here: nothing.
    Nothing { drawing: String },
}

impl OldBill {
    /// The bill in `book`; `None` when the workbook isn't one of the app's
    /// bills.
    pub fn read(book: &mut Book) -> Result<Option<OldBill>, ReadError> {
        if book.custom_property(OWN_BILL).is_none() {
            return Ok(None);
        }
        let drawing = book.custom_property("Etqan drawing").unwrap_or_default().to_string();
        let area = book.custom_property("Etqan area").and_then(area_in);
        let listed = std::array::from_fn(|i| {
            book.custom_property(&format!("Etqan list header {}", i + 1)).unwrap_or_default().to_string()
        });
        // The bill's sheet by name; renamed, it is still the first.
        let sheet = book.sheets().iter().position(|s| s.name == BILL_SHEET).unwrap_or(0);
        if book.sheets().is_empty() {
            return Ok(None);
        }
        let cells = book.cells(sheet)?;
        let at: HashMap<(u32, u16), &read::Cell> = cells.iter().map(|c| ((c.row, c.col), c)).collect();
        let text = |row: u32, col: u16| at.get(&(row, col)).map_or_else(String::new, |c| plain(&c.value.text()));
        let cell = |row: u32, col: u16| at.get(&(row, col)).map_or(Cell::Empty, |c| typed(c));
        let last = cells.iter().map(|c| c.row).max().unwrap_or(0);

        // The headings' row, wherever rows inserted above it left it.
        let headings = (1..=last)
            .find(|&r| text(r, 0) == HEADINGS[0] && text(r, 1) == HEADINGS[1] && text(r, 5) == HEADINGS[5])
            .unwrap_or(HEADINGS_ROW);
        let header = headings.checked_sub(6).map(|first| std::array::from_fn(|i| cell(first + i as u32, 1)));

        let mut typed_in = Previous { header, listed, vat: None, ..Previous::default() };
        let (mut in_general, mut after_total) = (false, false);
        for r in headings + 1..=last {
            let (a, b, d) = (text(r, 0), text(r, 1), text(r, 3));
            let (c, e) = (cell(r, 2), cell(r, 4));
            if b == NOTES_HEADING {
                break;
            }
            // A total: of a section or block, or of everything.
            if let Some(formula) = at.get(&(r, 5)).and_then(|f| f.formula.as_deref())
                && formula.contains("SUBTOTAL(")
            {
                in_general = false;
                let from = formula.replace('$', "");
                after_total |= from.contains(&format!("F{headings}:"));
                continue;
            }
            // The VAT's rate, whatever its row is called now.
            if (b == VAT && a.is_empty()) || (after_total && e != Cell::Empty) {
                typed_in.vat.get_or_insert(e);
                continue;
            }
            if after_total {
                continue;
            }
            if a.is_empty() && b == GENERAL && d.is_empty() && c == Cell::Empty && e == Cell::Empty {
                in_general = true;
                continue;
            }
            // An amount typed over the formula, with no quantity or price: a
            // lump sum, kept as one at that price.
            let (c, e) = match (c, e, cell(r, 5)) {
                (Cell::Empty, Cell::Empty, Cell::Number(amount)) if amount != 0.0 => {
                    (Cell::Number(1.0), Cell::Number(amount))
                }
                (c, e, _) => (c, e),
            };
            if in_general {
                typed_in.general.push([cell(r, 0), cell(r, 1), c, cell(r, 3), e]);
                continue;
            }
            // A row with a price or a quantity typed on it. One number
            // typed on two rows: the first is kept.
            let key = RowKey::of(&a, &b, &d);
            if e != Cell::Empty {
                typed_in.prices.entry(key.clone()).or_insert(e);
            }
            let measured = matches!(&c, Cell::Formula(formula, _) if own_quantity(formula));
            if c != Cell::Empty && !measured {
                typed_in.quantities.entry(key).or_insert(c);
            }
        }
        // Rows left empty under the general items are no items.
        let empty = |row: &[Cell; 5]| row.iter().all(|c| *c == Cell::Empty);
        while typed_in.general.last().is_some_and(empty) {
            typed_in.general.pop();
        }
        Ok(Some(OldBill { typed: typed_in, drawing, area }))
    }

    /// What a bill of `drawing` (its file name), measured in `area`, keeps
    /// of this one, and how much that is.
    pub fn kept_for(self, drawing: &str, area: Option<[f64; 4]>) -> (Previous, Kept) {
        if self.drawing.to_lowercase() != drawing.to_lowercase() {
            return (Previous::default(), Kept::Nothing { drawing: self.drawing });
        }
        let same_place = match (self.area, area) {
            (Some(old), Some(new)) => same_place(old, new),
            // A bill without its place is of the whole drawing.
            (None, None) => true,
            _ => false,
        };
        if same_place {
            return (self.typed, Kept::All);
        }
        let mut typed = self.typed;
        typed.quantities.clear();
        typed.general.clear();
        // The floor's name was the other part's.
        if let Some(header) = &mut typed.header {
            header[3] = Cell::Empty;
        }
        (typed, Kept::NotQuantities)
    }
}

/// "x0,y0,x1,y1" as the writer records a measured area.
fn area_in(text: &str) -> Option<[f64; 4]> {
    let mut parts = text.split(',').map(|part| part.trim().parse::<f64>().ok());
    let area = [parts.next()??, parts.next()??, parts.next()??, parts.next()??];
    (parts.next().is_none() && area.iter().all(|x| x.is_finite())).then_some(area)
}

/// Whether two measured areas (x0, y0, x1, y1) are one place: they share at
/// least half of the smaller. A floor measured again a little wider or
/// narrower is the same floor; the floor drawn beside it is not.
pub fn same_place(a: [f64; 4], b: [f64; 4]) -> bool {
    let size = |r: [f64; 4]| (r[2] - r[0]).max(0.0) * (r[3] - r[1]).max(0.0);
    let shared = size([a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]);
    let smaller = size(a).min(size(b));
    smaller > 0.0 && shared >= smaller / 2.0
}

/// Whether `formula` is the app's own for a measured quantity,
/// `=ROUND('<take-off>'!$I$5,2)`, however it is spaced or anchored. Changed
/// in any other way ("…*1.05"), it is the engineer's.
fn own_quantity(formula: &str) -> bool {
    let bare = |s: &str| s.chars().filter(|c| *c != '$' && !c.is_whitespace()).collect::<String>();
    let head = bare(&format!("=ROUND('{TAKE_OFF_SHEET}'!I"));
    bare(formula)
        .strip_prefix(&head)
        .and_then(|rest| rest.strip_suffix(",2)"))
        .is_some_and(|row| !row.is_empty() && row.bytes().all(|b| b.is_ascii_digit()))
}

/// A cell's text without the marks that only set its direction, trimmed.
fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}'))
        .collect::<String>()
        .trim()
        .to_string()
}

/// A cell as the engineer typed it: its formula when it has one, with the
/// result it showed.
fn typed(cell: &read::Cell) -> Cell {
    let value = || match &cell.value {
        read::Value::Number(x) => Value::Number(*x),
        other => Value::Text(other.text()),
    };
    match (cell.formula.as_deref().map(str::trim), &cell.value) {
        (Some(formula), _) if !formula.is_empty() => {
            Cell::Formula(format!("={}", formula.trim_start_matches('=')), value())
        }
        (_, read::Value::Number(x)) => Cell::Number(*x),
        (_, other) => Cell::text(&other.text()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bill::Options;
    use crate::boq::{Finish, Measure, RoomType, Setup};
    use crate::items::{BillRow, ItemList};
    use crate::xlsx::bill_to_bytes;
    use crate::xlsx_read::open;
    use crate::{Found, Room};
    use std::sync::Arc;

    fn found() -> Found {
        let room = Room { number: "G-1".into(), name: "Office".into(), area_m2: 20.0, wall_m: 18.0, ..Room::default() };
        Found { rooms: vec![room], ..Found::default() }
    }

    /// One room measured for 4-1; 4-2 and 7-1 are the engineer's to type.
    fn setup() -> Setup {
        let finishes = vec![Finish { item: "4-1 بلاط".into(), measure: Measure::Floor }];
        let mut setup = Setup { types: vec![RoomType { name: "Office".into(), finishes }], ..Setup::default() };
        setup.assign.insert("G-1".into(), "Office".into());
        let item = |number: &str, text: &str, unit: &str| BillRow::Item {
            number: number.into(),
            text: text.into(),
            unit: unit.into(),
            price: None,
        };
        let rows = vec![
            BillRow::Section { number: "4".into(), title: "أعمال الأرضيات".into() },
            item("4-1", "بلاط تيرازو", "م2"),
            item("4-2", "وزرة رخام", "م.ط"),
            BillRow::Section { number: "7".into(), title: "أعمال الأبواب".into() },
            item("7-1", "باب خشب", "عدد"),
        ];
        let header = vec![("المشروع /".to_string(), "مبنى إداري".to_string())];
        setup.item_list = Some(Arc::new(ItemList { rows, header, ..ItemList::default() }));
        setup
    }

    fn key(number: &str, unit: &str) -> RowKey {
        RowKey::of(number, "", unit)
    }

    /// What an engineer typed into the bill: prices, two quantities, a
    /// general item, another VAT rate, a location.
    fn typed_in() -> Previous {
        let mut typed = Previous::default();
        typed.prices.insert(key("4-1", "م2"), Cell::Number(10.0));
        typed.prices.insert(key("7-1", "عدد"), Cell::Formula("=450*1.1".into(), Value::Number(495.0)));
        typed.quantities.insert(key("4-2", "م.ط"), Cell::Number(18.5));
        typed.quantities.insert(key("7-1", "عدد"), Cell::Number(3.0));
        typed.general = vec![[
            Cell::text("1"),
            Cell::text("تجهيز الموقع"),
            Cell::Number(1.0),
            Cell::text("مقطوعية"),
            Cell::Number(5000.0),
        ]];
        typed.vat = Some(Cell::Number(0.05));
        typed.header = Some([Cell::text("مبنى إداري"), Cell::text("الرياض"), Cell::Empty, Cell::text("الأرضي")]);
        typed.listed = ["مبنى إداري".to_string(), String::new(), String::new()];
        typed
    }

    const AREA: [f64; 4] = [0.0, 0.0, 100.0, 50.0];

    fn written(previous: &Previous, area: Option<[f64; 4]>) -> Vec<u8> {
        let options = Options { source: "D01.dwg", area, ..Options::default() };
        bill_to_bytes(&found(), &[], &setup(), previous, &options).unwrap()
    }

    fn read_back(bytes: &[u8]) -> OldBill {
        OldBill::read(&mut open(bytes).unwrap()).unwrap().expect("one of the app's bills")
    }

    #[test]
    fn what_was_typed_in_a_bill_reads_back() {
        let typed = typed_in();
        let old = read_back(&written(&typed, Some(AREA)));
        assert_eq!((old.drawing.as_str(), old.area), ("D01.dwg", Some(AREA)));
        assert_eq!(old.typed.prices, typed.prices);
        // 4-1 is measured: its quantity is the app's formula, not typed.
        assert_eq!(old.typed.quantities, typed.quantities);
        assert_eq!(old.typed.general, typed.general);
        assert_eq!(old.typed.vat, typed.vat);
        assert_eq!(old.typed.header, typed.header);
        assert_eq!(old.typed.listed, typed.listed);
        // And a bill written from it is the same bill.
        assert_eq!(read_back(&written(&old.typed, Some(AREA))), old);
    }

    #[test]
    fn a_new_bill_has_nothing_typed_but_its_vat_rate() {
        let old = read_back(&written(&Previous::default(), None));
        assert!(old.typed.prices.is_empty() && old.typed.quantities.is_empty() && old.typed.general.is_empty());
        assert_eq!(old.typed.vat, Some(Cell::Number(crate::bill::VAT_RATE)));
        assert_eq!(old.area, None);
        // VAT rows deleted stay deleted.
        let without = Previous { vat: None, ..Previous::default() };
        assert_eq!(read_back(&written(&without, None)).typed.vat, None);
    }

    #[test]
    fn other_workbooks_are_not_bills() {
        let rooms = crate::xlsx::to_bytes(&found(), &[], &[], "D01.dwg").unwrap();
        assert_eq!(OldBill::read(&mut open(&rooms).unwrap()).unwrap(), None);
    }

    #[test]
    fn typed_quantities_stay_with_their_part_of_the_drawing() {
        let old = || read_back(&written(&typed_in(), Some(AREA)));
        // The same view, measured again a little wider.
        let (typed, kept) = old().kept_for("d01.DWG", Some([-5.0, -5.0, 105.0, 55.0]));
        assert_eq!(kept, Kept::All);
        assert_eq!(typed, old().typed);
        // The floor drawn beside it: prices, header and VAT only, and the
        // floor's name is not this floor's.
        let (typed, kept) = old().kept_for("D01.dwg", Some([200.0, 0.0, 300.0, 50.0]));
        assert_eq!(kept, Kept::NotQuantities);
        assert_eq!(typed.prices, old().typed.prices);
        assert!(typed.quantities.is_empty() && typed.general.is_empty());
        assert_eq!(typed.vat, Some(Cell::Number(0.05)));
        let header = typed.header.unwrap();
        assert_eq!((&header[1], &header[3]), (&Cell::text("الرياض"), &Cell::Empty));
        // Half of the smaller area is the line.
        assert_eq!(old().kept_for("D01.dwg", Some([50.0, 0.0, 150.0, 50.0])).1, Kept::All);
        assert_eq!(old().kept_for("D01.dwg", Some([51.0, 0.0, 151.0, 50.0])).1, Kept::NotQuantities);
        assert_eq!(old().kept_for("D01.dwg", None).1, Kept::NotQuantities);
        // Another drawing: nothing.
        let (typed, kept) = old().kept_for("D02.dwg", Some(AREA));
        assert_eq!(kept, Kept::Nothing { drawing: "D01.dwg".into() });
        assert_eq!(typed, Previous::default());
    }

    #[test]
    fn a_bill_says_what_it_kept_and_what_it_could_not() {
        let mut typed = typed_in();
        // 4-1 had a typed quantity before it was measured, and a row the
        // list no longer has was priced.
        typed.quantities.insert(key("4-1", "م2"), Cell::Number(416.0));
        typed.prices.insert(key("9-6", "م2"), Cell::Number(77.0));
        let options = Options { source: "D01.dwg", ..Options::default() };
        let bill = crate::bill::lay_out(&found(), &[], &setup(), &typed, &options);
        assert_eq!((bill.carried.prices, bill.carried.quantities), (2, 2));
        assert_eq!(bill.carried.replaced, [("4-1".to_string(), "416".to_string())]);
        assert_eq!(bill.carried.unmatched, ["9-6"]);
        assert!(bill.notes.iter().any(|n| n.contains("فلم تُنقل: 9-6.")), "{:?}", bill.notes);
        // A new floor's bill that starts from this one's prices: the row it
        // hasn't is still in the other file, so it isn't reported as lost.
        let other = Options { from_other_bill: true, ..options };
        let started = crate::bill::lay_out(&found(), &[], &setup(), &typed, &other);
        assert_eq!(started.carried.prices, 2);
        assert_eq!(started.carried.unmatched, [""; 0]);
        assert!(!started.notes.iter().any(|n| n.contains("فلم تُنقل")));
        // Nothing typed, nothing said.
        let new = crate::bill::lay_out(&found(), &[], &setup(), &Previous::default(), &options);
        assert_eq!(new.carried, crate::bill::Carried::default());
        assert!(!new.notes.iter().any(|n| n.contains("فلم تُنقل")));
    }

    /// A bill as the engineer left it: `rows` under the headings, A to F.
    fn by_hand(rows: &[[Cell; 6]]) -> OldBill {
        use rust_xlsxwriter::{DocProperties, Formula, Workbook};
        let mut book = Workbook::new();
        book.set_properties(&DocProperties::new().set_custom_property(OWN_BILL, "1"));
        let sheet = book.add_worksheet().set_name(BILL_SHEET).unwrap();
        for (col, heading) in HEADINGS.iter().enumerate() {
            sheet.write_string(HEADINGS_ROW - 1, col as u16, *heading).unwrap();
        }
        for (i, row) in rows.iter().enumerate() {
            let r = HEADINGS_ROW + i as u32;
            for (col, cell) in (0u16..).zip(row) {
                match cell {
                    Cell::Empty => continue,
                    Cell::Text(s) => sheet.write_string(r, col, s),
                    Cell::Number(x) => sheet.write_number(r, col, *x),
                    Cell::Formula(f, _) => {
                        sheet.write_formula(r, col, Formula::new(f).set_result(cell.n().to_string()))
                    }
                }
                .unwrap();
            }
        }
        read_back(&book.save_to_buffer().unwrap())
    }

    #[test]
    fn what_the_engineer_changed_by_hand_reads_back() {
        let (t, n, e) = (Cell::text, Cell::Number, || Cell::Empty);
        let f = |s: &str, x: f64| Cell::Formula(s.into(), Value::Number(x));
        let amount = |r: u32| f(&format!("=ROUND(N(C{r})*N(E{r}),2)"), 0.0);
        let rows = [
            // The app's quantity, spaced and anchored otherwise: the app's.
            [t("4-1"), t("بلاط"), f("=ROUND( 'حصر الكميات'!I7 , 2 )", 93.0), t("م2"), n(10.0), amount(10)],
            // The app's quantity with waste added: the engineer's.
            [t("4-2"), t("وزرة"), f("=ROUND('حصر الكميات'!$I$5,2)*1.05", 31.5), t("م.ط"), e(), amount(11)],
            [t("4-3"), t("سيراميك"), f("=ROUND('حصر الكميات'!I8*1.05,2)", 10.5), t("م2"), e(), amount(12)],
            // An amount typed over the formula, alone on its row: one at
            // that price. Nought is nothing.
            [t("7-1"), t("باب"), e(), t("عدد"), e(), n(5000.0)],
            [t("7-2"), t("شباك"), e(), t("عدد"), e(), n(0.0)],
            // Letters tell numbers apart, and words the rows of a mark.
            [t("7-1-أ"), t("باب خشب"), e(), t("عدد"), n(450.0), amount(15)],
            [t("7-1-ب"), t("باب حديد"), e(), t("عدد"), n(500.0), amount(16)],
            [t("-"), t("دهان"), e(), t("م2"), n(3.0), amount(17)],
            [t("-"), t("لياسة"), e(), t("م2"), n(4.0), amount(18)],
            [e(), t(GENERAL), e(), e(), e(), e()],
            [t("1"), t("تجهيز الموقع"), e(), t("مقطوعية"), e(), n(2500.0)],
        ];
        let typed = by_hand(&rows).typed;
        let q = |number: &str, text: &str, unit: &str| typed.quantities.get(&RowKey::of(number, text, unit)).cloned();
        let p = |number: &str, text: &str, unit: &str| typed.prices.get(&RowKey::of(number, text, unit)).cloned();
        assert_eq!(typed.quantities.len(), 3, "{:?}", typed.quantities);
        assert_eq!(q("4-3", "", "م2"), Some(rows[2][2].clone()));
        assert_eq!(q("4-1", "", "م2"), None);
        assert_eq!(q("4-2", "", "م.ط"), Some(rows[1][2].clone()));
        assert_eq!((q("7-1", "", "عدد"), p("7-1", "", "عدد")), (Some(n(1.0)), Some(n(5000.0))));
        assert_eq!((q("7-2", "", "عدد"), p("7-2", "", "عدد")), (None, None));
        assert_eq!([p("7-1-أ", "", "عدد"), p("7-1-ب", "", "عدد")], [Some(n(450.0)), Some(n(500.0))]);
        assert_eq!([p("-", "دهان", "م2"), p("-", "لياسة", "م2")], [Some(n(3.0)), Some(n(4.0))]);
        // However its digits and separators are typed.
        assert_eq!(RowKey::of("٤.١-أ", "", "عدد"), RowKey::of("4-1-أ", "", "عدد"));
        assert_eq!(RowKey::of(" 4-1- ", "", "عدد"), RowKey::of("4-1", "", "عدد"));
        assert_eq!(typed.general, [[t("1"), t("تجهيز الموقع"), n(1.0), t("مقطوعية"), n(2500.0)]]);

        // Written again where 4-2 isn't measured: what it gave, as the
        // take-off sheet has no row of it now. And the lump sum adds up.
        let bill = crate::bill::lay_out(&found(), &[], &setup(), &typed, &Options::default());
        let row = |number: &str| &bill.rows.iter().find(|r| r.cells[0] == t(number)).unwrap().cells;
        assert_eq!(row("4-2")[2], n(31.5));
        assert_eq!(row("7-1")[2..5], [n(1.0), t("عدد"), n(5000.0)]);
        assert_eq!(row("7-1")[5].n(), 5000.0);
        // A typed formula that keeps off that sheet stays.
        let mut kept = typed.clone();
        kept.quantities.insert(key("4-2", "م.ط"), f("=12*2.5", 30.0));
        let bill = crate::bill::lay_out(&found(), &[], &setup(), &kept, &Options::default());
        assert_eq!(bill.rows.iter().find(|r| r.cells[0] == t("4-2")).unwrap().cells[2], f("=12*2.5", 30.0));
    }

    #[test]
    fn areas_read_as_written() {
        assert_eq!(area_in("0,-5.5,1200.25,800"), Some([0.0, -5.5, 1200.25, 800.0]));
        assert_eq!(area_in("0,1,2"), None);
        assert_eq!(area_in("0,1,2,3,4"), None);
        assert_eq!(area_in("0,1,x,3"), None);
        assert!(!same_place([0.0, 0.0, 0.0, 10.0], [0.0, 0.0, 0.0, 10.0]), "no area, no place");
    }
}
