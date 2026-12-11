//! The done test for the priced bill (ADR-0007): the office's item list is
//! imported from its workbook, rooms are measured into it, prices are typed,
//! and the bill written to Excel adds up when it is read back.
//!
//! Everything is made here; no office file is needed.

use std::collections::HashMap;
use std::io::Read;
use std::sync::Arc;

use etk_rooms::bill::{Cell, Options, Previous, RowKey};
use etk_rooms::boq::{Finish, Measure, RoomType, Setup};
use etk_rooms::import::{ImportError, import};
use etk_rooms::previous::{Kept, OldBill};
use etk_rooms::xlsx::bill_to_bytes;
use etk_rooms::xlsx_read::{self, Value};
use etk_rooms::{Found, Room};
use rust_xlsxwriter::Workbook;

/// An item list laid out as the office's: the project's lines, the total's
/// label and the band above the headings; under them sections, a clause, a
/// sub-heading, items, an item stored as a number, and the list's own totals.
fn office_list() -> Vec<u8> {
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    let mut write = |row: u32, cells: [&str; 6]| {
        for (col, text) in cells.into_iter().enumerate().filter(|(_, text)| !text.is_empty()) {
            sheet.write_string(row, col as u16, text).unwrap();
        }
    };
    write(2, ["المشروع  /", "مبنى تجريبي", "", "", "", ""]);
    write(3, ["الموقع     /", "حي تجريبي", "", "", "", ""]);
    write(4, ["المرحلة   /", "الأعمال المعمارية", "", "", "", ""]);
    write(6, ["", "إجمالي تكلفة الاعمال المعمارية:", "", "", "", ""]);
    write(7, ["", "الأعمال المعمارية", "", "", "", ""]);
    write(8, ["البند", "وصف البند", "الكمية", "الوحدة", "السعر", "إجمالي"]);
    let rows = [
        ["1", "أعمال اللياسة", "", "", "", ""],
        ["-", "تشمل الأسعار المواد والعمالة", "", "", "", ""],
        ["1-1", "لياسة داخلية", "", "م2", "", ""],
        ["", "إجمالي أعمال اللياسة", "", "", "", ""],
        ["4", "أعمال الأرضيات", "", "", "", ""],
        ["4-1", "بلاط تيرازو", "", "م2", "", ""],
        ["4-2", "وزرة رخام", "", "م.ط", "", ""],
        ["", "إجمالي أعمال الأرضيات", "", "", "", ""],
        ["7", "أعمال الأبواب", "", "", "", ""],
        ["7-1", "الأبواب المعدنية :", "", "", "", ""],
        ["7-1-1", "باب معدني", "", "عدد", "", ""],
        // Item 11 is written below, as the number Excel makes of it.
        ["", "تنظيف الموقع", "", "مقطوعية", "", ""],
        ["", "الإجمالي", "", "", "", ""],
    ];
    for (i, cells) in rows.into_iter().enumerate() {
        write(9 + i as u32, cells);
    }
    sheet.write_number(20, 0, 11.0).unwrap();
    book.save_to_buffer().unwrap()
}

/// The bill sheet as it reads back: each cell's value and formula.
struct Sheet(HashMap<(u32, u16), xlsx_read::Cell>);

impl Sheet {
    /// The row (from 0) with `text` in A or B.
    fn row(&self, text: &str) -> u32 {
        let found = self.0.values().find(|c| c.col < 2 && c.value.text() == text);
        found.unwrap_or_else(|| panic!("no row reads {text}")).row
    }

    /// The number in column `col` (A is 0) of the row that reads `text`.
    fn number(&self, text: &str, col: u16) -> f64 {
        match self.0.get(&(self.row(text), col)).map(|c| &c.value) {
            Some(Value::Number(x)) => *x,
            other => panic!("{text}, column {col}: {other:?}"),
        }
    }

    fn formula(&self, text: &str, col: u16) -> &str {
        self.0[&(self.row(text), col)].formula.as_deref().unwrap_or_else(|| panic!("{text}, column {col}: no formula"))
    }
}

#[test]
fn a_priced_bill_adds_up() {
    // The office's list, imported.
    let list = import(&office_list(), "list.xlsx").unwrap();
    assert_eq!(list.counts(), [3, 1, 1, 5], "sections, sub-headings, clauses, items");
    assert_eq!(list.issues, []);

    // Two rooms tiled with item 4-1: 1,307.588 m² between them.
    let room = |number: &str, area_m2: f64| Room { number: number.into(), area_m2, ..Room::default() };
    let found = Found { rooms: vec![room("G-1", 1000.5), room("G-2", 307.088)], ..Found::default() };
    let mut setup = Setup { item_list: Some(Arc::new(list)), ..Setup::default() };
    let finishes = vec![Finish { item: "4-1 بلاط".into(), measure: Measure::Floor }];
    setup.types.push(RoomType { name: "غرفة".into(), finishes });
    for room in &found.rooms {
        setup.assign.insert(room.number.clone(), "غرفة".into());
    }

    // What the engineer types: a price on the measured item, a quantity and
    // a price on a counted one, and a general item of 1 × 50.
    let doors = RowKey::of("7-1-1", "", "عدد");
    let previous = Previous {
        prices: HashMap::from([
            (RowKey::of("4-1", "", "م2"), Cell::Number(10.0)),
            (doors.clone(), Cell::Number(100.0)),
        ]),
        quantities: HashMap::from([(doors, Cell::Number(2.0))]),
        general: vec![[
            Cell::Empty,
            Cell::text("تجهيز الموقع"),
            Cell::Number(1.0),
            Cell::text("مقطوعة"),
            Cell::Number(50.0),
        ]],
        ..Previous::default()
    };
    let options = Options { source: "D01.dwg", floor: "الأرضي", ..Options::default() };
    let bytes = bill_to_bytes(&found, &[], &setup, &previous, &options).unwrap();

    // Read back, with the results saved beside the formulas.
    let mut book = xlsx_read::open(&bytes).unwrap();
    let names: Vec<&str> = book.sheets().iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["جدول الكميات", "حصر الكميات", "الغرف"]);
    let bill = Sheet(book.cells(0).unwrap().into_iter().map(|c| ((c.row, c.col), c)).collect());
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;

    // The measured quantity is a formula on the take-off sheet.
    let quantity = bill.formula("4-1", 2);
    assert!(quantity.starts_with("ROUND('حصر الكميات'!$I$") && quantity.ends_with(",2)"), "{quantity}");
    assert!(near(bill.number("4-1", 2), 1307.59));
    // Amounts, and the totals over them.
    assert!(near(bill.number("4-1", 5), 13_075.9));
    assert!(near(bill.number("إجمالي أعمال الأرضيات", 5), 13_075.9));
    assert!(near(bill.number("7-1-1", 5), 200.0));
    assert!(near(bill.number("إجمالي البنود العامة", 5), 50.0));
    assert!(near(bill.number("إجمالي تكلفة الاعمال المعمارية", 5), 13_325.9));
    assert!(near(bill.number("ضريبة القيمة المضافة", 5), 1_998.89));
    assert!(near(bill.number("الإجمالي شامل ضريبة القيمة المضافة", 5), 15_324.79));
    // The header shows the floor and the total before VAT.
    assert_eq!(bill.0[&(5, 1)].value.text(), "الأرضي");
    let total = bill.row("إجمالي تكلفة الاعمال المعمارية");
    assert_eq!(bill.0[&(6, 2)].formula.as_deref(), Some(format!("F{}", total + 1).as_str()));
    assert!(near(bill.number("إجمالي تكلفة الاعمال المعمارية:", 2), 13_325.9));
    // Items the app doesn't measure are there to be filled in.
    assert_eq!(bill.0.get(&(bill.row("1-1"), 2)), None);
    assert_eq!(bill.0[&(bill.row("تنظيف الموقع"), 0)].value.text(), "11");

    // It prints from the top down to the source line, six columns wide.
    let source = bill.0.values().find(|c| c.value.text().starts_with("المصدر:")).expect("a source line").row;
    let mut workbook = String::new();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    zip.by_name("xl/workbook.xml").unwrap().read_to_string(&mut workbook).unwrap();
    let area = format!("'جدول الكميات'!$A$1:$F${}</definedName>", source + 1);
    assert!(workbook.contains("_xlnm.Print_Area") && workbook.contains(&area), "{area}");

    // And it is never taken for the office's list.
    assert_eq!(import(&bytes, "D01 quantities الأرضي.xlsx"), Err(ImportError::OwnBill));

    // Exported again over that file: everything typed reads back, and the
    // new bill comes to the same figures.
    let old = OldBill::read(&mut xlsx_read::open(&bytes).unwrap()).unwrap().expect("one of the app's bills");
    let (typed, kept) = old.kept_for("D01.dwg", None);
    assert_eq!(kept, Kept::All);
    assert_eq!(
        (&typed.prices, &typed.quantities, &typed.general),
        (&previous.prices, &previous.quantities, &previous.general)
    );
    let again = bill_to_bytes(&found, &[], &setup, &typed, &Options { floor: "", ..options }).unwrap();
    let mut book = xlsx_read::open(&again).unwrap();
    let second = Sheet(book.cells(0).unwrap().into_iter().map(|c| ((c.row, c.col), c)).collect());
    for row in [
        "4-1",
        "7-1-1",
        "إجمالي البنود العامة",
        "إجمالي تكلفة الاعمال المعمارية",
        "ضريبة القيمة المضافة",
        "الإجمالي شامل ضريبة القيمة المضافة",
    ] {
        assert!(near(second.number(row, 5), bill.number(row, 5)), "{row}");
    }
    // The floor's name stays without being typed again.
    assert_eq!(second.0[&(5, 1)].value.text(), "الأرضي");
}
