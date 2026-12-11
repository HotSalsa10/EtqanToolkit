//! The office's item list, read from its bill workbook (ADR-0007): the first
//! sheet whose rows have the bill's column headings, row by row. What makes
//! a row an item is its unit; numbers and styles vary from copy to copy.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::path::Path;

use crate::items::{BillRow, ItemKey, ItemList, ListIssue, UnitKind, item_key, item_label, search_text, unit_kind};
use crate::xlsx::OWN_BILL;
use crate::xlsx_read::{self, Book, Cell, ReadError, Value};

/// Why a workbook can't be imported as an item list.
#[derive(Clone, Debug, PartialEq)]
pub enum ImportError {
    /// The file can't be opened or read: why.
    File(String),
    /// It can't be read as a workbook.
    Read(ReadError),
    /// A bill this app exported.
    OwnBill,
    /// No sheet has the bill's headings in one row.
    NoHeadings,
    /// The sheet with the headings has no row with a unit.
    NoItems { sheet: String },
    /// No sheet gave a list, and this one couldn't be read.
    Sheet { sheet: String, error: ReadError },
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImportError::File(why) => f.write_str(why),
            ImportError::Read(e) => e.fmt(f),
            ImportError::OwnBill => f.write_str("it is a bill this app exported"),
            ImportError::NoHeadings => {
                f.write_str("none of its sheets has the columns البند, وصف البند and الوحدة in one row")
            }
            ImportError::NoItems { sheet } => write!(f, "sheet {sheet} has no rows with a unit"),
            ImportError::Sheet { sheet, error } => write!(f, "sheet {sheet} can't be read: {error}"),
        }
    }
}

impl std::error::Error for ImportError {}

impl ImportError {
    /// What to do about it, when there is something to do.
    pub fn advice(&self) -> Option<&'static str> {
        match self {
            ImportError::Read(ReadError::OldXls) => Some("In Excel, save it as .xlsx and import that."),
            ImportError::Read(ReadError::Password) => {
                Some("In Excel, save a copy without the password and import that.")
            }
            ImportError::OwnBill => Some("Import the office's workbook that the list came from."),
            _ => None,
        }
    }

    /// The whole message about the file called `name`.
    pub fn message(&self, name: &str) -> String {
        match self.advice() {
            Some(advice) => format!("Can't import {name}: {self}. {advice}"),
            None => format!("Can't import {name}: {self}."),
        }
    }
}

impl From<ReadError> for ImportError {
    fn from(e: ReadError) -> ImportError {
        ImportError::Read(e)
    }
}

/// How far down a sheet its heading row is looked for: past a cover page.
/// Headings are found by their exact words, so looking further finds no
/// more by mistake.
const HEADING_ROWS: u32 = 200;
/// The longest one-line text that is a sub-heading; longer is a clause.
const HEADING_CHARS: usize = 80;

const UNIT: [&str; 3] = ["الوحدة", "وحدة", "وحدة القياس"];
const TEXT: [&str; 6] = ["وصف البند", "الوصف", "البيان", "بيان الأعمال", "وصف الأعمال", "المواصفات"];
const NUMBER: [&str; 11] = ["البند", "رقم البند", "رقم", "الرقم", "No", "م", "ت", "مسلسل", "التسلسل", "ر.م", "#"];
/// The number headings that count rows rather than number items.
const SERIAL: [&str; 6] = ["م", "ت", "مسلسل", "التسلسل", "ر.م", "#"];
const QUANTITY: [&str; 2] = ["الكمية", "كمية"];
const PRICE: [&str; 4] = ["السعر", "سعر الوحدة", "سعر", "الفئة"];

/// Where a sheet's bill is: its heading rows and columns, from 0.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Columns {
    /// The first heading row, and the last: the same unless the headings
    /// are on two rows.
    top: u32,
    row: u32,
    /// The first column with a heading: where the table starts.
    first: u16,
    number: Option<u16>,
    /// The items' names, where they have a column of their own beside the
    /// descriptions.
    name: Option<u16>,
    text: u16,
    unit: u16,
    quantity: Option<u16>,
    price: Option<u16>,
}

/// A sheet's cells by row, then column.
type Rows<'a> = BTreeMap<u32, BTreeMap<u16, &'a Cell>>;

/// A row under the headings, as it reads.
struct Line<'a> {
    /// As Excel counts rows, from 1.
    row: u32,
    /// Its cells in the number's and the price's columns.
    numbered: Option<&'a Cell>,
    priced: Option<&'a Cell>,
    number: String,
    text: String,
    unit: String,
    /// A total, subtotal or VAT row of the office's bill.
    total: bool,
    /// Its one cell as typed, when its number and words were in one cell,
    /// merged across the table.
    merged: Option<String>,
}

/// The item list in the workbook at `path`. No more of the file is read
/// than a workbook may be long.
pub fn import_file(path: &Path) -> Result<ItemList, ImportError> {
    let bytes = xlsx_read::read_file(path).map_err(|e| {
        ImportError::File(match e.kind() {
            std::io::ErrorKind::NotFound => "the file was not found".to_string(),
            std::io::ErrorKind::PermissionDenied => "the file can't be opened: access was denied".to_string(),
            _ => e.to_string(),
        })
    })?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    import(&bytes, &name)
}

/// The item list in the workbook `bytes`, a file called `source`.
pub fn import(bytes: &[u8], source: &str) -> Result<ItemList, ImportError> {
    let mut book = xlsx_read::open(bytes)?;
    if book.custom_property(OWN_BILL).is_some() {
        return Err(ImportError::OwnBill);
    }
    list_in(&mut book, source)
}

/// The list in the first of `book`'s sheets that has one, whoever wrote it.
fn list_in(book: &mut Book, source: &str) -> Result<ItemList, ImportError> {
    let names: Vec<String> = book.sheets().iter().map(|s| s.name.clone()).collect();
    let mut list: Option<ItemList> = None;
    let (mut others, mut unread, mut empty) = (Vec::new(), Vec::new(), None);
    for (i, name) in names.iter().enumerate() {
        // A sheet that can't be read is left out and named: the bill may
        // be on another.
        let cells = match book.cells(i) {
            Ok(cells) => cells,
            Err(error) => {
                unread.push((name.clone(), error));
                continue;
            }
        };
        let rows = by_row(&cells);
        let Some(columns) = columns(&rows) else { continue };
        match list {
            None => match read(&rows, columns, source, name) {
                Ok(read) => list = Some(read),
                // Headings and nothing under them: a cover or a summary.
                Err(error) => drop(empty.get_or_insert(error)),
            },
            Some(_) => others.push(ListIssue::OtherSheet { name: name.clone() }),
        }
    }
    let Some(mut list) = list else {
        return Err(match (empty, unread.into_iter().next()) {
            (Some(error), _) => error,
            (None, Some((sheet, error))) => ImportError::Sheet { sheet, error },
            (None, None) => ImportError::NoHeadings,
        });
    };
    list.issues.extend(others);
    list.issues
        .extend(unread.into_iter().map(|(name, error)| ListIssue::SheetNotRead { name, why: error.to_string() }));
    Ok(list)
}

fn by_row(cells: &[Cell]) -> Rows<'_> {
    let mut rows = Rows::new();
    for cell in cells {
        rows.entry(cell.row).or_default().insert(cell.col, cell);
    }
    rows
}

/// A character that isn't seen and wasn't meant: the direction marks and
/// zero-width spaces that come with text pasted from Word, a PDF or a chat.
fn unseen(c: char) -> bool {
    matches!(c, '\u{00AD}' | '\u{061C}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

/// What a cell reads, its ends trimmed: a number as its digits ("11", never
/// "11.0"), a formula as its saved result.
fn shown(cell: Option<&Cell>) -> String {
    cell.map_or(String::new(), |c| c.value.text().trim_matches(|c: char| c.is_whitespace() || unseen(c)).to_string())
}

/// A number or a unit: what its cell reads, with no unseen character left
/// inside it either.
fn plain(cell: Option<&Cell>) -> String {
    shown(cell).chars().filter(|c| !unseen(*c)).collect()
}

/// A price: the number its cell stores, when that is above zero.
fn price_in(cell: Option<&Cell>) -> Option<f64> {
    match cell.map(|c| &c.value) {
        Some(Value::Number(x)) if *x > 0.0 => Some(*x),
        _ => None,
    }
}

/// A unit: what its cell reads when that has a letter. A dash, a tatweel
/// or a number in the unit's column is no unit.
fn unit_in(cell: Option<&Cell>) -> String {
    let unit = plain(cell);
    if unit.chars().any(|c| c.is_alphabetic() && c != 'ـ') { unit } else { String::new() }
}

/// A heading as it is compared: folded as searches fold text, without a
/// trailing ":", "." or bracketed part, so "سعر الوحدة (ريال):" is
/// "سعر الوحدة" and "م." is "م".
fn heading(text: &str) -> String {
    let seen: String = text.chars().filter(|c| !unseen(*c)).collect();
    let mut s = search_text(&seen);
    loop {
        let mut t = s.trim_end().trim_end_matches([':', '.']).trim_end();
        if t.ends_with(')') {
            t = t.rfind('(').map_or(t, |at| &t[..at]);
        }
        if t.len() == s.len() {
            return s;
        }
        s = t.to_string();
    }
}

/// The bill's heading row: the first of the sheet's first rows with a unit
/// heading and a description heading.
fn columns(rows: &Rows) -> Option<Columns> {
    let fold = |names: &[&str]| -> Vec<String> { names.iter().map(|name| heading(name)).collect() };
    let (units, texts, numbers, prices) = (fold(&UNIT), fold(&TEXT), fold(&NUMBER), fold(&PRICE));
    let (own_number, item, serial) = (fold(&["رقم البند"]), fold(&["البند"]), fold(&SERIAL));
    let quantities = fold(&QUANTITY);
    let known = [&units[..], &texts, &numbers, &quantities, &prices].concat();
    // A heading typed in two languages is the part the app knows:
    // "الوحدة / Unit", or one over the other in the cell.
    let one = |text: &str| {
        text.split(['\n', '/']).map(heading).find(|part| known.contains(part)).unwrap_or_else(|| heading(text))
    };
    // A row's cells as headings are compared; a long cell is none.
    let folded = |row: u32| -> Vec<(u16, String)> {
        let cells = rows.get(&row).into_iter().flatten();
        let short =
            cells.map(|(&col, c)| (col, c.value.text())).filter(|(_, text)| text.chars().count() <= HEADING_CHARS);
        short.map(|(col, text)| (col, one(&text))).collect()
    };
    let find =
        |cells: &[(u16, String)], names: &[String]| cells.iter().find(|(_, h)| names.contains(h)).map(|(col, _)| *col);
    // What a column holds: numbers, or words, in most of the rows under
    // `row` that have a unit. A number's levels: 2 for "4-1", 0 for words.
    let number_levels = |cell: &str| {
        let number: String = cell.split_whitespace().collect();
        if item_label(&number).is_empty() { levels(&number) } else { 0 }
    };
    let mostly = |col: u16, unit: u16, row: u32, is: &dyn Fn(&str) -> bool| {
        let (mut items, mut hits) = (0, 0);
        for cells in rows.range(row + 1..).map(|(_, cells)| cells) {
            if !unit_in(cells.get(&unit).copied()).is_empty() {
                items += 1;
                hits += usize::from(is(&plain(cells.get(&col).copied())));
            }
        }
        hits * 2 > items
    };
    let holds_numbers = |col: u16, unit: u16, row: u32| mostly(col, unit, row, &|cell| number_levels(cell) > 0);
    let holds_words =
        |col: u16, unit: u16, row: u32| mostly(col, unit, row, &|cell| cell.chars().any(char::is_alphabetic));
    // The items' names: a word and no digit ("الوزرات"), which a lettered
    // number ("أ", "ع-1") is not.
    let holds_names = |col: u16, unit: u16, row: u32| {
        mostly(col, unit, row, &|cell| {
            !cell.chars().any(char::is_numeric) && cell.chars().filter(|c| c.is_alphabetic()).count() > 2
        })
    };
    // A number with levels ("4-1") anywhere under the headings: the column
    // numbers the items, however many of its rows are left empty.
    let levelled = |col: u16, row: u32| {
        rows.range(row + 1..).any(|(_, cells)| number_levels(&plain(cells.get(&col).copied())) > 1)
    };
    // Each with its number before its words in one cell: "1-1 لياسة داخلية".
    let holds_both = |col: u16, unit: u16, row: u32| {
        mostly(col, unit, row, &|cell| levels(cell) > 0 && !item_label(cell).is_empty())
    };
    // The number's and the description's columns, and the names' if they
    // have one, for a unit column and the row its heading is on. Of the
    // columns headed as numbers, the item's own ("رقم البند", then "البند",
    // "الرقم") comes before a serial ("م"), and one that holds numbers
    // before one that doesn't. Beside a description heading, "البند" over
    // names is the names' column, read in front of the descriptions. "البند"
    // with no heading in the next column is merged over the numbers and the
    // descriptions; with words under it and none beside them, it heads the
    // descriptions, of a list without numbers when no other column has
    // them. And where each cell under it begins with its number, the
    // numbers are read from there too: the one column is both.
    let both = |cells: &[(u16, String)], unit: u16, row: u32| {
        let rank = |h: &String| if own_number.contains(h) { 0 } else { 1 + usize::from(serial.contains(h)) };
        let mut headed_numbers: Vec<(usize, u16)> =
            cells.iter().filter(|(_, h)| numbers.contains(h)).map(|(col, h)| (rank(h), *col)).collect();
        headed_numbers.sort();
        let number = |not: Option<u16>| {
            let mut columns = headed_numbers.iter().map(|(_, col)| *col).filter(|col| Some(*col) != not);
            let numbered = |col: &u16| holds_numbers(*col, unit, row) || levelled(*col, row);
            columns.clone().find(numbered).or_else(|| columns.next())
        };
        let headed = |col: u16| cells.iter().any(|(c, h)| *c == col && !h.is_empty());
        if let Some(text) = find(cells, &texts) {
            let name = find(cells, &item).filter(|col| holds_names(*col, unit, row));
            return (number(name), Some(text), name);
        }
        let Some(item) = find(cells, &item) else { return (number(None), None, None) };
        if !headed(item + 1) && (!holds_words(item, unit, row) || holds_words(item + 1, unit, row)) {
            (Some(item), Some(item + 1), None)
        } else if holds_numbers(item, unit, row) {
            // Numbers under it, beside a heading the app doesn't know: the
            // descriptions' column isn't known.
            (number(None), None, None)
        } else if holds_both(item, unit, row) {
            (Some(item), Some(item), None)
        } else {
            (number(Some(item)), Some(item), None)
        }
    };
    rows.range(..HEADING_ROWS).find_map(|(&row, _)| {
        let cells = folded(row);
        let unit = find(&cells, &units)?;
        let (number, text, name) = both(&cells, unit, row);
        let first = |cells: &[(u16, String)]| cells.iter().find(|(_, h)| !h.is_empty()).map_or(unit, |(col, _)| *col);
        if let Some(text) = text {
            let (quantity, price) = (find(&cells, &quantities), find(&cells, &prices));
            return Some(Columns { top: row, row, first: first(&cells), number, name, text, unit, quantity, price });
        }
        // Headings on two rows: the unit's under a group heading, and the
        // others, merged down beside it, in the row above.
        let above = folded(row.checked_sub(1)?);
        let (above_number, text, above_name) = both(&above, unit, row);
        let quantity = find(&cells, &quantities).or_else(|| find(&above, &quantities));
        let price = find(&cells, &prices).or_else(|| find(&above, &prices));
        let (first, number, name) = (first(&cells).min(first(&above)), number.or(above_number), name.or(above_name));
        Some(Columns { top: row - 1, row, first, number, name, text: text?, unit, quantity, price })
    })
}

/// A whole number ("4"), or one with levels ("4-1"), as rows are told apart.
fn levels(number: &str) -> usize {
    match item_key(number) {
        Some(ItemKey::Number(n)) => n.split('-').count(),
        _ => 0,
    }
}

/// The words of a total, a subtotal or a VAT row, however they are typed:
/// "الإجمالي", "اجمالى القسم", "المجموع:", "المبلغ الإجمالي", "Total",
/// "ضريبة القيمة المضافة 15%". And of a page's sum carried to the next:
/// "ما قبله", "منقول".
fn total_words(text: &str) -> bool {
    let s = search_text(text);
    let mut words = s.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty());
    let mut word = || words.next().unwrap_or_default();
    let (first, second, third, fourth) = (word(), word(), word(), word());
    // "The total amount", with a word about it at most ("شامل الضريبة" is
    // two): a clause about the price runs on.
    let amount = matches!(first, "المبلغ" | "القيمه" | "السعر" | "التكلفه")
        && second.starts_with("الاجمالي")
        && (fourth.is_empty() || matches!(third, "شامل" | "غير" | "بعد" | "قبل"));
    s.starts_with("اجمالي")
        || s.starts_with("الاجمالي")
        || amount
        || matches!(first, "مجموع" | "المجموع" | "total" | "subtotal")
        || matches!((first, second), ("grand" | "sub", "total"))
        || matches!(first, "منقول" | "المنقول" | "مرحل" | "المرحل" | "يرحل")
        || matches!((first, second), ("ما", "قبله" | "بعده"))
        || s.strip_prefix("ضريبه القيمه المضافه").is_some_and(|rest| !rest.chars().any(char::is_alphabetic))
}

/// The list in `rows`, whose bill is at `columns`.
fn read(rows: &Rows, columns: Columns, source: &str, sheet: &str) -> Result<ItemList, ImportError> {
    let mut list = ItemList { source: source.to_string(), sheet: sheet.to_string(), ..ItemList::default() };
    fn cell<'a>(cells: &BTreeMap<u16, &'a Cell>, col: Option<u16>) -> Option<&'a Cell> {
        col.and_then(|col| cells.get(&col)).copied()
    }

    // Above the headings: the project's lines, the total's label, the band.
    let mut header_dates = Vec::new();
    // One column for the numbers and the descriptions: "1-1 لياسة داخلية".
    let joined = columns.number == Some(columns.text);
    let number_column = columns.number.filter(|_| !joined);
    // A project's line as the office types it: its label in the number's
    // column and its value in the description's.
    let labelled = |cells: &BTreeMap<u16, &Cell>| {
        let label = plain(cell(cells, number_column));
        !label.is_empty() && !shown(cell(cells, Some(columns.text))).is_empty() && levels(&label) != 1
    };
    // Where any line is typed so, those are the lines: other text with a
    // colon, or with a cell beside it, is a letterhead or a title.
    let office_form = rows.range(..columns.top).any(|(_, cells)| labelled(cells));
    for (&r, cells) in rows.range(..columns.top) {
        let (label, value) = (plain(cell(cells, number_column)), cell(cells, Some(columns.text)));
        let text = shown(value);
        let beside = cell(cells, columns.text.checked_add(1));
        // A label and its value in one cell: "المشروع: فيلا سكنية".
        let halves = |cell: &str| {
            let (label, value) = cell.split_once(':')?;
            (!label.trim().is_empty() && !value.trim().is_empty())
                .then(|| (format!("{}:", label.trim_end()), value.trim().to_string()))
        };
        // A project's line: its label in the number's column and its value
        // in the description's; or, in a sheet with no line typed so, in
        // the description's and the next, or both in one cell.
        let line = if labelled(cells) {
            Some((label, text, value))
        } else if search_text(&text).contains("اجمالي") {
            list.total_label = text;
            continue;
        } else if !office_form && label.is_empty() && !text.is_empty() && !shown(beside).is_empty() {
            Some((text, shown(beside), beside))
        } else if let Some((label, value)) =
            halves(if text.is_empty() { &label } else { &text }).filter(|_| !office_form)
        {
            Some((label, value, None))
        } else {
            // A title is words: a number alone above the headings is none,
            // and neither is a label left without its value.
            let stored = matches!(value.map(|c| &c.value), Some(Value::Number(_)));
            if !text.is_empty() && !stored && !text.ends_with(':') {
                list.band = text;
            }
            None
        };
        let Some((label, text, value)) = line else { continue };
        // A date reads as the number Excel stores (46365 is 9 December
        // 2026), and a list's date is not a later bill's: it is left for
        // the engineer to type.
        let date = matches!(value.map(|c| &c.value), Some(Value::Number(x)) if (36526.0..73051.0).contains(x));
        if date {
            header_dates.push(ListIssue::HeaderDate { row: r + 1, value: text });
            list.header.push((label, String::new()));
        } else {
            list.header.push((label, text));
        }
    }

    // Below them: what each row reads.
    let named = |names: &[&str], cell: &str| names.iter().any(|name| heading(name) == heading(cell));
    let own = [number_column, Some(columns.text), Some(columns.unit)];
    let before = number_column.map_or(columns.text, |number| number.min(columns.text));
    // What a row's own cells read as headings, and what the heading rows'
    // do.
    let folded = |cells: &BTreeMap<u16, &Cell>| own.map(|col| heading(&shown(cell(cells, col))));
    let headings: Vec<[String; 3]> =
        [columns.top, columns.row].iter().filter_map(|r| rows.get(r)).map(folded).collect();
    let mut lines = Vec::new();
    // The row the headings end at: here, and wherever they are typed again.
    let mut headed = columns.row;
    for (&r, cells) in rows.range(columns.row + 1..) {
        let numbered = cell(cells, number_column);
        let (mut number, mut text, mut unit) =
            (plain(numbered), shown(cell(cells, Some(columns.text))), unit_in(cell(cells, Some(columns.unit))));
        // An item's name comes before its description: "الوزرات", then
        // what they are made of.
        let name = shown(cell(cells, columns.name));
        if !name.is_empty() {
            text = if text.is_empty() { name } else { format!("{name}\n{text}") };
        }
        // A lump sum's word typed across the quantity's and the unit's
        // cells is in the first of the two: a unit the app knows, or any
        // word in a row with a number or a price. Words beside a signature
        // are neither.
        if unit.is_empty() && !text.is_empty() && columns.quantity.is_some_and(|quantity| quantity + 1 == columns.unit)
        {
            let word = unit_in(cell(cells, columns.quantity));
            let item = levels(&number) > 0 || price_in(cell(cells, columns.price)).is_some();
            if !total_words(&word) && (item || unit_kind(&word) != UnitKind::Other) {
                unit = word;
            }
        }
        // And a total's label, merged from the unit's column on, in it:
        // a row without a description is that total, numbered or not.
        if text.is_empty() && total_words(&unit) {
            text = std::mem::take(&mut unit);
        }
        if joined && unit.is_empty() {
            // A row of one cell, read as one merged across the table.
            number = plain(cell(cells, Some(columns.text)));
            text = String::new();
        } else if joined
            && let Some(ItemKey::Number(n)) = item_key(&text)
            && !item_label(&text).is_empty()
        {
            (number, text) = (n, item_label(&text).to_string());
        }
        // The headings again, at the top of a printed page: on one row or
        // on two, as they are above.
        if headings.contains(&folded(cells)) {
            headed = r;
            continue;
        }
        if number.is_empty() && text.is_empty() && unit.is_empty() {
            // Nothing in the list's own columns. A row merged across the
            // table has its words in the table's first cell, which a serial
            // column may come before the number's; and a total may have its
            // label beside its amount.
            let others = || cells.iter().filter(|(col, _)| !own.contains(&Some(**col))).map(|(col, c)| (*col, *c));
            let words = |c: &Cell| plain(Some(c)).chars().any(char::is_alphabetic);
            if let Some((_, c)) = others().find(|(col, c)| (columns.first..before).contains(col) && words(c)) {
                number = plain(Some(c));
            } else if let Some((_, c)) = others().find(|(_, c)| total_words(&shown(Some(c)))) {
                // Straight under the headings it is one of them: a price's
                // "إفرادي | إجمالي".
                if r == headed + 1 {
                    headed = r;
                    continue;
                }
                text = shown(Some(c));
            } else {
                continue;
            }
        }
        // And in other words than the first time.
        if named(&UNIT, &unit) && (named(&TEXT, &text) || named(&NUMBER, &text) || named(&NUMBER, &number)) {
            headed = r;
            continue;
        }
        // The columns' own numbers, typed under the headings: "(1)", "(2)".
        let lettered = |s: &str| s.chars().any(char::is_alphabetic);
        let under_headings = lines.is_empty() || r == headed + 1;
        if under_headings && !text.is_empty() && unit.is_empty() && !lettered(&text) {
            continue;
        }
        // A number typed with spaces is the same number: "4 - 1".
        let joined: String = number.split_whitespace().collect();
        if joined.len() != number.len() && levels(&joined) > 0 && item_label(&joined).is_empty() {
            number = joined;
        }
        // A row merged across the table has its words in the first column:
        // "1- أعمال اللياسة", "الإجمالي".
        let mut merged = None;
        if text.is_empty() && unit.is_empty() && number.chars().any(char::is_alphabetic) {
            text = item_label(&number).to_string();
            let typed = std::mem::take(&mut number);
            if let Some(ItemKey::Number(n)) = item_key(&typed) {
                number = n;
            }
            merged = Some(typed);
        }
        // The bill's own total, subtotal and VAT rows, numbered or not.
        let total = unit.is_empty() && total_words(&text);
        lines.push(Line {
            row: r + 1,
            numbered,
            priced: cell(cells, columns.price),
            number,
            text,
            unit,
            total,
            merged,
        });
    }
    if lines.iter().all(|line| line.unit.is_empty()) {
        return Err(ImportError::NoItems { sheet: sheet.to_string() });
    }
    let key = |number: &str| match item_key(number) {
        Some(ItemKey::Number(n)) => Some(n),
        _ => None,
    };
    let top = |n: String| n.split('-').next().and_then(|first| first.parse::<u64>().ok());
    // The list ends at the total after its last item: a summary, notes or
    // signatures typed under it are no part of it. An item has a unit, and
    // a number, a unit the app knows or a price: words under "الوحدة"
    // beside a signature are none. And a row numbered under a number the
    // rows above have ("11-1" under "11") is one of the list's even when
    // its unit is missing; a date beside a signature is not.
    let (mut last, mut tops) = (0, HashSet::new());
    for (i, line) in lines.iter().enumerate().filter(|(_, line)| !line.total) {
        let n = key(&line.number);
        let known = n.is_some() || unit_kind(&line.unit) != UnitKind::Other || price_in(line.priced).is_some();
        let item = !line.unit.is_empty() && known;
        let whole = n.as_ref().is_some_and(|n| !n.contains('-'));
        let top = n.and_then(top);
        if item || (top.is_some() && !whole && tops.contains(&top)) {
            last = i;
        }
        if top.is_some() && (item || whole) {
            tops.insert(top);
        }
    }
    let end = lines[last..].iter().position(|line| line.total).map_or(lines.len(), |at| last + at);
    let after = lines.split_off(end);
    // What is left out is named when its number carries the list's on (an
    // "11" after sections 1 to 10): a last item typed without a unit, not
    // a summary of the sections, numbered notes or a date.
    let read = lines.iter().filter(|line| !line.total).filter_map(|line| key(&line.number).and_then(top)).max();
    let mut left_out: Vec<String> = Vec::new();
    for line in after.iter().filter(|line| !line.total && line.merged.is_none() && !line.text.is_empty()) {
        let n = key(&line.number).filter(|n| n.split('-').all(|level| level.len() <= 3));
        if n.and_then(top) > read && !left_out.contains(&line.number) {
            left_out.push(line.number.clone());
        }
    }
    // Rows with a unit and words are named instead, when a total comes
    // under them: more of a bill, which a signature is not.
    let totalled = after.iter().rposition(|line| line.total).unwrap_or(0);
    let with_unit = |line: &&Line| !line.unit.is_empty() && !line.text.is_empty();
    let cut: Vec<u32> = after[..totalled].iter().filter(with_unit).map(|line| line.row).collect();
    let left_out = after.first().filter(|_| !left_out.is_empty() && cut.is_empty()).map(|total| (total.row, left_out));
    let cut = after.first().filter(|_| !cut.is_empty()).map(|total| (total.row, cut));

    // A numbered row merged across the table is a section when its own
    // numbers follow it ("4-1" under "4- أعمال الأرضيات"), and a note when
    // they don't ("1- السعر يشمل المونة"). Notes count up, so of two such
    // rows with one number over the same rows, the lower is a note when it
    // counts on from the merged row above it, and the section when it
    // starts again; and the upper is a note when it counts on by one from
    // the merged row right above it, the end of the notes before the
    // section's row.
    let numbered_note =
        |line: &Line| key(&line.number).filter(|n| !line.total && line.merged.is_some() && !n.contains('-'));
    let (mut counts_on, mut ends_notes) = (vec![false; lines.len()], vec![false; lines.len()]);
    // The number of the last such row, and of the row right above.
    let (mut above, mut before): (Option<u64>, Option<u64>) = (None, None);
    for (i, line) in lines.iter().enumerate() {
        let n = numbered_note(line).map(|n| n.parse::<u64>().ok());
        if let Some(n) = n {
            counts_on[i] = n >= above;
            ends_notes[i] = before.is_some() && before.and_then(|b| b.checked_add(1)) == n;
            above = n;
        }
        before = n.flatten();
    }
    let mut notes = vec![false; lines.len()];
    // The number of the nearest row below that is in the list's numbering,
    // and the merged row that gave it, if one did.
    let (mut below, mut from): (Option<String>, Option<usize>) = (None, None);
    for (i, line) in lines.iter().enumerate().rev() {
        let Some(n) = numbered_note(line) else {
            if let Some(n) = key(&line.number) {
                (below, from) = (Some(n), None);
            }
            continue;
        };
        let own = below.as_deref().and_then(|b| b.strip_prefix(n.as_str())).is_some_and(|rest| rest.starts_with('-'));
        match from.filter(|_| below.as_deref() == Some(n.as_str())) {
            Some(_) if ends_notes[i] => notes[i] = true,
            Some(lower) if counts_on[lower] => (notes[lower], from) = (true, Some(i)),
            Some(_) => notes[i] = true,
            None if own => (below, from) = (Some(n), Some(i)),
            None => notes[i] = true,
        }
    }
    // Where the items aren't numbered under their sections (a serial "1, 2,
    // 3", or no numbers), a merged numbered row is the section when it
    // stands over items: alone, or first of a run that starts again under
    // it ("1- أعمال اللياسة" over "1- السعر يشمل المونة"). A section's
    // number is above the last section's, and a title is short. A note
    // typed so can't be told from a title.
    let number = |line: &Line| numbered_note(line).and_then(|n| n.parse::<u64>().ok());
    let mut section: Option<u64> = None;
    for (i, line) in lines.iter().enumerate() {
        if numbered_note(line).is_none() {
            // A section typed in its own cells.
            if !line.total && line.unit.is_empty() && levels(&line.number) == 1 {
                section = key(&line.number).and_then(top);
            }
            continue;
        }
        let n = number(line);
        if !notes[i] {
            section = n;
            continue;
        }
        let run = lines[i..].iter().take_while(|line| numbered_note(line).is_some()).count();
        let first = i == 0 || numbered_note(&lines[i - 1]).is_none();
        let starts_again = lines.get(i + 1).and_then(&number) <= n;
        let title = line.text.lines().next().unwrap_or_default().chars().count() <= HEADING_CHARS;
        // Under the run, past rows of words alone: an item that has no
        // number with levels.
        let words = |line: &&Line| !line.total && line.unit.is_empty() && key(&line.number).is_none();
        let over_items = lines[i + run..]
            .iter()
            .find(|line| !words(line))
            .is_some_and(|line| !line.unit.is_empty() && key(&line.number).is_none_or(|n| !n.contains('-')));
        if first && starts_again && title && n > section && over_items {
            notes[i] = false;
            section = n;
        }
    }

    // The rows, and where each number was first seen.
    let (mut dates, mut unnumbered) = (Vec::new(), Vec::new());
    // Each unit the app doesn't know, as written, and its rows.
    let mut units: Vec<(String, Vec<u32>)> = Vec::new();
    // Sections by number, and items with the number as written.
    let (mut sections, mut items): (HashMap<String, u32>, HashMap<String, (u32, String)>) = Default::default();
    let (mut twice_sections, mut twice_items) = (Vec::new(), Vec::new());
    // Each list row's number as a key, and the section the rows are in.
    let mut keys: Vec<Option<String>> = Vec::new();
    let mut section: Option<String> = None;
    for (line, note) in lines.into_iter().zip(notes) {
        let Line { row, numbered, priced, number, text, unit, total, merged } = line;
        if total {
            continue;
        }
        let key = key(&number);
        // A note stays as typed; so does a merged row with the number of
        // the section it is in.
        if let Some(typed) = merged.filter(|_| unit.is_empty() && levels(&number) == 1)
            && (note || key == section)
        {
            list.rows.push(BillRow::Clause { number: String::new(), text: typed });
            keys.push(None);
            continue;
        }
        // "4-1" typed into a cell that isn't text is a date to Excel, stored
        // as its day's number: five digits, for any year since 1930.
        if matches!(numbered.map(|c| &c.value), Some(Value::Number(x)) if *x >= 10000.0) {
            dates.push(ListIssue::NumberReadAsDate { row, value: number.clone() });
        }
        if !unit.is_empty() {
            match &key {
                None if number.chars().any(char::is_alphanumeric) => {
                    unnumbered.push(ListIssue::NumberNotRead { row, number: number.clone() });
                }
                None => unnumbered.push(ListIssue::ItemWithoutNumber { row }),
                Some(n) => match items.get(n) {
                    // The same number again, or one that differs in what
                    // isn't read.
                    Some((first, written)) if item_label(written).is_empty() && item_label(&number).is_empty() => {
                        twice_items.push(ListIssue::ItemTwice { number: number.clone(), rows: [*first, row] });
                    }
                    Some((first, written)) => twice_items.push(ListIssue::ItemsReadAlike {
                        numbers: [written.clone(), number.clone()],
                        rows: [*first, row],
                    }),
                    None => {
                        items.insert(n.clone(), (row, number.clone()));
                    }
                },
            }
            if unit_kind(&unit) == UnitKind::Other {
                match units.iter_mut().find(|(written, _)| *written == unit) {
                    Some((_, rows)) => rows.push(row),
                    None => units.push((unit.clone(), vec![row])),
                }
            }
            list.rows.push(BillRow::Item { number, text, unit, price: price_in(priced) });
            keys.push(key);
        } else if levels(&number) == 1 {
            let n = key.clone().unwrap_or_default();
            match sections.get(&n) {
                Some(&first) => {
                    twice_sections.push(ListIssue::SectionTwice { number: number.clone(), rows: [first, row] });
                }
                None => {
                    sections.insert(n, row);
                }
            }
            // A title and a clause in one cell: the clause is what follows
            // the first line.
            let (title, clause) = text.split_once('\n').unwrap_or((&text, ""));
            list.rows.push(BillRow::Section { number, title: title.trim().to_string() });
            section = key.clone();
            keys.push(key);
            if !clause.trim().is_empty() {
                list.rows.push(BillRow::Clause { number: String::new(), text: clause.trim().to_string() });
                keys.push(None);
            }
        } else if levels(&number) > 1 && !text.contains('\n') && text.chars().count() <= HEADING_CHARS {
            list.rows.push(BillRow::Heading { number, title: text });
            keys.push(key);
        } else {
            list.rows.push(BillRow::Clause { number, text });
            keys.push(None);
        }
    }
    // A sub-heading with nothing numbered under it is likely an item that
    // lost its unit. What is over each number: "7" and "7-1" for "7-1-1".
    let mut over: HashSet<&str> = HashSet::new();
    for key in keys.iter().flatten() {
        over.extend(key.match_indices('-').map(|(at, _)| &key[..at]));
    }
    let bare: Vec<String> = list
        .rows
        .iter()
        .zip(&keys)
        // Lettered items under it are read as its own number.
        .filter(|(row, key)| {
            matches!(row, BillRow::Heading { .. })
                && !key.as_deref().is_some_and(|k| over.contains(k) || items.contains_key(k))
        })
        .map(|(row, _)| row.number().to_string())
        .collect();
    list.issues.extend(twice_sections);
    list.issues.extend(twice_items);
    if !bare.is_empty() {
        list.issues.push(ListIssue::HeadingsWithoutItems { numbers: bare });
    }
    if let Some((row, numbers)) = left_out {
        list.issues.push(ListIssue::LeftOutAfterTotal { row, numbers });
    }
    if let Some((row, rows)) = cut {
        list.issues.push(ListIssue::UnitRowsLeftOut { row, rows });
    }
    list.issues.extend(unnumbered);
    list.issues.extend(dates);
    list.issues.extend(units.into_iter().map(|(unit, rows)| ListIssue::UnknownUnit { unit, rows }));
    list.issues.extend(header_dates);
    Ok(list)
}

#[cfg(test)]
mod tests {
    use rust_xlsxwriter::{DocProperties, Format, Workbook, Worksheet};

    use super::*;

    /// What a fixture's number cell holds.
    #[derive(Clone, Copy)]
    enum No {
        Text(&'static str),
        Number(f64),
    }
    use No::{Number, Text};

    /// A bill's rows from `first` (from 1) down: number, description, unit.
    fn rows(sheet: &mut Worksheet, first: u32, rows: &[(No, &str, &str)]) {
        for (i, (number, text, unit)) in rows.iter().enumerate() {
            let r = first - 1 + i as u32;
            match number {
                Text("") => {}
                Text(s) => drop(sheet.write_string(r, 0, *s).unwrap()),
                Number(x) => drop(sheet.write_number(r, 0, *x).unwrap()),
            }
            for (col, s) in [(1, text), (3, unit)] {
                if !s.is_empty() {
                    sheet.write_string(r, col, *s).unwrap();
                }
            }
        }
    }

    fn headings(sheet: &mut Worksheet, row: u32, names: [&str; 6]) {
        for (col, name) in names.into_iter().enumerate() {
            sheet.write_string(row - 1, col as u16, name).unwrap();
        }
    }

    /// A list like the office's tidy copy: the project's lines in A3:B5, the
    /// total's label in B7, the band in B8, the headings in row 9.
    fn tidy() -> Vec<u8> {
        let mut book = Workbook::new();
        let sheet = book.add_worksheet().set_name("structural").unwrap();
        for (i, (label, value)) in
            [("المشروع  /", "مبنى تجريبي"), ("الموقع     /", "حي تجريبي  "), ("المرحلة   /", "الأعمال المعمارية")]
                .into_iter()
                .enumerate()
        {
            sheet.write_string(2 + i as u32, 0, label).unwrap();
            sheet.write_string(2 + i as u32, 1, value).unwrap();
        }
        sheet.write_string(6, 1, "إجمالي تكلفة الاعمال المعمارية:").unwrap();
        sheet.write_string(7, 1, "الأعمال المعمارية ").unwrap();
        sheet.write_formula(7, 6, "=F9").unwrap();
        headings(sheet, 9, ["البند", "وصف البند", "الكمية", "الوحدة", "السعر", "إجمالي"]);
        rows(
            sheet,
            10,
            &[
                (Text("1"), "أعمال اللياسة ", ""),
                (Text("-"), "طبقة من اللياسة الاسمنتية فوق الاسطح الخرسانية", ""),
                (Text("1-1"), "لياسة   داخلية", "م2"),
                (Text("1-2"), "لياسة خارجية", "م2 "),
                (Text("4"), "أعمال الأرضيات", ""),
                (Text(""), "كافة الأعمال حسب المواصفات", ""),
                (Text("4-1"), "بلاط تيرازو", "م2"),
                (Text("7"), "أعمال الأبواب", ""),
                (Text("7-1"), "الأبواب المعدنية :", ""),
                (Text("7-1-1"), "باب معدني", "عدد"),
                (Text("10"), "أعمال الوزرات", ""),
                (Text("10-1"), "وزرة رخام", "م.ط"),
                (Number(11.0), "تجهيز الموقع", " مقطوعية "),
                (Text(""), "إجمالي الأعمال", ""),
            ],
        );
        // A price on 4-1 (row 16), a quantity on 1-1, and a formula total.
        sheet.write_number(15, 4, 85.0).unwrap();
        sheet.write_number(11, 2, 900.0).unwrap();
        sheet.write_formula(11, 5, "=C12*E12").unwrap();
        // A price of nothing is no price.
        sheet.write_number(12, 4, 0.0).unwrap();
        book.save_to_buffer().unwrap()
    }

    fn section(number: &str, title: &str) -> BillRow {
        BillRow::Section { number: number.into(), title: title.into() }
    }

    fn clause(number: &str, text: &str) -> BillRow {
        BillRow::Clause { number: number.into(), text: text.into() }
    }

    fn item(number: &str, text: &str, unit: &str) -> BillRow {
        BillRow::Item { number: number.into(), text: text.into(), unit: unit.into(), price: None }
    }

    #[test]
    fn a_tidy_list_is_read_row_by_row() {
        let list = import(&tidy(), "list.xlsx").unwrap();
        assert_eq!((list.source.as_str(), list.sheet.as_str()), ("list.xlsx", "structural"));
        // Labels and values as written, their ends trimmed.
        assert_eq!(
            list.header,
            [
                ("المشروع  /".to_string(), "مبنى تجريبي".to_string()),
                ("الموقع     /".to_string(), "حي تجريبي".to_string()),
                ("المرحلة   /".to_string(), "الأعمال المعمارية".to_string()),
            ]
        );
        assert_eq!(list.total_label, "إجمالي تكلفة الاعمال المعمارية:");
        assert_eq!(list.band, "الأعمال المعمارية");
        assert_eq!(
            list.rows,
            [
                section("1", "أعمال اللياسة"),
                clause("-", "طبقة من اللياسة الاسمنتية فوق الاسطح الخرسانية"),
                // Spaces inside a description are the office's line breaks.
                item("1-1", "لياسة   داخلية", "م2"),
                item("1-2", "لياسة خارجية", "م2"),
                section("4", "أعمال الأرضيات"),
                clause("", "كافة الأعمال حسب المواصفات"),
                BillRow::Item {
                    number: "4-1".into(), text: "بلاط تيرازو".into(), unit: "م2".into(), price: Some(85.0)
                },
                section("7", "أعمال الأبواب"),
                BillRow::Heading { number: "7-1".into(), title: "الأبواب المعدنية :".into() },
                item("7-1-1", "باب معدني", "عدد"),
                section("10", "أعمال الوزرات"),
                item("10-1", "وزرة رخام", "م.ط"),
                // A top-level item, its number stored as a number.
                item("11", "تجهيز الموقع", "مقطوعية"),
            ]
        );
        assert_eq!(list.issues, []);
    }

    /// A list like the office's other copies: headings in row 7 under other
    /// names, and rows that don't follow the pattern.
    fn messy() -> Vec<u8> {
        let mut book = Workbook::new();
        book.add_worksheet().set_name("ملاحظات").unwrap().write_string(0, 0, "لا بنود هنا").unwrap();
        let hidden = book.add_worksheet().set_name("قديم").unwrap();
        headings(hidden, 1, ["البند", "وصف البند", "الكمية", "الوحدة", "السعر", "إجمالي"]);
        rows(hidden, 2, &[(Text("1-1"), "بند قديم", "م2")]);
        hidden.set_hidden(true);
        let sheet = book.add_worksheet().set_name("Sheet1").unwrap();
        sheet.write_string(1, 0, "المشروع").unwrap();
        sheet.write_string(1, 1, "مبنى تجريبي").unwrap();
        sheet.write_string(2, 0, "الموقع").unwrap();
        sheet.write_string(2, 1, "حي تجريبي").unwrap();
        sheet.write_string(4, 1, "إجمالي تكلفة الاعمال المعمارية :").unwrap();
        sheet.write_number(5, 0, 2.0).unwrap();
        sheet.write_string(5, 1, "نوع الاعمال / المعمارية").unwrap();
        headings(sheet, 7, ["رقم البند", "البيان", "الكمية", "وحدة القياس", "سعر الوحدة (ريال)", "المبلغ"]);
        let long = "توريد وتركيب حسب المواصفات والمخططات والسعر يشمل جميع ما يلزم لإنهاء العمل على الوجه الأكمل";
        assert!(long.chars().count() > HEADING_CHARS);
        rows(
            sheet,
            8,
            &[
                (Text("1"), "أعمال المباني :\nتوريد وبناء مباني البلوك", ""),
                (Text("1-1"), "مباني خارجية", "م2"),
                (Text("2"), "الأعمال المعدنية", ""),
                (Text("2-1"), "درابزين", "متر طولي"),
                (Text(""), "سلم بحاري", "بالعدد"),
                (Text(""), "يشمل الدهان", ""),
                (Text("2"), "أعمال العزل", ""),
                (Text("5-1"), long, ""),
                (Text("4-3"), "بلاط الممرات", ""),
                (Text("4-3-1"), "بلاط بورسلان", "م2"),
                (Text("7-7"), "باب خشب مزدوج", ""),
                (Number(45658.0), "شباك ألمنيوم", "عدد"),
                (Text(""), "مظلة سيارات", "مقطوعية "),
                (Text("9-1"), "دهان خاص", "لتر"),
                (Text("٩-١"), "دهان آخر", "م2"),
                (Text(""), "الإجمالي", ""),
                // Totals as other hands type them, and words that only
                // start like one.
                (Text(""), "اجمالى القسم", ""),
                (Text(""), "المجموع:", ""),
                (Text(""), "الإجمـــالي شامل الضريبة", ""),
                (Text(""), "ضريبة القيمة المضافة (15%)", ""),
                (Text(""), "مجموعة أبواب :", ""),
                (Text(""), "ضريبة القيمة المضافة غير مشمولة في الأسعار", ""),
                (Text("9-2"), "دهان ثالث", "م2"),
                (Text(""), "الإجمالي", ""),
            ],
        );
        // 2-2's number spans its two rows.
        sheet.merge_range(11, 0, 12, 0, "2-2", &Format::new()).unwrap();
        book.add_worksheet().set_name("Sheet2").unwrap().write_string(0, 0, "ملاحظات أخرى").unwrap();
        book.save_to_buffer().unwrap()
    }

    #[test]
    fn a_messy_list_is_read_and_its_oddities_named() {
        let list = import(&messy(), "list.xlsx").unwrap();
        assert_eq!(list.sheet, "Sheet1");
        assert_eq!(
            list.header,
            [("المشروع".to_string(), "مبنى تجريبي".to_string()), ("الموقع".to_string(), "حي تجريبي".to_string())]
        );
        assert_eq!(list.total_label, "إجمالي تكلفة الاعمال المعمارية :");
        // The band's row has a whole number beside it, so it is no pair.
        assert_eq!(list.band, "نوع الاعمال / المعمارية");
        let long = "توريد وتركيب حسب المواصفات والمخططات والسعر يشمل جميع ما يلزم لإنهاء العمل على الوجه الأكمل";
        assert_eq!(
            list.rows,
            [
                // A title and a clause in one cell.
                section("1", "أعمال المباني :"),
                clause("", "توريد وبناء مباني البلوك"),
                item("1-1", "مباني خارجية", "م2"),
                section("2", "الأعمال المعدنية"),
                item("2-1", "درابزين", "متر طولي"),
                // A merged number is in its first row; the second is words.
                item("2-2", "سلم بحاري", "بالعدد"),
                clause("", "يشمل الدهان"),
                section("2", "أعمال العزل"),
                // Too long for a sub-heading.
                clause("5-1", long),
                BillRow::Heading { number: "4-3".into(), title: "بلاط الممرات".into() },
                item("4-3-1", "بلاط بورسلان", "م2"),
                BillRow::Heading { number: "7-7".into(), title: "باب خشب مزدوج".into() },
                item("45658", "شباك ألمنيوم", "عدد"),
                item("", "مظلة سيارات", "مقطوعية"),
                item("9-1", "دهان خاص", "لتر"),
                item("٩-١", "دهان آخر", "م2"),
                clause("", "مجموعة أبواب :"),
                clause("", "ضريبة القيمة المضافة غير مشمولة في الأسعار"),
                item("9-2", "دهان ثالث", "م2"),
            ]
        );
        assert_eq!(
            list.issues,
            [
                ListIssue::SectionTwice { number: "2".into(), rows: [10, 14] },
                ListIssue::ItemTwice { number: "٩-١".into(), rows: [21, 22] },
                ListIssue::HeadingsWithoutItems { numbers: vec!["7-7".into()] },
                ListIssue::ItemWithoutNumber { row: 20 },
                ListIssue::NumberReadAsDate { row: 19, value: "45658".into() },
                ListIssue::UnknownUnit { unit: "لتر".into(), rows: vec![21] },
            ]
        );
    }

    #[test]
    fn headings_are_found_by_their_words() {
        for (written, name) in [
            ("سعر الوحدة (ريال)", "سعر الوحدة"),
            ("الوحدة:", "الوحدة"),
            ("الوحدة :", "الوحدة"),
            ("  وصـف   البند ", "وصف البند"),
            ("الإجمالي (ريال) :", "الاجمالي"),
            ("الوحده", "الوحدة"),
        ] {
            assert_eq!(heading(written), heading(name), "{written}");
        }
        assert_ne!(heading("وحدة القياس"), heading("الوحدة"));
        // A unit heading alone is no bill, nor are headings past the
        // sheet's first rows.
        let book = |row: u32, names: [&str; 6]| {
            let mut book = Workbook::new();
            let sheet = book.add_worksheet();
            headings(sheet, row, names);
            rows(sheet, row + 1, &[(Text("1-1"), "بند", "م2")]);
            book.save_to_buffer().unwrap()
        };
        let names = ["البند", "وصف البند", "الكمية", "الوحدة", "السعر", "إجمالي"];
        // Under a cover page too, but not anywhere down the sheet.
        assert_eq!(import(&book(200, names), "x").unwrap().rows.len(), 1);
        assert_eq!(import(&book(201, names), "x"), Err(ImportError::NoHeadings));
        assert_eq!(import(&book(3, ["", "", "الكمية", "الوحدة", "السعر", ""]), "x"), Err(ImportError::NoHeadings));
        // Without a heading over the descriptions there is no list to
        // read: better refused than imported with every description empty.
        assert_eq!(import(&book(3, ["م", "", "", "وحدة", "", ""]), "x"), Err(ImportError::NoHeadings));
        assert_eq!(import(&book(3, ["م", "", "", "الوحدة", "السعر", "رقم البند"]), "x"), Err(ImportError::NoHeadings));
        // Not when the next column is headed as something else, and a
        // long cell is a note, not a heading.
        assert_eq!(import(&book(3, ["البند", "الكمية", "", "الوحدة", "السعر", ""]), "x"), Err(ImportError::NoHeadings));
        let note = format!("البيان ({})", "تفاصيل ".repeat(12));
        assert_eq!(import(&book(3, ["", &note, "", "الوحدة", "", ""]), "x"), Err(ImportError::NoHeadings));
        // "البند" alone, merged over the numbers and the descriptions.
        let list = import(&book(3, ["البند", "", "", "الوحدة", "", ""]), "x").unwrap();
        assert_eq!(list.rows, [item("1-1", "بند", "م2")]);
        // A description heading beside the unit's is enough.
        let list = import(&book(3, ["", "الوصف", "", "وحدة", "", ""]), "x").unwrap();
        assert_eq!(list.rows, [item("", "بند", "م2")]);
        assert_eq!(list.issues, [ListIssue::ItemWithoutNumber { row: 4 }]);
        // "البند" heads the descriptions when another column has the
        // numbers, as contractors' bills are headed.
        for names in [
            ["م", "البند", "الكمية", "الوحدة", "سعر الوحدة", "الإجمالي"],
            ["رقم البند", "البند", "الكمية", "الوحدة", "السعر", "الإجمالي"],
            ["م", "بيان الأعمال", "الكمية", "الوحدة", "الفئة", "الجملة"],
            ["البند", "وصف الأعمال", "الكمية", "وحدة القياس", "السعر", "المبلغ"],
        ] {
            assert_eq!(import(&book(1, names), "x").unwrap().rows, [item("1-1", "بند", "م2")], "{names:?}");
        }
    }

    /// A sheet written cell by cell: each cell's row and column from 0.
    fn sheet_of(cells: &[(u32, u16, No)]) -> Vec<u8> {
        let mut book = Workbook::new();
        let sheet = book.add_worksheet();
        for (row, col, value) in cells {
            match value {
                Text(s) => drop(sheet.write_string(*row, *col, *s).unwrap()),
                Number(x) => drop(sheet.write_number(*row, *col, *x).unwrap()),
            }
        }
        book.save_to_buffer().unwrap()
    }

    #[test]
    fn headings_are_found_where_other_offices_put_them() {
        // A serial number before the item's own number.
        let serial = sheet_of(&[
            (0, 0, Text("م")),
            (0, 1, Text("رقم البند")),
            (0, 2, Text("وصف البند")),
            (0, 3, Text("الوحدة")),
            (1, 1, Text("4")),
            (1, 2, Text("أعمال الأرضيات")),
            (2, 0, Number(1.0)),
            (2, 1, Text("4-1")),
            (2, 2, Text("بلاط")),
            (2, 3, Text("م2")),
        ]);
        let list = import(&serial, "x").unwrap();
        assert_eq!(list.rows, [section("4", "أعمال الأرضيات"), item("4-1", "بلاط", "م2")]);
        assert_eq!(list.issues, []);
        // Headings on two rows: the unit's under a group heading, the
        // number's and the description's merged down beside it. The upper
        // row is no project line.
        let two_rows = sheet_of(&[
            (0, 0, Text("المشروع /")),
            (0, 1, Text("مبنى تجريبي")),
            (2, 0, Text("م")),
            (2, 1, Text("البيان")),
            (2, 2, Text("الكميات")),
            (2, 4, Text("الفئة")),
            (3, 2, Text("الوحدة")),
            (3, 3, Text("الكمية")),
            (4, 0, Text("1-1")),
            (4, 1, Text("بند")),
            (4, 2, Text("م2")),
            (4, 4, Number(12.5)),
        ]);
        let list = import(&two_rows, "x").unwrap();
        assert_eq!(list.header, [("المشروع /".to_string(), "مبنى تجريبي".to_string())]);
        assert_eq!(
            list.rows,
            [BillRow::Item { number: "1-1".into(), text: "بند".into(), unit: "م2".into(), price: Some(12.5) }]
        );
        // Marks that aren't seen, pasted in with the words.
        let marked = sheet_of(&[
            (0, 0, Text("البند\u{200F}")),
            (0, 1, Text("\u{202B}وصف البند\u{202C}")),
            (0, 3, Text("الوحدة\u{200F}")),
            (1, 0, Text("\u{200E}1-1\u{200F}")),
            (1, 1, Text("\u{200F}بلاط\u{200C}ها\u{200F}")),
            (1, 3, Text("م\u{200F}2\u{FEFF}")),
        ]);
        let list = import(&marked, "x").unwrap();
        assert_eq!(list.rows, [item("1-1", "بلاط\u{200C}ها", "م2")], "a joiner inside a word is the word's");
        assert_eq!(list.issues, []);
    }

    #[test]
    fn rows_merged_across_the_table_keep_their_words() {
        // A merged row's words are in its first cell, the number's column.
        let merged = sheet_of(&[
            (0, 0, Text("البند")),
            (0, 1, Text("وصف البند")),
            (0, 3, Text("الوحدة")),
            (1, 0, Text("1- أعمال اللياسة")),
            (2, 0, Text("1 - 1")),
            (2, 1, Text("لياسة داخلية")),
            (2, 3, Text("م2")),
            (3, 0, Text("1 - 2")),
            (3, 1, Text("لياسة خارجية")),
            (3, 3, Text("م2")),
            (4, 0, Text("إجمالي القسم الأول")),
            (5, 0, Text("٧ أعمال الأبواب")),
            (6, 0, Text("7 - 1")),
            (6, 1, Text("الأبواب المعدنية")),
            (7, 0, Text("7 - 1 - 1")),
            (7, 1, Text("باب معدني")),
            (7, 3, Text("عدد")),
            (8, 0, Text("ثالثاً: أعمال الدهانات")),
            (9, 0, Text("8-1")),
            (9, 1, Text("دهان")),
            (9, 3, Text("م2")),
            // A numbered subtotal is a total too.
            (10, 0, Text("8")),
            (10, 1, Text("إجمالي أعمال الدهانات")),
            (11, 0, Text("الاجمالي")),
            // Under the last total: a summary, notes and signatures.
            (13, 1, Text("ملخص الأعمال")),
            (14, 0, Text("1")),
            (14, 1, Text("أعمال اللياسة")),
            (15, 0, Text("7")),
            (15, 1, Text("أعمال الأبواب")),
            (16, 1, Text("الإجمالي")),
            (17, 1, Text("ملاحظات:")),
            (18, 0, Text("1")),
            (18, 1, Text("الأسعار لا تشمل ضريبة القيمة المضافة")),
            (20, 1, Text("المهندس المشرف")),
        ]);
        let list = import(&merged, "x").unwrap();
        assert_eq!(
            list.rows,
            [
                section("1", "أعمال اللياسة"),
                // A number typed with spaces is the same number.
                item("1-1", "لياسة داخلية", "م2"),
                item("1-2", "لياسة خارجية", "م2"),
                section("7", "أعمال الأبواب"),
                BillRow::Heading { number: "7-1".into(), title: "الأبواب المعدنية".into() },
                item("7-1-1", "باب معدني", "عدد"),
                clause("", "ثالثاً: أعمال الدهانات"),
                item("8-1", "دهان", "م2"),
            ]
        );
        assert_eq!(list.issues, [], "what is under the last total isn't read as sections");
    }

    /// A sheet of text cells: each row's cells from column A, "" for none.
    /// A cell written "#25" is the number 25.
    fn table(rows: &[&[&str]]) -> Vec<u8> {
        let mut book = Workbook::new();
        let sheet = book.add_worksheet();
        for (r, row) in rows.iter().enumerate() {
            for (c, cell) in row.iter().enumerate().filter(|(_, cell)| !cell.is_empty()) {
                match cell.strip_prefix('#').and_then(|number| number.parse::<f64>().ok()) {
                    Some(number) => drop(sheet.write_number(r as u32, c as u16, number).unwrap()),
                    None => drop(sheet.write_string(r as u32, c as u16, *cell).unwrap()),
                }
            }
        }
        book.save_to_buffer().unwrap()
    }

    /// A list's rows, a line each: "section 4 أعمال الأرضيات", "item 4-1 بلاط [م2]".
    fn lines(list: &ItemList) -> Vec<String> {
        let line = |row: &BillRow| match row {
            BillRow::Section { number, title } => format!("section {number} {title}"),
            BillRow::Heading { number, title } => format!("heading {number} {title}"),
            BillRow::Clause { number, text } if number.is_empty() => format!("clause {text}"),
            BillRow::Clause { number, text } => format!("clause {number} {text}"),
            BillRow::Item { number, text, unit, .. } => format!("item {number} {text} [{unit}]"),
        };
        list.rows.iter().map(line).collect()
    }

    #[test]
    fn the_items_number_is_told_from_a_serial() {
        let floors = ["section 4 أعمال الأرضيات", "item 4-1 بلاط تيرازو [م2]", "item 4-2 بلاط بورسلان [م2]"];
        // A serial "م" before the numbers, under each word offices head
        // them with.
        for (serial, number, text) in [
            ("م", "البند", "وصف البند"),
            ("ت", "رقم", "الوصف"),
            ("مسلسل", "الرقم", "بيان الأعمال"),
            ("التسلسل", "الرقم", "المواصفات"),
        ] {
            let sheet = table(&[
                &[serial, number, text, "الكمية", "الوحدة"],
                &["", "4", "أعمال الأرضيات"],
                &["1", "4-1", "بلاط تيرازو", "10", "م2"],
                &["2", "4-2", "بلاط بورسلان", "10", "م2"],
            ]);
            let list = import(&sheet, "x").unwrap();
            assert_eq!((lines(&list), &list.issues), (floors.map(String::from).to_vec(), &vec![]), "{serial} {number}");
        }
        // The other way round: the numbers before the serial.
        let sheet = table(&[
            &["البند", "م", "وصف البند", "الوحدة"],
            &["4", "", "أعمال الأرضيات"],
            &["4-1", "1", "بلاط تيرازو", "م2"],
            &["4-2", "2", "بلاط بورسلان", "م2"],
        ]);
        assert_eq!(lines(&import(&sheet, "x").unwrap()), floors);
        // "البند" with names under it is no number: the serial is all the
        // numbers there are, and each name is read before its description.
        let sheet = table(&[
            &["م", "البند", "وصف البند", "الوحدة"],
            &["", "أعمال التشطيبات"],
            &["1", "الوزرات", "من نفس نوع البلاط ارتفاع 10 سم", "م.ط"],
            &["2", "دهان", "", "م2"],
            &["3", "بلاط", "تيرازو 30×30", "م2"],
        ]);
        assert_eq!(
            lines(&import(&sheet, "x").unwrap()),
            [
                "clause أعمال التشطيبات",
                "item 1 الوزرات\nمن نفس نوع البلاط ارتفاع 10 سم [م.ط]",
                "item 2 دهان [م2]",
                "item 3 بلاط\nتيرازو 30×30 [م2]"
            ]
        );
        // With no number column at all, and the names' heading on the row
        // above the unit's.
        let sheet = table(&[&["البند", "الوصف", "الوحدة"], &["الوزرات", "ارتفاع 10 سم", "م.ط"]]);
        assert_eq!(lines(&import(&sheet, "x").unwrap()), ["item  الوزرات\nارتفاع 10 سم [م.ط]"]);
        let sheet = table(&[
            &["م", "البند", "الوصف", "الكمية", ""],
            &["", "", "", "العدد", "الوحدة"],
            &["1", "الوزرات", "ارتفاع 10 سم", "10", "م.ط"],
        ]);
        assert_eq!(lines(&import(&sheet, "x").unwrap()), ["item 1 الوزرات\nارتفاع 10 سم [م.ط]"]);
        // A name is a word without digits, in most rows: lettered numbers
        // and codes are numbers as written.
        let sheet = table(&[
            &["البند", "الوصف", "الوحدة"],
            &["ع-1", "بلاط تيرازو", "م2"],
            &["كهر", "مفتاح إنارة", "عدد"],
            &["أ", "دهان بلاستيك", "م2"],
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(
            lines(&list),
            ["item ع-1 بلاط تيرازو [م2]", "item كهر مفتاح إنارة [عدد]", "item أ دهان بلاستيك [م2]"],
            "one name of three"
        );
        assert_eq!(
            list.issues[0].text(),
            "Row 2: the item's number «ع-1» isn't read as a number, so finishes can't use it. A number is digits joined by dashes or dots, like 4-1."
        );
        let sheet = table(&[&["البند", "الوصف", "الوحدة"], &["كهر", "مفتاح إنارة", "عدد"], &["صحي", "مغسلة", "عدد"]]);
        assert_eq!(lines(&import(&sheet, "x").unwrap())[1], "item  صحي\nمغسلة [عدد]", "three letters are a name");
        let sheet = table(&[&["البند", "الوصف", "الوحدة"], &["كه", "مفتاح إنارة", "عدد"], &["صح", "مغسلة", "عدد"]]);
        assert_eq!(lines(&import(&sheet, "x").unwrap())[1], "item صح مغسلة [عدد]", "two are not");
        let sheet =
            table(&[&["البند", "الوصف", "الوحدة"], &["كهر-01", "مفتاح إنارة", "عدد"], &["صحي-02", "مغسلة", "عدد"]]);
        assert_eq!(lines(&import(&sheet, "x").unwrap())[1], "item صحي-02 مغسلة [عدد]", "a code has digits");
        // And with no other heading for the descriptions, it heads them.
        let sheet = table(&[&["م", "البند", "الوحدة"], &["1", "بلاط تيرازو", "م2"], &["2", "دهان بلاستيك", "م2"]]);
        assert_eq!(lines(&import(&sheet, "x").unwrap()), ["item 1 بلاط تيرازو [م2]", "item 2 دهان بلاستيك [م2]"]);
        // Each description typed after its number in the one cell.
        let sheet = table(&[
            &["البند", "الوحدة", "الكمية"],
            &["المشروع: فيلا"],
            &["1- أعمال اللياسة"],
            &["1-1 لياسة داخلية", "م2", "10"],
            &["1-2) لياسة خارجية", "م2", "10"],
            &["لياسة أسقف", "م2", "10"],
            &["إجمالي أعمال اللياسة"],
            &["2- أعمال الدهانات"],
            &["1- السعر يشمل المعجون"],
            &["2-1 دهان بلاستيك", "م2", "10"],
            &["2-2 دهان زيتي", "م2", "10"],
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(
            lines(&list),
            [
                "clause المشروع: فيلا",
                "section 1 أعمال اللياسة",
                "item 1-1 لياسة داخلية [م2]",
                "item 1-2 لياسة خارجية [م2]",
                "item  لياسة أسقف [م2]",
                "section 2 أعمال الدهانات",
                "clause 1- السعر يشمل المعجون",
                "item 2-1 دهان بلاستيك [م2]",
                "item 2-2 دهان زيتي [م2]",
            ]
        );
        assert_eq!(list.issues, [ListIssue::ItemWithoutNumber { row: 6 }]);
        // A project's line above such headings is read once, not as its
        // own label.
        let sheet = table(&[&["المشروع: فيلا سكنية"], &["البند", "الوحدة"], &["1-1 لياسة داخلية", "م2"]]);
        assert_eq!(import(&sheet, "x").unwrap().header, [("المشروع:".to_string(), "فيلا سكنية".to_string())]);
        // And one with its value in the next cell is read from the two.
        let sheet = table(&[&["المشروع", "فيلا سكنية"], &["البند", "الوحدة"], &["1-1 لياسة داخلية", "م2"]]);
        assert_eq!(import(&sheet, "x").unwrap().header, [("المشروع".to_string(), "فيلا سكنية".to_string())]);
        // Alone, it heads the descriptions of a list without numbers.
        let sheet = table(&[
            &["البند", "الوحدة", "الكمية", "السعر"],
            &["بلاط تيرازو", "م2", "10"],
            &["دهان بلاستيك", "م2", "20"],
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(lines(&list), ["item  بلاط تيرازو [م2]", "item  دهان بلاستيك [م2]"]);
        assert_eq!(list.issues, [ListIssue::ItemWithoutNumber { row: 2 }, ListIssue::ItemWithoutNumber { row: 3 }]);
        // Its words under it, typed in the first of two cells it is merged
        // over.
        let sheet =
            table(&[&["م", "البند", "", "الوحدة"], &["1", "بلاط تيرازو", "", "م2"], &["2", "دهان بلاستيك", "", "م2"]]);
        assert_eq!(lines(&import(&sheet, "x").unwrap()), ["item 1 بلاط تيرازو [م2]", "item 2 دهان بلاستيك [م2]"]);
        // Merged over the numbers and the descriptions, where few rows
        // have a number, or the numbers are letters.
        let sheet = table(&[
            &["م", "البند", "", "الوحدة"],
            &["1", "4-1", "بلاط تيرازو", "م2"],
            &["2", "", "وزرة رخام", "م.ط"],
            &["3", "", "دهان بلاستيك", "م2"],
        ]);
        assert_eq!(
            lines(&import(&sheet, "x").unwrap()),
            ["item 4-1 بلاط تيرازو [م2]", "item  وزرة رخام [م.ط]", "item  دهان بلاستيك [م2]"]
        );
        let sheet = table(&[&["البند", "", "الوحدة"], &["أ", "بلاط تيرازو", "م2"], &["ب", "دهان بلاستيك", "م2"]]);
        assert_eq!(lines(&import(&sheet, "x").unwrap()), ["item أ بلاط تيرازو [م2]", "item ب دهان بلاستيك [م2]"]);
        // Numbers under it beside a heading the app doesn't know: the
        // descriptions aren't guessed.
        let sheet = table(&[
            &["م", "البند", "التفاصيل", "الوحدة"],
            &["1", "4-1", "بلاط تيرازو", "م2"],
            &["2", "4-2", "دهان بلاستيك", "م2"],
        ]);
        assert!(
            matches!(import(&sheet, "x"), Err(ImportError::NoHeadings)),
            "{:?}",
            import(&sheet, "x").map(|l| lines(&l))
        );
        // Merged over the numbers and the descriptions, with a serial
        // before it.
        let sheet = table(&[
            &["م", "البند", "", "الوحدة"],
            &["", "4", "أعمال الأرضيات"],
            &["1", "4-1", "بلاط تيرازو", "م2"],
            &["2", "4-2", "بلاط بورسلان", "م2"],
        ]);
        assert_eq!(lines(&import(&sheet, "x").unwrap()), floors);
        // A column of numbers is one where most rows with a unit have one.
        let sheet = table(&[
            &["م", "البند", "وصف البند", "الوحدة"],
            &["1", "7", "بلاط تيرازو", "م2"],
            &["2", "وزرة", "وزرة رخام", "م.ط"],
            &["3", "9", "بلاط بورسلان", "م2"],
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(lines(&list)[0], "item 7 بلاط تيرازو [م2]", "two of three");
        assert_eq!(list.issues, [ListIssue::NumberNotRead { row: 3, number: "وزرة".into() }]);
        let sheet = table(&[
            &["م", "البند", "وصف البند", "الوحدة"],
            &["1", "7", "بلاط تيرازو", "م2"],
            &["2", "وزرة", "وزرة رخام", "م.ط"],
        ]);
        assert_eq!(lines(&import(&sheet, "x").unwrap())[0], "item 1 بلاط تيرازو [م2]", "one of two is not most");
        // Rows without a unit don't count: a section's clauses have no
        // serial, and the items under them all do.
        let sheet = table(&[
            &["م", "رقم", "وصف البند", "الوحدة"],
            &["", "", "أعمال الأرضيات"],
            &["", "", "كافة الأعمال حسب المواصفات"],
            &["", "", "السعر يشمل المونة"],
            &["1", "أ", "بلاط تيرازو", "م2"],
            &["2", "ب", "بلاط بورسلان", "م2"],
        ]);
        assert_eq!(lines(&import(&sheet, "x").unwrap())[3], "item 1 بلاط تيرازو [م2]");
        // Or one with a number in levels anywhere under it: sub-headings
        // numbered, and the sizes priced under them not.
        let sheet = table(&[
            &["م", "رقم البند", "وصف البند", "الوحدة"],
            &["", "4", "أعمال الأرضيات"],
            &["", "4 - 1", "توريد وتركيب بلاط بورسلان:"],
            &["1", "", "مقاس 60×60 سم", "م2"],
            &["2", "", "مقاس 30×30 سم", "م2"],
            &["3", "", "مقاس 20×20 سم", "م2"],
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(
            lines(&list)[..3],
            ["section 4 أعمال الأرضيات", "heading 4-1 توريد وتركيب بلاط بورسلان:", "item  مقاس 60×60 سم [م2]"]
        );
        // A whole number under it is not enough: a serial that holds the
        // numbers still does.
        let sheet = table(&[
            &["م", "رقم البند", "وصف البند", "الوحدة"],
            &["", "4", "أعمال الأرضيات"],
            &["1", "", "مقاس 60×60 سم", "م2"],
            &["2", "", "مقاس 30×30 سم", "م2"],
        ]);
        assert_eq!(lines(&import(&sheet, "x").unwrap())[1], "item 1 مقاس 60×60 سم [م2]");
        // Of two columns of numbers, the item's own comes first wherever
        // it stands; and a serial of letters is all the numbers a list of
        // "البند" descriptions has.
        let sheet = table(&[
            &["الرقم", "رقم البند", "وصف البند", "الوحدة"],
            &["1", "4-1", "بلاط تيرازو", "م2"],
            &["2", "4-2", "بلاط بورسلان", "م2"],
        ]);
        assert_eq!(lines(&import(&sheet, "x").unwrap())[0], "item 4-1 بلاط تيرازو [م2]");
        let sheet = table(&[&["م", "البند", "الوحدة"], &["أ", "بلاط تيرازو", "م2"], &["ب", "دهان بلاستيك", "م2"]]);
        assert_eq!(lines(&import(&sheet, "x").unwrap()), ["item أ بلاط تيرازو [م2]", "item ب دهان بلاستيك [م2]"]);
        // Headings in two languages, a dot after a serial's, and "#".
        for (serial, number) in [("م.", "رقم البند / Item No."), ("#", "Item\nالبند"), ("ر.م", "No.")] {
            let sheet = table(&[
                &[serial, number, "Description / وصف البند", "الكمية\nQty", "Unit\nالوحدة", "السعر (ريال) / Rate"],
                &["", "4", "أعمال الأرضيات"],
                &["1", "4-1", "بلاط تيرازو", "10", "م2", "#25"],
                &["2", "4-2", "بلاط بورسلان", "10", "م2"],
            ]);
            let list = import(&sheet, "x").unwrap();
            assert_eq!((lines(&list), &list.issues), (floors.map(String::from).to_vec(), &vec![]), "{serial} {number}");
            assert!(matches!(list.rows[1], BillRow::Item { price: Some(25.0), .. }), "{serial}");
        }
        // Each serial's heading, where it is all the numbers there are.
        for serial in ["ت", "مسلسل", "التسلسل", "ر.م", "#"] {
            let sheet = table(&[&[serial, "وصف البند", "الوحدة"], &["1", "بلاط تيرازو", "م2"]]);
            assert_eq!(lines(&import(&sheet, "x").unwrap()), ["item 1 بلاط تيرازو [م2]"], "{serial}");
        }
        // A dash where an item has no number is no number to read.
        let sheet = table(&[&["البند", "وصف البند", "الوحدة"], &["-", "بلاط", "م2"]]);
        assert_eq!(import(&sheet, "x").unwrap().issues, [ListIssue::ItemWithoutNumber { row: 2 }]);
        // A serial under a heading the app doesn't know is not read.
        let sheet = table(&[&["م.م", "وصف البند", "الوحدة"], &["1", "بلاط تيرازو", "م2"]]);
        assert_eq!(lines(&import(&sheet, "x").unwrap()), ["item  بلاط تيرازو [م2]"]);
    }

    #[test]
    fn a_lump_sum_typed_across_the_quantity_and_the_unit_is_an_item() {
        let sheet = table(&[
            &["البند", "وصف البند", "الكمية", "الوحدة", "السعر", "إجمالي"],
            &["11", "أعمال عامة"],
            // A unit the app knows, with a number or without.
            &["11-1", "تجهيز الموقع", "مقطوعية"],
            &["", "نظافة الموقع", "بالمقطوع"],
            // Any word, in a row with a number or a price.
            &["11-3", "اختبارات المواد", "مبلغ احتياطي"],
            &["", "حراسة الموقع", "شهري", "", "#500"],
            // In a row with neither it is no unit: a signature's words.
            &["", "المقاول", "المهندس المشرف"],
            &["", "المالك", "المهندس المشرف", "", "#0"],
            // A number in the quantity's cell is no unit, and neither is a
            // total's label.
            &["11-4", "إزالة المخلفات", "#3"],
            &["", "الإجمالي", "الإجمالي", "", "#500"],
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(
            lines(&list),
            [
                "section 11 أعمال عامة",
                "item 11-1 تجهيز الموقع [مقطوعية]",
                "item  نظافة الموقع [بالمقطوع]",
                "item 11-3 اختبارات المواد [مبلغ احتياطي]",
                "item  حراسة الموقع [شهري]",
                "clause المقاول",
                "clause المالك",
                "heading 11-4 إزالة المخلفات"
            ]
        );
        // A word in the quantity's cell of a row without words is none,
        // whatever the word.
        let sheet = table(&[
            &["البند", "وصف البند", "الكمية", "الوحدة"],
            &["1-1", "لياسة", "10", "م2"],
            &["", "", "ملاحظة"],
            &["", "", "مقطوعية"],
            &["", "", "الإجمالي"],
        ]);
        assert_eq!(lines(&import(&sheet, "x").unwrap()), ["item 1-1 لياسة [م2]"]);
        // The quantity's and the price's shorter headings, a heading in
        // two languages, and headings on two rows with the quantity's on
        // either.
        let sheet =
            table(&[&["البند", "وصف البند", "كمية", "وحدة", "سعر"], &["1-1", "تجهيز الموقع", "مقطوعية", "", "#500"]]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(lines(&list), ["item 1-1 تجهيز الموقع [مقطوعية]"]);
        assert!(matches!(list.rows[0], BillRow::Item { price: Some(500.0), .. }));
        let sheet = table(&[&["البند", "وصف البند", "Qty / الكمية", "الوحدة"], &["1-1", "تجهيز الموقع", "مقطوعية"]]);
        assert_eq!(lines(&import(&sheet, "x").unwrap()), ["item 1-1 تجهيز الموقع [مقطوعية]"]);
        for (upper, lower) in [("الكمية", ""), ("", "الكمية")] {
            let sheet = table(&[
                &["البند", "وصف البند", upper, "", "السعر"],
                &["", "", lower, "الوحدة"],
                &["1-1", "تجهيز الموقع", "مقطوعية"],
            ]);
            assert_eq!(lines(&import(&sheet, "x").unwrap()), ["item 1-1 تجهيز الموقع [مقطوعية]"], "{upper}{lower}");
        }
        // The unit's column first: the word is in it already. And a
        // quantity's column apart from the unit's is not read for one.
        let sheet = table(&[
            &["البند", "وصف البند", "الكمية", "السعر", "الوحدة"],
            &["11-1", "تجهيز الموقع", "", "", "مقطوعية"],
            &["11-2", "نظافة الموقع", "مقطوعية"],
        ]);
        assert_eq!(
            lines(&import(&sheet, "x").unwrap()),
            ["item 11-1 تجهيز الموقع [مقطوعية]", "heading 11-2 نظافة الموقع"]
        );
        // A total's label merged from the unit's column on is a total,
        // numbered or not. Beside a description it is the item's unit, as
        // typed.
        let sheet = table(&[
            &["م", "البيان", "الوحدة", "الكمية", "السعر", "الإجمالي"],
            &["1", "بلاط", "م2", "10"],
            &["1", "", "الإجمالي", "", "", "#100"],
            &["2", "تنظيف الموقع", "إجمالي", "1", "#500"],
            &["", "", "الإجمالي", "", "", "#600"],
            &["", "", "ضريبة القيمة المضافة 15%"],
            &["", "المقاول", "المالك"],
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(lines(&list), ["item 1 بلاط [م2]", "item 2 تنظيف الموقع [إجمالي]"]);
        assert_eq!(list.issues, [ListIssue::UnknownUnit { unit: "إجمالي".into(), rows: vec![4] }]);
        // Each spelling the app doesn't know has its own notice.
        let sheet = table(&[
            &["البند", "وصف البند", "الوحدة"],
            &["1", "مغسلة", "طقم"],
            &["2", "لوحة توزيع", "لوحة"],
            &["3", "مرحاض", "طقم"],
        ]);
        assert_eq!(
            import(&sheet, "x").unwrap().issues,
            [
                ListIssue::UnknownUnit { unit: "طقم".into(), rows: vec![2, 4] },
                ListIssue::UnknownUnit { unit: "لوحة".into(), rows: vec![3] },
            ]
        );
    }

    #[test]
    fn rows_merged_from_a_serial_column_keep_their_words() {
        // The merged rows' words are in the table's first cell, the
        // serial's; and the last total's label is beside its amount.
        let sheet = table(&[
            &["", "خارج الجدول"],
            &["", "م", "رقم البند", "وصف البند", "الوحدة", "الكمية", "السعر", "الإجمالي"],
            &["", "1- أعمال اللياسة"],
            &["", "1", "1-1", "لياسة داخلية", "م2"],
            &["", "2", "1-2", "لياسة خارجية", "م2"],
            &["", "إجمالي أعمال اللياسة"],
            &["", "2- أعمال الأرضيات"],
            &["", "3", "2-1", "بلاط", "م2"],
            // Words outside the table are none of its rows.
            &["ملاحظة جانبية"],
            &["", "", "", "", "", "", "الإجمالي العام", "500"],
            &["", "ملاحظات:"],
            &["", "", "1", "الأسعار لا تشمل ضريبة القيمة المضافة"],
            &["", "", "", "المهندس المشرف"],
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(
            lines(&list),
            [
                "section 1 أعمال اللياسة",
                "item 1-1 لياسة داخلية [م2]",
                "item 1-2 لياسة خارجية [م2]",
                "section 2 أعمال الأرضيات",
                "item 2-1 بلاط [م2]",
            ]
        );
        assert_eq!(list.issues, []);
        // A serial alone in its row, with nothing beside it, is no row.
        let sheet = table(&[&["م", "رقم البند", "وصف البند", "الوحدة"], &["1", "1-1", "لياسة", "م2"], &["2"], &["3"]]);
        assert_eq!(lines(&import(&sheet, "x").unwrap()), ["item 1-1 لياسة [م2]"]);
    }

    #[test]
    fn the_list_ends_at_its_last_item_or_the_last_row_numbered_under_it() {
        let top = ["البند", "وصف البند", "الكمية", "الوحدة", "السعر", "إجمالي"];
        // Each section has its total, and the last section's rows have no
        // unit.
        let sheet = table(&[
            &top,
            &["1", "أعمال اللياسة"],
            &["1-1", "لياسة داخلية", "10", "م2"],
            &["", "إجمالي أعمال اللياسة"],
            &["11", "أعمال عامة"],
            &["11-1", "تجهيز الموقع"],
            &["11-2", "نظافة الموقع"],
            &["", "إجمالي الأعمال العامة"],
            &["", "الإجمالي"],
            // Under the last total: a summary, a signature with words
            // under the unit's heading, and its date.
            &["", "ملخص الأعمال"],
            &["1", "أعمال اللياسة"],
            &["11", "أعمال عامة"],
            &["", "المقاول", "", "المهندس المشرف"],
            &["1447/06/20", "م. المشرف"],
            &["1447/06/21", "المقاول"],
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(
            lines(&list),
            [
                "section 1 أعمال اللياسة",
                "item 1-1 لياسة داخلية [م2]",
                "section 11 أعمال عامة",
                "heading 11-1 تجهيز الموقع",
                "heading 11-2 نظافة الموقع",
            ]
        );
        assert_eq!(list.issues, [ListIssue::HeadingsWithoutItems { numbers: vec!["11-1".into(), "11-2".into()] }]);

        // A last row left out says so when its number carries the list's
        // on; a summary's, a note's and a date's don't.
        let sheet = table(&[
            &top,
            &["4", "أعمال الأرضيات"],
            &["4-1", "بلاط", "10", "م2"],
            &["", "الإجمالي"],
            &["4", "أعمال الأرضيات"],
            &["2", "مدة صلاحية العرض 30 يوماً"],
            &["9- الأسعار لا تشمل ضريبة القيمة المضافة"],
            &["1447/06/20", "م. المشرف"],
            &["11", "تجهيز الموقع"],
            &["12", "نظافة الموقع"],
            &["12", "نظافة الموقع"],
            &["13"],
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(lines(&list), ["section 4 أعمال الأرضيات", "item 4-1 بلاط [م2]"]);
        assert_eq!(list.issues, [ListIssue::LeftOutAfterTotal { row: 4, numbers: vec!["11".into(), "12".into()] }]);
        assert_eq!(
            list.issues[0].text(),
            "The list ends at the total in row 4. 11 and 12 come after it without a unit and were left out: if they are items, type their units in the office's file and import again."
        );
        assert_eq!(
            ListIssue::LeftOutAfterTotal { row: 4, numbers: vec!["11".into()] }.text(),
            "The list ends at the total in row 4. 11 comes after it without a unit and was left out: if it is an item, type its unit in the office's file and import again."
        );

        // A numbered item is one whatever its unit, past any total.
        let sheet = table(&[
            &top,
            &["1", "أعمال اللياسة"],
            &["1-1", "لياسة داخلية", "10", "م2"],
            &["", "إجمالي أعمال اللياسة"],
            &["2", "أسمنت", "10", "كيس"],
            &["", "الإجمالي"],
            &["", "المقاول", "", "المهندس المشرف"],
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(lines(&list)[2..], ["item 2 أسمنت [كيس]"]);
        assert_eq!(list.issues, [ListIssue::UnknownUnit { unit: "كيس".into(), rows: vec![5] }]);
        // And its number is one the rows after it may be numbered under,
        // where its section has no row.
        let sheet = table(&[
            &top,
            &["11-1", "تجهيز الموقع", "10", "م2"],
            &["", "إجمالي"],
            &["11-2", "نظافة الموقع"],
            &["", "الإجمالي"],
            &["11", "أعمال عامة"],
        ]);
        assert_eq!(lines(&import(&sheet, "x").unwrap()), ["item 11-1 تجهيز الموقع [م2]", "heading 11-2 نظافة الموقع"]);
        // Items without numbers are items by their units, past any total.
        let sheet = table(&[
            &["وصف البند", "الوحدة"],
            &["بلاط", "م2"],
            &["إجمالي الأرضيات"],
            &["دهان", "م2"],
            &["الإجمالي"],
            &["المقاول", "المهندس"],
        ]);
        assert_eq!(lines(&import(&sheet, "x").unwrap()), ["item  بلاط [م2]", "item  دهان [م2]"]);
        // And by their prices, in units the app doesn't know: a trade
        // typed after a subtotal is the list's. Words under the unit's
        // heading beside a signature have no price.
        let trades = |price: &'static str| {
            table(&[
                &["وصف البند", "الوحدة", "الكمية", "السعر"],
                &["بلاط", "م2", "#10", "#50"],
                &["إجمالي الأرضيات"],
                &["أعمال الكهرباء"],
                &["نقطة إنارة", "نقطة", "#10", price],
                &["لوحة توزيع", "لوحة", "#1", price],
                &["إجمالي أعمال الكهرباء"],
                &["الإجمالي"],
                &["المقاول", "المالك"],
            ])
        };
        let list = import(&trades("#40"), "x").unwrap();
        assert_eq!(
            lines(&list),
            ["item  بلاط [م2]", "clause أعمال الكهرباء", "item  نقطة إنارة [نقطة]", "item  لوحة توزيع [لوحة]"]
        );
        // Without prices they are left out, and named: a total comes
        // under them, as under no signature.
        for price in ["", "#0", "40"] {
            let list = import(&trades(price), "x").unwrap();
            assert_eq!(lines(&list), ["item  بلاط [م2]"], "{price:?}");
            assert_eq!(
                list.issues,
                [ListIssue::UnitRowsLeftOut { row: 3, rows: vec![5, 6] }, ListIssue::ItemWithoutNumber { row: 2 }]
            );
        }
        assert_eq!(
            ListIssue::UnitRowsLeftOut { row: 3, rows: vec![5, 6] }.text(),
            "The list ends at the total in row 3. 2 rows after it (rows 5 to 6) have a unit, but no price and no number the app reads, and were left out: if they are items, number them like 4-1 in the office's file and import again."
        );
        assert_eq!(
            ListIssue::UnitRowsLeftOut { row: 3, rows: vec![5] }.text(),
            "The list ends at the total in row 3. Row 5 comes after it with a unit, but no price and no number the app reads, and was left out: if it is an item, number it like 4-1 in the office's file and import again."
        );
        // They are what to put right, not the numbers left out with them;
        // and a row of a unit alone is not named.
        let sheet = table(&[
            &top,
            &["1", "أعمال اللياسة"],
            &["1-1", "لياسة داخلية", "10", "م2"],
            &["", "إجمالي أعمال اللياسة"],
            &["2", "أعمال الكهرباء"],
            &["", "نقطة إنارة", "10", "نقطة"],
            &["", "", "", "نقطة"],
            &["", "إجمالي أعمال الكهرباء"],
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(list.issues, [ListIssue::UnitRowsLeftOut { row: 4, rows: vec![6] }]);
    }

    #[test]
    fn a_numbered_row_merged_across_the_table_is_a_section_or_a_note() {
        let sheet = table(&[
            &["البند", "وصف البند", "الكمية", "الوحدة"],
            // Notes before the first section.
            &["1- تشمل الأسعار التوريد والتركيب"],
            &["2- الكميات تقديرية"],
            &["1- أعمال اللياسة"],
            &["1-1", "لياسة داخلية", "10", "م2"],
            // A section, its notes, then its items: the notes' numbers are
            // the sections' above, and its own.
            &["4- أعمال الأرضيات"],
            &["ملاحظات:"],
            &["1- السعر يشمل المونة والترويب"],
            &["3- المقاسات حسب المخططات"],
            &["4- السعر يشمل الوزرات"],
            &["4-1", "بلاط تيرازو", "10", "م2"],
            // A last section with nothing numbered under it reads as typed.
            &["9- أعمال أخرى"],
            &["", "حسب الاتفاق"],
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(
            lines(&list),
            [
                "clause 1- تشمل الأسعار التوريد والتركيب",
                "clause 2- الكميات تقديرية",
                "section 1 أعمال اللياسة",
                "item 1-1 لياسة داخلية [م2]",
                "section 4 أعمال الأرضيات",
                "clause ملاحظات:",
                "clause 1- السعر يشمل المونة والترويب",
                "clause 3- المقاسات حسب المخططات",
                "clause 4- السعر يشمل الوزرات",
                "item 4-1 بلاط تيرازو [م2]",
                "clause 9- أعمال أخرى",
                "clause حسب الاتفاق",
            ]
        );
        assert_eq!(list.issues, [], "no section is read twice");
        // A section's first note has the section's own number, before it
        // and after it.
        let sheet = table(&[
            &["البند", "وصف البند", "الكمية", "الوحدة"],
            &["1- الأسعار تشمل التوريد"],
            &["2- الكميات تقديرية"],
            &["1- أعمال اللياسة"],
            &["1- السعر يشمل الزوايا"],
            &["2- السعر يشمل السقالات"],
            &["1-1", "لياسة داخلية", "10", "م2"],
            &["2- أعمال الدهانات"],
            &["2- السعر يشمل المعجون"],
            &["2-1", "دهان بلاستيك", "10", "م2"],
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(
            lines(&list),
            [
                "clause 1- الأسعار تشمل التوريد",
                "clause 2- الكميات تقديرية",
                "section 1 أعمال اللياسة",
                "clause 1- السعر يشمل الزوايا",
                "clause 2- السعر يشمل السقالات",
                "item 1-1 لياسة داخلية [م2]",
                "section 2 أعمال الدهانات",
                "clause 2- السعر يشمل المعجون",
                "item 2-1 دهان بلاستيك [م2]",
            ]
        );
        assert_eq!(list.issues, []);
        // A section typed in its cells, and a note with its number merged
        // under it.
        let sheet = table(&[
            &["البند", "وصف البند", "الكمية", "الوحدة"],
            &["4", "أعمال الأرضيات"],
            &["4- السعر يشمل الوزرات"],
            &["4-1", "بلاط", "10", "م2"],
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(lines(&list), ["section 4 أعمال الأرضيات", "clause 4- السعر يشمل الوزرات", "item 4-1 بلاط [م2]"]);
        assert_eq!(list.issues, []);
        // Typed in its own cell, a whole number is a section as before.
        let sheet = table(&[
            &["البند", "وصف البند", "الكمية", "الوحدة"],
            &["4", "أعمال الأرضيات"],
            &["1", "السعر يشمل المونة"],
            &["4-1", "بلاط", "10", "م2"],
        ]);
        assert_eq!(lines(&import(&sheet, "x").unwrap())[1], "section 1 السعر يشمل المونة");
        // Notes that count up to the next section's number, then its row.
        let sheet = table(&[
            &["البند", "وصف البند", "الكمية", "الوحدة"],
            &["1- أعمال اللياسة"],
            &["1-1", "لياسة داخلية", "10", "م2"],
            &["ملاحظات:"],
            &["1- السعر يشمل الزوايا"],
            &["2- السعر يشمل السقالات"],
            &["2- أعمال الدهانات"],
            &["2-1", "دهان بلاستيك", "10", "م2"],
            // Not counting on by one, the upper row is the section.
            &["3- أعمال الأرضيات"],
            &["3-1", "بلاط", "10", "م2"],
            &["1- السعر يشمل المونة"],
            &["5- أعمال الأبواب"],
            &["5- السعر يشمل الحلوق"],
            &["5-1", "باب خشب", "1", "عدد"],
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(
            lines(&list),
            [
                "section 1 أعمال اللياسة",
                "item 1-1 لياسة داخلية [م2]",
                "clause ملاحظات:",
                "clause 1- السعر يشمل الزوايا",
                "clause 2- السعر يشمل السقالات",
                "section 2 أعمال الدهانات",
                "item 2-1 دهان بلاستيك [م2]",
                "section 3 أعمال الأرضيات",
                "item 3-1 بلاط [م2]",
                "clause 1- السعر يشمل المونة",
                "section 5 أعمال الأبواب",
                "clause 5- السعر يشمل الحلوق",
                "item 5-1 باب خشب [عدد]",
            ]
        );
        assert_eq!(list.issues, []);
        // A number that only begins as the items' do is a note's; and a
        // sub-heading merged across the table is one of its section's
        // own rows.
        let sheet = table(&[
            &["البند", "وصف البند", "الكمية", "الوحدة"],
            &["12", "أعمال الألمنيوم"],
            &["1- السعر يشمل الزجاج"],
            &["12-1", "شباك", "1", "عدد"],
            &["13- أعمال الأبواب"],
            &["13-1 الأبواب الخشبية"],
            &["14- أعمال الحديد"],
            &["14-1", "درابزين", "10", "م.ط"],
            // A section typed in its cells is the number below, whatever
            // is numbered under it.
            &["16- السعر يشمل الدهان"],
            &["15", "أعمال الدهانات"],
            &["", "دهان بلاستيك", "10", "م2"],
            &["16", "أعمال العزل"],
            &["16-1", "عزل مائي", "10", "م2"],
        ]);
        assert_eq!(
            lines(&import(&sheet, "x").unwrap()),
            [
                "section 12 أعمال الألمنيوم",
                "clause 1- السعر يشمل الزجاج",
                "item 12-1 شباك [عدد]",
                "section 13 أعمال الأبواب",
                "heading 13-1 الأبواب الخشبية",
                "section 14 أعمال الحديد",
                "item 14-1 درابزين [م.ط]",
                "clause 16- السعر يشمل الدهان",
                "section 15 أعمال الدهانات",
                "item  دهان بلاستيك [م2]",
                "section 16 أعمال العزل",
                "item 16-1 عزل مائي [م2]",
            ]
        );
    }

    #[test]
    fn a_sections_note_with_its_number_stays_a_note_after_another_section() {
        // "Right above" is the row before: the last section's row, some
        // items up, is not.
        let sheet = table(&[
            &["البند", "وصف البند", "الوحدة"],
            &["1- أعمال اللياسة"],
            &["1-1", "لياسة داخلية", "م2"],
            &["2- أعمال الدهانات"],
            &["2- السعر يشمل المعجون"],
            &["2-1", "دهان بلاستيك", "م2"],
        ]);
        assert_eq!(
            lines(&import(&sheet, "x").unwrap()),
            [
                "section 1 أعمال اللياسة",
                "item 1-1 لياسة داخلية [م2]",
                "section 2 أعمال الدهانات",
                "clause 2- السعر يشمل المعجون",
                "item 2-1 دهان بلاستيك [م2]",
            ]
        );
    }

    #[test]
    fn a_merged_numbered_row_over_items_not_numbered_under_it_is_their_section() {
        // Items numbered on through the list, again under each section,
        // with letters, or not at all.
        let sheet = table(&[
            &["م", "البيان", "الوحدة"],
            &["1- أعمال اللياسة"],
            &["1", "لياسة داخلية", "م2"],
            &["2", "لياسة خارجية", "م2"],
            &["2- أعمال الدهانات"],
            &["", "كافة الأعمال حسب المواصفات"],
            &["3", "دهان بلاستيك", "م2"],
            &["3- أعمال الأرضيات"],
            &["1", "بلاط", "م2"],
            &["4- أعمال الأبواب"],
            &["4-أ", "باب خشب", "عدد"],
            &["5- أعمال عامة"],
            &["", "تجهيز الموقع", "مقطوعية"],
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(
            lines(&list),
            [
                "section 1 أعمال اللياسة",
                "item 1 لياسة داخلية [م2]",
                "item 2 لياسة خارجية [م2]",
                "section 2 أعمال الدهانات",
                "clause كافة الأعمال حسب المواصفات",
                "item 3 دهان بلاستيك [م2]",
                "section 3 أعمال الأرضيات",
                "item 1 بلاط [م2]",
                "section 4 أعمال الأبواب",
                "item 4-أ باب خشب [عدد]",
                "section 5 أعمال عامة",
                "item  تجهيز الموقع [مقطوعية]",
            ]
        );
        // A section's notes under its row start again at 1, or have its
        // number; notes alone count on from 1, and stay notes.
        let sheet = table(&[
            &["م", "البيان", "الوحدة"],
            &["1- أعمال اللياسة"],
            &["1- السعر يشمل الزوايا"],
            &["2- السعر يشمل السقالات"],
            &["1", "لياسة داخلية", "م2"],
            &["3- أعمال الدهانات"],
            &["1- السعر يشمل المعجون"],
            &["2", "دهان بلاستيك", "م2"],
            &["أعمال الأرضيات"],
            &["1- السعر يشمل المونة"],
            &["2- المقاسات حسب المخططات"],
            &["3", "بلاط", "م2"],
        ]);
        assert_eq!(
            lines(&import(&sheet, "x").unwrap()),
            [
                "section 1 أعمال اللياسة",
                "clause 1- السعر يشمل الزوايا",
                "clause 2- السعر يشمل السقالات",
                "item 1 لياسة داخلية [م2]",
                "section 3 أعمال الدهانات",
                "clause 1- السعر يشمل المعجون",
                "item 2 دهان بلاستيك [م2]",
                "clause أعمال الأرضيات",
                "clause 1- السعر يشمل المونة",
                "clause 2- المقاسات حسب المخططات",
                "item 3 بلاط [م2]",
            ]
        );
        // A section's number is above the last section's: under section 4,
        // typed or merged, "1-" and "4-" are notes. So is a row too long
        // for a title, and one with no item under it.
        let long = format!("6- {}", "الأسعار تشمل التوريد والتركيب ".repeat(3));
        assert!(long.chars().count() > HEADING_CHARS + 3);
        let title = format!("7- {}", "ب".repeat(HEADING_CHARS));
        let sheet = table(&[
            &["البند", "وصف البند", "الوحدة"],
            &["4", "أعمال الأرضيات"],
            &["1- السعر يشمل المونة"],
            &["", "بلاط", "م2"],
            &["4- السعر يشمل الوزرات"],
            &["", "وزرة", "م.ط"],
            &["5- أعمال الدهانات"],
            &["", "دهان", "م2"],
            &[&long],
            &["", "معجون", "م2"],
            &[&format!("{title}\nكافة الأعمال حسب المواصفات")],
            &["", "ورق جدران", "م2"],
            &["8- أعمال أخرى"],
            &["8", "أعمال أخرى"],
            &["9- أعمال الأبواب"],
            &["12-1", "الأبواب الخشبية"],
            &["", "باب خشب", "عدد"],
            &["10- أعمال الألمنيوم"],
            &["", "إجمالي أعمال الألمنيوم"],
            &["", "شباك", "عدد"],
        ]);
        let list = import(&sheet, "x").unwrap();
        let rows = lines(&list);
        assert_eq!(
            [&rows[..2], &rows[3..4], &rows[5..6], &rows[7..8]].concat(),
            [
                "section 4 أعمال الأرضيات",
                "clause 1- السعر يشمل المونة",
                "clause 4- السعر يشمل الوزرات",
                "section 5 أعمال الدهانات",
                format!("clause {long}").trim_end(),
            ]
        );
        assert_eq!(rows[9], format!("section 7 {}", "ب".repeat(HEADING_CHARS)), "a title as long as a heading may be");
        // Notes alone at the top count on, and stay notes; so does one
        // over an item numbered under another section.
        let sheet = table(&[
            &["م", "البيان", "الوحدة"],
            &["1- الأسعار تشمل التوريد والتركيب"],
            &["2- المقاسات حسب المخططات"],
            &["1", "لياسة داخلية", "م2"],
        ]);
        assert_eq!(
            lines(&import(&sheet, "x").unwrap()),
            ["clause 1- الأسعار تشمل التوريد والتركيب", "clause 2- المقاسات حسب المخططات", "item 1 لياسة داخلية [م2]"]
        );
        let sheet = table(&[&["البند", "وصف البند", "الوحدة"], &["2- الأسعار تشمل التوريد"], &["1-1", "لياسة", "م2"]]);
        assert_eq!(lines(&import(&sheet, "x").unwrap()), ["clause 2- الأسعار تشمل التوريد", "item 1-1 لياسة [م2]"]);
        // A number below the last section's is a note's, whether that
        // section was told by its own numbers or by standing over items.
        let sheet = table(&[
            &["البند", "وصف البند", "الوحدة"],
            &["3- أعمال الدهانات"],
            &["3-1", "دهان بلاستيك", "م2"],
            &["1- السعر يشمل المعجون"],
            &["", "دهان زيتي", "م2"],
        ]);
        assert_eq!(lines(&import(&sheet, "x").unwrap())[2], "clause 1- السعر يشمل المعجون");
        let sheet = table(&[
            &["م", "البيان", "الوحدة"],
            &["2- أعمال الدهانات"],
            &["1", "دهان بلاستيك", "م2"],
            &["1- السعر يشمل المعجون"],
            &["2", "دهان زيتي", "م2"],
        ]);
        assert_eq!(
            lines(&import(&sheet, "x").unwrap()),
            [
                "section 2 أعمال الدهانات",
                "item 1 دهان بلاستيك [م2]",
                "clause 1- السعر يشمل المعجون",
                "item 2 دهان زيتي [م2]"
            ]
        );
        // A total is no note, numbered or not: the section under it is
        // the first of its run.
        let sheet = table(&[
            &["م", "البيان", "الوحدة"],
            &["1- أعمال اللياسة"],
            &["1", "لياسة داخلية", "م2"],
            &["1- إجمالي أعمال اللياسة"],
            &["2- أعمال الدهانات"],
            &["2", "دهان بلاستيك", "م2"],
        ]);
        assert_eq!(
            lines(&import(&sheet, "x").unwrap()),
            [
                "section 1 أعمال اللياسة",
                "item 1 لياسة داخلية [م2]",
                "section 2 أعمال الدهانات",
                "item 2 دهان بلاستيك [م2]"
            ]
        );
        assert_eq!(rows[10], "clause كافة الأعمال حسب المواصفات");
        assert_eq!(
            rows[12..],
            [
                "clause 8- أعمال أخرى",
                "section 8 أعمال أخرى",
                "clause 9- أعمال الأبواب",
                "heading 12-1 الأبواب الخشبية",
                "item  باب خشب [عدد]",
                "clause 10- أعمال الألمنيوم",
                "item  شباك [عدد]",
            ]
        );
    }

    #[test]
    fn a_unit_has_a_letter() {
        // Amounts or a formula's zero under the unit's heading are no
        // units, and neither is a tatweel typed for a dash.
        let sheet = table(&[
            &["البند", "وصف البند", "الكمية", "الوحدة"],
            &["1", "أعمال اللياسة", "", "0"],
            &["1-1", "لياسة داخلية", "10", "م2"],
            &["1-2", "لياسة خارجية", "", "ـ"],
            &["1-3", "لياسة أسقف", "10", "M2"],
            &["", "الإجمالي"],
            &["", "ملخص الأعمال"],
            &["1", "أعمال اللياسة", "", "50"],
            &["", "الإجمالي", "", "50"],
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(
            lines(&list),
            [
                "section 1 أعمال اللياسة",
                "item 1-1 لياسة داخلية [م2]",
                "heading 1-2 لياسة خارجية",
                "item 1-3 لياسة أسقف [M2]"
            ]
        );
        assert_eq!(list.issues, [ListIssue::HeadingsWithoutItems { numbers: vec!["1-2".into()] }]);
    }

    #[test]
    fn headings_on_two_rows_are_passed_over_again_down_the_sheet() {
        let sheet = table(&[
            &["م", "البيان", "الكميات", "", "الفئة"],
            &["", "", "الوحدة", "الكمية"],
            &["1", "أعمال اللياسة"],
            &["1-1", "لياسة داخلية", "م2", "10"],
            // The next printed page.
            &["م", "البيان", "الكميات", "", "الفئة"],
            &["", "", "الوحدة", "الكمية"],
            &["1-2", "لياسة خارجية", "م2", "10"],
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(
            lines(&list),
            ["section 1 أعمال اللياسة", "item 1-1 لياسة داخلية [م2]", "item 1-2 لياسة خارجية [م2]"]
        );
        assert_eq!(list.issues, []);
        // The serial's heading only on the upper row: a row merged across
        // the table has its words under it.
        let sheet = table(&[
            &["م", "البند", "وصف البند", "الكمية", ""],
            &["", "", "", "العدد", "الوحدة"],
            &["أعمال اللياسة"],
            &["1", "1-1", "لياسة داخلية", "10", "م2"],
        ]);
        assert_eq!(lines(&import(&sheet, "x").unwrap()), ["clause أعمال اللياسة", "item 1-1 لياسة داخلية [م2]"]);
    }

    #[test]
    fn headings_typed_again_are_passed_over_with_what_is_under_them() {
        // In other words than the first time; with a price's two headings
        // under them, and the columns' numbers.
        let sheet = table(&[
            &["البند", "وصف البند", "الوحدة", "الكمية", "السعر", ""],
            &["", "", "", "", "إفرادي", "إجمالي"],
            &["(1)", "(2)", "", "(4)", "(5)", "(6)"],
            &["1", "أعمال اللياسة"],
            &["1-1", "لياسة داخلية", "م2", "10"],
            &["", "", "", "", "ما بعده", "#500"],
            &["رقم البند", "البيان", "وحدة"],
            &["", "", "", "", "إفرادي", "إجمالي"],
            &["1", "2", "", "4", "5", "6"],
            &["", "", "", "", "ما قبله", "#500"],
            &["1-2", "لياسة خارجية", "م2", "10"],
            &["البند", "وصف البند", "الوحدة", "الكمية", "السعر", ""],
            &["", "", "", "", "إفرادي", "إجمالي"],
            &["", "الأسعار تشمل التوريد والتركيب"],
            // Further down a total beside its amount is a total: the list
            // ends at it.
            &["", "", "", "", "إجمالي", "#900"],
            &["", "المقاول"],
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(
            lines(&list),
            [
                "section 1 أعمال اللياسة",
                "item 1-1 لياسة داخلية [م2]",
                "item 1-2 لياسة خارجية [م2]",
                "clause الأسعار تشمل التوريد والتركيب"
            ]
        );
        assert_eq!(list.issues, []);
        // A unit named like its heading is a unit when the row's other
        // cells aren't headings.
        let sheet =
            table(&[&["البند", "وصف البند", "الوحدة"], &["1-1", "وحدة تكييف", "وحدة"], &["1-2", "رقم", "وحدة"]]);
        assert_eq!(lines(&import(&sheet, "x").unwrap()), ["item 1-1 وحدة تكييف [وحدة]"]);
    }

    #[test]
    fn the_columns_numbers_under_the_headings_are_no_row() {
        for numbers in [["(1)", "(2)", "(3)", "(4)"], ["1", "2", "3", "4"]] {
            let sheet = table(&[
                &["البند", "وصف البند", "الكمية", "الوحدة"],
                &numbers,
                &["1", "أعمال اللياسة"],
                &["1-1", "لياسة داخلية", "10", "م2"],
                // Further down, a row of numbers is the list's.
                &["2", "2026"],
                &["2-1", "لياسة خارجية", "10", "م2"],
            ]);
            let list = import(&sheet, "x").unwrap();
            assert_eq!(
                lines(&list),
                [
                    "section 1 أعمال اللياسة",
                    "item 1-1 لياسة داخلية [م2]",
                    "section 2 2026",
                    "item 2-1 لياسة خارجية [م2]"
                ]
            );
            assert_eq!(list.issues, []);
        }
        // With an empty row between them and the headings.
        let sheet = table(&[
            &["البند", "وصف البند", "الكمية", "الوحدة"],
            &[],
            &["(1)", "(2)", "(3)", "(4)"],
            &["1-1", "لياسة داخلية", "10", "م2"],
        ]);
        assert_eq!(lines(&import(&sheet, "x").unwrap()), ["item 1-1 لياسة داخلية [م2]"]);
        // A first item whose description is a size is an item.
        let sheet = table(&[&["البند", "وصف البند", "الوحدة"], &["1", "30×30", "عدد"], &["2", "بلاط", "م2"]]);
        assert_eq!(lines(&import(&sheet, "x").unwrap()), ["item 1 30×30 [عدد]", "item 2 بلاط [م2]"]);
    }

    #[test]
    fn the_projects_lines_are_read_where_they_are_typed() {
        let header = |rows: &[&[&str]]| {
            let mut sheet = rows.to_vec();
            sheet.extend([&["البند", "وصف البند", "الوحدة"][..], &["1-1", "لياسة", "م2"][..]]);
            let list = import(&table(&sheet), "x").unwrap();
            let lines: Vec<String> = list.header.iter().map(|(label, value)| format!("{label} {value}")).collect();
            (lines, list.total_label, list.band)
        };
        let lines = |lines: &[&str]| lines.iter().map(|line| line.to_string()).collect::<Vec<_>>();
        // As the office types them: the label in the number's column.
        // Words of a total in a line's value are the line's.
        assert_eq!(
            header(&[
                &["المشروع /", "فيلا سكنية"],
                &["المساحة /", "المساحة الإجمالية 500 م2"],
                &["", "إجمالي تكلفة الأعمال:"],
                &["", "الأعمال المعمارية"],
            ]),
            (
                lines(&["المشروع / فيلا سكنية", "المساحة / المساحة الإجمالية 500 م2"]),
                "إجمالي تكلفة الأعمال:".to_string(),
                "الأعمال المعمارية".to_string()
            )
        );
        // The labels in the description's column, the values beside them;
        // a label without its value is no title.
        assert_eq!(
            header(&[
                &["", "الأعمال المعمارية"],
                &["", "المشروع:", "فيلا سكنية"],
                &["", "الموقع:", "حي النخيل"],
                &["", "التاريخ:"],
            ]),
            (lines(&["المشروع: فيلا سكنية", "الموقع: حي النخيل"]), String::new(), "الأعمال المعمارية".to_string())
        );
        // A label and its value in one cell, in either column.
        assert_eq!(
            header(&[&["المشروع: فيلا سكنية"], &["", "المالك : شركة البناء"], &["", "نوع الأعمال / المعمارية"]]),
            (
                lines(&["المشروع: فيلا سكنية", "المالك: شركة البناء"]),
                String::new(),
                "نوع الأعمال / المعمارية".to_string()
            )
        );
        // Where a line is typed as the office types them, those are the
        // lines: a letterhead with a colon, a title with its translation
        // beside it and a band with a colon are none.
        assert_eq!(
            header(&[
                &["", "مكتب تجريبي للاستشارات الهندسية", "Engineering Consultants"],
                &["", "هاتف: 0110000000"],
                &["المشروع /", "فيلا سكنية"],
                &["س.ت: 1010000000"],
                &["", "أولاً: الأعمال المعمارية"],
            ]),
            (lines(&["المشروع / فيلا سكنية"]), String::new(), "أولاً: الأعمال المعمارية".to_string())
        );
    }

    #[test]
    fn rows_that_are_not_the_lists_own_are_passed_over() {
        let sheet = sheet_of(&[
            (0, 0, Text("الرقم")),
            (0, 1, Text("البيان")),
            (0, 3, Text("الوحدة")),
            // A dash where a section has no unit.
            (1, 0, Text("4")),
            (1, 1, Text("أعمال الأرضيات")),
            (1, 3, Text("-")),
            (2, 0, Text("4-1")),
            (2, 1, Text("بلاط بورسلان")),
            // Lettered items: the letter isn't read, and the issue says so.
            (3, 0, Text("4-1-أ")),
            (3, 1, Text("مقاس 60×60")),
            (3, 3, Text("م2")),
            (4, 0, Text("4-1-ب")),
            (4, 1, Text("مقاس 30×30")),
            (4, 3, Text("م2")),
            // The headings again on the next printed page.
            (5, 0, Text("الرقم")),
            (5, 1, Text("البيان")),
            (5, 3, Text("الوحدة")),
            (6, 0, Text("4-2")),
            (6, 1, Text("وحدة تكييف")),
            (6, 3, Text("وحدة")),
            // A letter typed after a space stays as typed.
            (7, 0, Text("4-3 أ")),
            (7, 1, Text("رخام")),
            (7, 3, Text("م2")),
            // A unit makes an item, whatever its words.
            (8, 0, Text("4-4")),
            (8, 1, Text("إجمالي المساحة المبلطة")),
            (8, 3, Text("م2")),
            // Numbers Excel stores: an item's own up to 9999, a date's from
            // 10000. And the unit a second item has is named once.
            (9, 0, Number(9999.0)),
            (9, 1, Text("بند")),
            (9, 3, Text("م2")),
            (10, 0, Number(10000.0)),
            (10, 1, Text("بند آخر")),
            (10, 3, Text("وحدة")),
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(
            list.rows,
            [
                section("4", "أعمال الأرضيات"),
                BillRow::Heading { number: "4-1".into(), title: "بلاط بورسلان".into() },
                item("4-1-أ", "مقاس 60×60", "م2"),
                item("4-1-ب", "مقاس 30×30", "م2"),
                // "وحدة" is a unit too: a row is the headings only when
                // its other cells are.
                item("4-2", "وحدة تكييف", "وحدة"),
                item("4-3 أ", "رخام", "م2"),
                item("4-4", "إجمالي المساحة المبلطة", "م2"),
                item("9999", "بند", "م2"),
                item("10000", "بند آخر", "وحدة"),
            ]
        );
        let alike = ListIssue::ItemsReadAlike { numbers: ["4-1-أ".into(), "4-1-ب".into()], rows: [4, 5] };
        let date = ListIssue::NumberReadAsDate { row: 11, value: "10000".into() };
        let unit = ListIssue::UnknownUnit { unit: "وحدة".into(), rows: vec![7, 11] };
        assert_eq!(list.issues, [alike.clone(), date, unit.clone()]);
        assert_eq!(
            unit.text(),
            "Rows 7 and 11: unit «وحدة» isn't one the app knows; the items keep it as written. If it is an area or a length, type م2 or م.ط in the office's file and import again."
        );
        let unit = |rows: &[u32]| ListIssue::UnknownUnit { unit: "طقم".into(), rows: rows.to_vec() }.text();
        assert!(unit(&[7]).starts_with("Row 7: unit «طقم» isn't one the app knows; the item keeps it as written. If"));
        assert!(unit(&[7, 9, 11, 12]).starts_with("Rows 7, 9, 11 and 12: unit"), "{}", unit(&[7, 9, 11, 12]));
        assert!(unit(&[7, 9, 11, 12, 15, 16]).starts_with("Rows 7, 9, 11, 12 and 2 more: unit"));
        assert_eq!(
            alike.text(),
            "Items 4-1-أ and 4-1-ب (rows 4 and 5) read as one number: a letter in a number isn't read. Finishes use the first."
        );
    }

    #[test]
    fn totals_are_told_by_their_words_however_typed() {
        for total in [
            "إجمالي",
            "الإجمالي:",
            "اجمالي القسم",
            "الاجمالي",
            "الإجمالى",
            "الأجمالي",
            "الإجمـــالي شامل الضريبة",
            "المجموع",
            "مجموع الأعمال",
            "المجموع:",
            "ضريبة القيمة المضافة",
            "ضريبة القيمة المضافة 15%",
            "ضريبة القيمة المضافة (15 %)",
            "المبلغ الإجمالي",
            "القيمة الإجمالية للعرض:",
            "السعر الإجمالي شامل ضريبة القيمة المضافة",
            "التكلفة الإجمالية بعد الخصم",
            "المبلغ الإجمالي غير شامل الضريبة",
            "القيمة الإجمالية قبل الخصم",
            "Total",
            "TOTAL (SAR)",
            "Sub-Total",
            "Subtotal",
            "Grand Total",
            // A page's sum, carried.
            "ما قبله",
            "ما بعده:",
            "منقول",
            "المنقول من الصفحة السابقة",
            "يرحل",
            "المرحل",
            "مرحل إلى الصفحة التالية",
        ] {
            assert!(total_words(total), "{total}");
        }
        for words in [
            "مجموعة أبواب",
            "المجموعة الأولى",
            "ضريبة القيمة المضافة غير مشمولة",
            "أعمال الإجمالي",
            "بلاط",
            "السعر الإجمالي يشمل التوريد والتركيب",
            "المبلغ المدفوع",
            "السعر",
            "ما يلزم",
            "Totally",
            "Grand",
            "Sub floor",
        ] {
            assert!(!total_words(words), "{words}");
        }
        // The total's label above the headings, typed without its hamza,
        // and a date and a number there.
        let above = sheet_of(&[
            (0, 0, Text("المشروع /")),
            (0, 1, Text("مبنى تجريبي")),
            (1, 0, Text("التاريخ /")),
            (1, 1, Number(46365.0)),
            (2, 0, Text("رقم القطعة /")),
            (2, 1, Number(1234.0)),
            (3, 1, Text("اجمالى تكلفة الاعمال :")),
            (4, 1, Text("الأعمال المعمارية")),
            (5, 1, Number(46365.0)),
            (6, 0, Text("البند")),
            (6, 1, Text("وصف البند")),
            (6, 3, Text("الوحدة")),
            (7, 0, Text("1-1")),
            (7, 1, Text("بند")),
            (7, 3, Text("م2")),
        ]);
        let list = import(&above, "x").unwrap();
        assert_eq!(list.total_label, "اجمالى تكلفة الاعمال :");
        assert_eq!(list.band, "الأعمال المعمارية", "a number alone is no title");
        let pair = |label: &str, value: &str| (label.to_string(), value.to_string());
        assert_eq!(
            list.header,
            [pair("المشروع /", "مبنى تجريبي"), pair("التاريخ /", ""), pair("رقم القطعة /", "1234")]
        );
        assert_eq!(list.issues, [ListIssue::HeaderDate { row: 2, value: "46365".into() }]);
        assert_eq!(
            list.issues[0].text(),
            "Row 2: the value beside the label reads 46365, which is how Excel stores a date, so it was left empty. Type it in the bill's header."
        );
    }

    #[test]
    fn our_own_bill_is_refused() {
        use crate::bill::{GeneralBlock, Options, Previous};
        use crate::boq::{Finish, Measure, RoomType, Setup};
        // A bill written from the tidy list, for one tiled room.
        let list = import(&tidy(), "list.xlsx").unwrap();
        let room =
            crate::Room { number: "G-1".into(), area_m2: 20.0, perimeter_m: 18.0, wall_m: 18.0, ..Default::default() };
        let found = crate::Found { rooms: vec![room], ..Default::default() };
        let mut setup = Setup { item_list: Some(std::sync::Arc::new(list.clone())), ..Setup::default() };
        let finishes = vec![Finish { item: "4-1 بلاط".into(), measure: Measure::Floor }];
        setup.types.push(RoomType { name: "غرفة".into(), finishes });
        setup.assign.insert("G-1".into(), "غرفة".into());
        let options =
            Options { source: "D01.dwg", floor: "الأرضي", general: GeneralBlock::None, ..Options::default() };
        let bill = crate::xlsx::bill_to_bytes(&found, &[], &setup, &Previous::default(), &options).unwrap();
        assert_eq!(import(&bill, "D01 quantities.xlsx"), Err(ImportError::OwnBill));

        // It is laid out as the office's is all the same: read as a list,
        // it is the list it was written from, and the floor it was for.
        let back = list_in(&mut xlsx_read::open(&bill).unwrap(), "list.xlsx").unwrap();
        assert_eq!(back.rows, list.rows);
        assert_eq!(back.header[..3], list.header[..]);
        assert_eq!(back.header[3].1, "الأرضي");
        assert_eq!((back.total_label, back.band), (list.total_label, list.band));
        assert_eq!(back.issues, []);
    }

    #[test]
    fn what_cannot_be_a_list_says_why() {
        // Our own bill.
        let mut book = Workbook::new();
        book.set_properties(&DocProperties::new().set_custom_property(OWN_BILL, "1"));
        let sheet = book.add_worksheet();
        headings(sheet, 9, ["البند", "وصف البند", "الكمية", "الوحدة", "سعر الوحدة", "الإجمالي"]);
        rows(sheet, 10, &[(Text("1-1"), "بند", "م2")]);
        let own = import(&book.save_to_buffer().unwrap(), "x").unwrap_err();
        assert_eq!(own, ImportError::OwnBill);
        assert_eq!(
            own.message("D01 bill.xlsx"),
            "Can't import D01 bill.xlsx: it is a bill this app exported. Import the office's workbook that the list came from."
        );
        // Headings and no row with a unit.
        let mut book = Workbook::new();
        let sheet = book.add_worksheet().set_name("البنود").unwrap();
        headings(sheet, 2, ["البند", "وصف البند", "الكمية", "الوحدة", "السعر", "إجمالي"]);
        rows(sheet, 3, &[(Text("1"), "أعمال اللياسة", ""), (Text("1-1"), "لياسة", "")]);
        let empty = import(&book.save_to_buffer().unwrap(), "x").unwrap_err();
        assert_eq!(empty, ImportError::NoItems { sheet: "البنود".into() });
        assert_eq!(empty.message("a.xlsx"), "Can't import a.xlsx: sheet البنود has no rows with a unit.");
        // Not a workbook at all, and the other ways a file can't be read.
        assert_eq!(import(b"plain text", "x"), Err(ImportError::Read(ReadError::NotAWorkbook)));
        let message = |e: ReadError| ImportError::Read(e).message("a.xls");
        assert_eq!(message(ReadError::NotAWorkbook), "Can't import a.xls: it isn't an Excel workbook (.xlsx).");
        assert_eq!(
            message(ReadError::OldXls),
            "Can't import a.xls: it is in the old Excel format (.xls). In Excel, save it as .xlsx and import that."
        );
        assert_eq!(
            message(ReadError::Password),
            "Can't import a.xls: it is protected with a password. In Excel, save a copy without the password and import that."
        );
        assert_eq!(message(ReadError::TooLarge), "Can't import a.xls: it is too large to be a bill.");
        assert_eq!(
            ImportError::NoHeadings.message("a.xlsx"),
            "Can't import a.xlsx: none of its sheets has the columns البند, وصف البند and الوحدة in one row."
        );
    }

    /// What a sheet of a hand-made workbook holds.
    #[derive(Clone, Copy, PartialEq)]
    enum Part {
        /// A one-item bill.
        Bill,
        /// The bill's headings and a section, with no item.
        Cover,
        /// Nothing: the workbook names a part it doesn't have.
        Missing,
    }
    use Part::{Bill, Cover, Missing};

    /// A workbook of the sheets `names`.
    fn sheets(names: &[(&str, Part)]) -> Vec<u8> {
        use std::io::Write;
        const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
        const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        let cell = |at: &str, text: &str| format!(r#"<c r="{at}" t="inlineStr"><is><t>{text}</t></is></c>"#);
        let bill = format!(
            r#"<worksheet xmlns="{MAIN}"><sheetData><row r="1">{}{}{}</row><row r="2">{}{}{}</row></sheetData></worksheet>"#,
            cell("A1", "البند"),
            cell("B1", "وصف البند"),
            cell("C1", "الوحدة"),
            cell("A2", "1-1"),
            cell("B2", "بند"),
            cell("C2", "م2"),
        );
        let cover = bill.replace(&cell("C2", "م2"), "");
        let listed: String = (1..=names.len())
            .map(|i| format!(r#"<sheet name="{}" sheetId="{i}" r:id="rId{i}"/>"#, names[i - 1].0))
            .collect();
        let rels: String = (1..=names.len())
            .map(|i| format!(r#"<Relationship Id="rId{i}" Type="{REL}/worksheet" Target="worksheets/sheet{i}.xml"/>"#))
            .collect();
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let mut part = |name: &str, text: &str| {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        };
        part(
            "xl/workbook.xml",
            &format!(r#"<workbook xmlns="{MAIN}" xmlns:r="{REL}"><sheets>{listed}</sheets></workbook>"#),
        );
        part(
            "xl/_rels/workbook.xml.rels",
            &format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}</Relationships>"#
            ),
        );
        for (i, (_, holds)) in names.iter().enumerate().filter(|(_, (_, holds))| *holds != Missing) {
            part(&format!("xl/worksheets/sheet{}.xml", i + 1), if *holds == Bill { &bill } else { &cover });
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn a_sheet_that_cannot_be_read_is_left_out_and_named() {
        let why = "it is damaged (xl/worksheets/sheet2.xml is missing)";
        let after = import(&sheets(&[("البنود", Bill), ("أخرى", Missing)]), "x").unwrap();
        assert_eq!((after.sheet.as_str(), after.rows.len()), ("البنود", 1));
        assert_eq!(after.issues, [ListIssue::SheetNotRead { name: "أخرى".into(), why: why.into() }]);
        assert_eq!(after.issues[0].text(), format!("Sheet أخرى couldn't be read ({why}) and was left out."));
        // Before the bill as well.
        let before = import(&sheets(&[("أخرى", Missing), ("البنود", Bill)]), "x").unwrap();
        assert_eq!(before.sheet, "البنود");
        assert_eq!(
            before.issues,
            [ListIssue::SheetNotRead {
                name: "أخرى".into(),
                why: "it is damaged (xl/worksheets/sheet1.xml is missing)".into()
            }]
        );
        // With no list anywhere, the sheet that couldn't be read is why.
        let none = import(&sheets(&[("أخرى", Missing)]), "x").unwrap_err();
        assert_eq!(
            none.message("a.xlsx"),
            "Can't import a.xlsx: sheet أخرى can't be read: it is damaged (xl/worksheets/sheet1.xml is missing)."
        );
        // A sheet with the bill's headings and no items is named before
        // one that couldn't be read: it is the one that looks like the bill.
        for names in [[("ملخص", Cover), ("أخرى", Missing)], [("أخرى", Missing), ("ملخص", Cover)]] {
            assert_eq!(import(&sheets(&names), "x"), Err(ImportError::NoItems { sheet: "ملخص".into() }));
        }
        // And a cover before the bill hides neither the bill nor the sheet
        // that couldn't be read.
        let all = import(&sheets(&[("ملخص", Cover), ("أخرى", Missing), ("البنود", Bill)]), "x").unwrap();
        assert_eq!((all.sheet.as_str(), all.issues.len()), ("البنود", 1));
    }

    #[test]
    fn a_numbered_row_without_a_unit_is_a_sub_heading_or_a_clause() {
        // A sub-heading is one line of at most 80 characters; anything
        // longer, or on two lines, is a clause of the specification.
        let leaked = |n: usize| -> &'static str { Box::leak("ب".repeat(n).into_boxed_str()) };
        let (short, long) = (leaked(80), leaked(81));
        let sheet = sheet_of(&[
            (0, 0, Text("البند")),
            (0, 1, Text("وصف البند")),
            (0, 3, Text("الوحدة")),
            (1, 0, Text("5")),
            (1, 1, Text("أعمال الدهانات")),
            (2, 0, Text("5-1")),
            (2, 1, Text(short)),
            (3, 0, Text("5-1-1")),
            (3, 1, Text("دهان")),
            (3, 3, Text("م2")),
            (4, 0, Text("5-2")),
            (4, 1, Text(long)),
            (5, 0, Text("5-3")),
            (5, 1, Text("يشمل السعر\nالمعجون والأساس")),
            (6, 0, Text("5-4")),
            (6, 1, Text("دهان خارجي")),
            (6, 3, Text("م2")),
        ]);
        let list = import(&sheet, "x").unwrap();
        assert_eq!(
            list.rows,
            [
                section("5", "أعمال الدهانات"),
                BillRow::Heading { number: "5-1".into(), title: short.into() },
                item("5-1-1", "دهان", "م2"),
                clause("5-2", long),
                clause("5-3", "يشمل السعر\nالمعجون والأساس"),
                item("5-4", "دهان خارجي", "م2"),
            ]
        );
        assert_eq!(list.issues, []);
    }

    #[test]
    fn a_sheet_with_headings_and_no_items_does_not_hide_the_bill() {
        let mut book = Workbook::new();
        let cover = book.add_worksheet().set_name("ملخص").unwrap();
        headings(cover, 1, ["البند", "وصف البند", "الكمية", "الوحدة", "السعر", "إجمالي"]);
        rows(cover, 2, &[(Text("1"), "أعمال اللياسة", "")]);
        let sheet = book.add_worksheet().set_name("البنود").unwrap();
        headings(sheet, 1, ["البند", "وصف البند", "الكمية", "الوحدة", "السعر", "إجمالي"]);
        rows(sheet, 2, &[(Text("1-1"), "لياسة", "م2")]);
        let list = import(&book.save_to_buffer().unwrap(), "x").unwrap();
        assert_eq!((list.sheet.as_str(), list.rows.len()), ("البنود", 1));
    }

    #[test]
    fn the_file_is_read_from_its_path() {
        let folder = std::env::temp_dir().join(format!("etk-import-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("قائمة البنود.xlsx");
        std::fs::write(&path, tidy()).unwrap();
        let list = import_file(&path).unwrap();
        assert_eq!((list.source.as_str(), list.rows.len()), ("قائمة البنود.xlsx", 13));
        std::fs::remove_dir_all(&folder).unwrap();
        let missing = import_file(&path).unwrap_err();
        assert_eq!(missing, ImportError::File("the file was not found".into()));
        assert_eq!(missing.message("a.xlsx"), "Can't import a.xlsx: the file was not found.");
    }

    #[test]
    fn another_sheet_with_bill_columns_is_named() {
        let mut book = Workbook::new();
        for name in ["الأول", "الثاني"] {
            let sheet = book.add_worksheet().set_name(name).unwrap();
            headings(sheet, 1, ["البند", "وصف البند", "الكمية", "الوحدة", "السعر", "إجمالي"]);
            rows(sheet, 2, &[(Text("1-1"), name, "م2")]);
        }
        let list = import(&book.save_to_buffer().unwrap(), "x").unwrap();
        assert_eq!((list.sheet.as_str(), &list.rows), ("الأول", &vec![item("1-1", "الأول", "م2")]));
        assert_eq!(list.issues, [ListIssue::OtherSheet { name: "الثاني".into() }]);
    }
}
