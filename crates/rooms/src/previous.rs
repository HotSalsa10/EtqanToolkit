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
            let measured = matches!(&c, Cell::Formula(formula, _) if formula.contains(TAKE_OFF_SHEET));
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

    #[test]
    fn areas_read_as_written() {
        assert_eq!(area_in("0,-5.5,1200.25,800"), Some([0.0, -5.5, 1200.25, 800.0]));
        assert_eq!(area_in("0,1,2"), None);
        assert_eq!(area_in("0,1,2,3,4"), None);
        assert_eq!(area_in("0,1,x,3"), None);
        assert!(!same_place([0.0, 0.0, 0.0, 10.0], [0.0, 0.0, 0.0, 10.0]), "no area, no place");
    }
}
