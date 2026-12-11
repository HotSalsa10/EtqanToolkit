//! The done test for bills of quantities (ADR-0006): items measured from
//! rooms with a setup (types, lines, outlines), against the engineer's own
//! take-off sheet.
//!
//! The drawings, setups and sheets are private and never committed. Point
//! `ETK_SAMPLES` at them; `$ETK_SAMPLES/boq-answers.txt` holds the cases:
//!
//! ```text
//! case | <file.dwg> | <x0,y0,x1,y1: the plan> | <metres per unit> | <setup.json>
//! item | <item number> | <sheet quantity> | <allowed % | report> | <amount> <why>; <amount> <why>
//! bill | <list.xlsx> | <typed>; <typed> | <total> | <VAT> | <total with VAT>
//! list | <list.xlsx> | <sections> | <sub-headings> | <clauses> | <items> | <issues>
//! ```
//!
//! Each amount is a difference already explained (a part of the sheet's
//! quantity on another floor, a choice the setup makes differently); what is
//! left must be within the allowed percentage. Items marked `report` are
//! printed, not checked, until their differences are explained.
//!
//! A `bill` line is the priced bill (ADR-0007) of the case above it: the
//! case's rooms in the office's item list, with what an engineer would type
//! ("4-1=×10" is a price, "7-1-1=2×100" a quantity and a price,
//! "general=1×50" a general item), and the three figures it must come to.
//! A `list` line is an office workbook and what an import must find in it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use etk_drawing::{LoadOptions, Rect, load};
use etk_rooms::bill::{Cell, Options, Previous, RowKey};
use etk_rooms::boq::{Setup, take_off};
use etk_rooms::import::import_file;
use etk_rooms::items::{BillRow, ItemList};
use etk_rooms::xlsx_read::{self, Value};
use etk_rooms::{Settings, find, plan};

struct Item {
    number: String,
    sheet: f64,
    allowed: Option<f64>,
    adjustments: Vec<(f64, String)>,
}

/// A priced bill: the list it is laid out from, what is typed in it (an
/// item's number or "general", a quantity if one is typed, and a price), and
/// its total, VAT and total with VAT.
struct Priced {
    list: PathBuf,
    typed: Vec<(String, Option<f64>, f64)>,
    figures: [f64; 3],
}

struct Case {
    file: PathBuf,
    view: Rect,
    unit_m: f64,
    setup: PathBuf,
    items: Vec<Item>,
    bills: Vec<Priced>,
}

/// An office workbook, and its sections, sub-headings, clauses, items and
/// issues.
struct Listed {
    file: PathBuf,
    counts: [usize; 4],
    issues: usize,
}

#[derive(Default)]
struct Answers {
    cases: Vec<Case>,
    lists: Vec<Listed>,
}

fn answers() -> Answers {
    let Some(dir) = std::env::var_os("ETK_SAMPLES").map(PathBuf::from) else {
        eprintln!("ETK_SAMPLES is not set; skipping the BOQ check");
        return Answers::default();
    };
    answers_in(&dir)
}

fn answers_in(dir: &Path) -> Answers {
    let Ok(text) = std::fs::read_to_string(dir.join("boq-answers.txt")) else {
        eprintln!("no boq-answers.txt in ETK_SAMPLES; skipping the BOQ check");
        return Answers::default();
    };
    let mut cases: Vec<Case> = Vec::new();
    let mut lists = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let f: Vec<&str> = line.split('|').map(str::trim).collect();
        match f[0] {
            "case" => {
                let v: Vec<f64> = f[2].split(',').map(|n| n.trim().parse().unwrap()).collect();
                cases.push(Case {
                    file: dir.join(f[1]),
                    view: Rect::new([v[0], v[1]], [v[2], v[3]]),
                    unit_m: f[3].parse().unwrap(),
                    setup: dir.join(f[4]),
                    items: Vec::new(),
                    bills: Vec::new(),
                });
            }
            "item" => {
                let adjustments = f
                    .get(4)
                    .into_iter()
                    .flat_map(|a| a.split(';'))
                    .map(str::trim)
                    .filter(|a| !a.is_empty())
                    .map(|a| {
                        let (n, why) = a.split_once(' ').unwrap_or((a, ""));
                        (n.parse().unwrap(), why.to_string())
                    })
                    .collect();
                cases.last_mut().expect("an item before any case").items.push(Item {
                    number: f[1].to_string(),
                    sheet: f[2].parse().unwrap(),
                    allowed: f[3].parse().ok(),
                    adjustments,
                });
            }
            "bill" => {
                let typed = f[2].split(';').map(str::trim).filter(|t| !t.is_empty()).map(|t| {
                    let (what, values) = t.split_once('=').unwrap_or_else(|| panic!("no = in {t}"));
                    let (quantity, price) = values.split_once('×').unwrap_or_else(|| panic!("no × in {t}"));
                    (what.trim().to_string(), quantity.trim().parse().ok(), price.trim().parse().unwrap())
                });
                cases.last_mut().expect("a bill before any case").bills.push(Priced {
                    list: dir.join(f[1]),
                    typed: typed.collect(),
                    figures: [f[3].parse().unwrap(), f[4].parse().unwrap(), f[5].parse().unwrap()],
                });
            }
            "list" => lists.push(Listed {
                file: dir.join(f[1]),
                counts: std::array::from_fn(|i| f[2 + i].parse().unwrap()),
                issues: f[6].parse().unwrap(),
            }),
            other => panic!("unknown line kind {other}"),
        }
    }
    Answers { cases, lists }
}

/// The office's list in `file`, or why it can't be read.
fn list_in(file: &Path) -> ItemList {
    import_file(file).unwrap_or_else(|e| panic!("{}", e.message(&file.file_name().unwrap().to_string_lossy())))
}

#[test]
fn items_match_the_engineers_sheet() {
    let mut failures = Vec::new();
    for case in answers().cases {
        let d = load(&case.file, &LoadOptions::default()).unwrap();
        let setup = Setup::read(&case.setup).unwrap();
        let plan = setup.apply(&plan(&d, case.view), case.unit_m, case.view);
        let found = find(&plan, &Settings::new(case.unit_m));
        let take = take_off(&found, &setup);
        let name = case.file.file_name().unwrap().to_string_lossy();
        println!("{name}: {} rooms, {} untyped", found.rooms.len(), take.untyped.len());
        println!("{:<6} {:>10} {:>10} {:>10} {:>7}", "item", "ours", "sheet", "expected", "left");
        for item in &case.items {
            let ours: f64 = take
                .lines
                .iter()
                .filter(|l| l.item.split_whitespace().next() == Some(item.number.as_str()))
                .map(|l| l.quantity)
                .sum();
            let expected = item.sheet + item.adjustments.iter().map(|a| a.0).sum::<f64>();
            let left = (ours - expected) / expected * 100.0;
            let verdict = match item.allowed {
                Some(allowed) if left.abs() > allowed => {
                    failures.push(format!("{name} {}: {left:+.2}% left, {allowed}% allowed", item.number));
                    "FAIL"
                }
                Some(_) => "ok",
                None => "report",
            };
            println!("{:<6} {ours:>10.2} {:>10.2} {expected:>10.2} {left:>+6.2}% {verdict}", item.number, item.sheet);
            for (amount, why) in &item.adjustments {
                println!("{:<6} {:>32} {amount:>+10.2}  {why}", "", "");
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn answers_file_format_is_read() {
    // The parser on a tiny file, so a typo in the private one fails loudly.
    let dir = std::env::temp_dir().join(format!("etk-boq-answers-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("boq-answers.txt"),
        "# a comment\ncase | D99.dwg | 0,0,10,10 | 1 | setup.json\nitem | 3-1 | 100 | 1 | -10 first floor; +2.5 corner\nitem | 1-1 | 50 | report |\nbill | D99 bill.xlsx | 4-1=×10; 7-1-1=2×100; general=1×50 | 13325.90 | 1998.89 | 15324.79\nlist | D99 bill.xlsx | 12 | 3 | 19 | 77 | 0\n",
    )
    .unwrap();
    let Answers { cases, lists } = answers_in(&dir);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(cases.len(), 1);
    assert_eq!(cases[0].setup, Path::new(&dir).join("setup.json"));
    let items = &cases[0].items;
    assert_eq!(items.len(), 2);
    assert_eq!((items[0].number.as_str(), items[0].sheet, items[0].allowed), ("3-1", 100.0, Some(1.0)));
    assert_eq!(items[0].adjustments, [(-10.0, "first floor".to_string()), (2.5, "corner".to_string())]);
    assert_eq!(items[1].allowed, None);
    assert!(items[1].adjustments.is_empty());
    let bill = &cases[0].bills[0];
    assert_eq!(bill.list, Path::new(&dir).join("D99 bill.xlsx"));
    let typed = |what: &str, quantity: Option<f64>, price: f64| (what.to_string(), quantity, price);
    assert_eq!(
        bill.typed,
        [typed("4-1", None, 10.0), typed("7-1-1", Some(2.0), 100.0), typed("general", Some(1.0), 50.0)]
    );
    assert_eq!(bill.figures, [13325.9, 1998.89, 15324.79]);
    assert_eq!(lists.len(), 1);
    assert_eq!((lists[0].counts, lists[0].issues), ([12, 3, 19, 77], 0));
}

#[test]
fn item_lists_are_read_as_counted() {
    let mut failures = Vec::new();
    for listed in answers().lists {
        let list = list_in(&listed.file);
        // The office's files keep their own names; they are counted here in
        // the order of the answers file.
        let [sections, headings, clauses, items] = list.counts();
        println!("list: {sections} sections, {headings} sub-headings, {clauses} clauses, {items} items");
        for issue in &list.issues {
            println!("  issue: {}", issue.text());
        }
        if (list.counts(), list.issues.len()) != (listed.counts, listed.issues) {
            failures.push(format!(
                "{:?} with {} issues, not {:?} with {}",
                list.counts(),
                list.issues.len(),
                listed.counts,
                listed.issues
            ));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn priced_bills_add_up() {
    let mut failures = Vec::new();
    for case in answers().cases.into_iter().filter(|c| !c.bills.is_empty()) {
        let d = load(&case.file, &LoadOptions::default()).unwrap();
        let mut setup = Setup::read(&case.setup).unwrap();
        let plan = setup.apply(&plan(&d, case.view), case.unit_m, case.view);
        let found = find(&plan, &Settings::new(case.unit_m));
        let name = case.file.file_name().unwrap().to_string_lossy();
        for priced in &case.bills {
            let list = list_in(&priced.list);
            // What is typed: on an item, kept by its number and its unit.
            let mut previous = Previous::default();
            for (what, quantity, price) in &priced.typed {
                if what == "general" {
                    let quantity = Cell::Number(quantity.unwrap_or(1.0));
                    let item =
                        [Cell::Empty, Cell::text("بند عام"), quantity, Cell::text("مقطوعة"), Cell::Number(*price)];
                    previous.general.push(item);
                    continue;
                }
                let unit = list.rows.iter().find_map(|row| match row {
                    BillRow::Item { number, unit, .. } if number == what => Some(unit.as_str()),
                    _ => None,
                });
                let key = RowKey::of(what, "", unit.unwrap_or_else(|| panic!("no item {what} in the list")));
                previous.prices.insert(key.clone(), Cell::Number(*price));
                if let Some(quantity) = quantity {
                    previous.quantities.insert(key, Cell::Number(*quantity));
                }
            }
            setup.item_list = Some(Arc::new(list));
            let options = Options { source: &name, ..Options::default() };
            let bytes = etk_rooms::xlsx::bill_to_bytes(&found, &plan.labels, &setup, &previous, &options).unwrap();

            // Read back: the three figures, found by their words.
            let mut book = xlsx_read::open(&bytes).unwrap();
            let cells: HashMap<(u32, u16), xlsx_read::Cell> =
                book.cells(0).unwrap().into_iter().map(|c| ((c.row, c.col), c)).collect();
            let row = |text: &str| cells.values().find(|c| c.col == 1 && c.value.text() == text).map(|c| c.row);
            let vat = row("ضريبة القيمة المضافة").expect("a VAT row");
            let with = row("الإجمالي شامل ضريبة القيمة المضافة").expect("a total with VAT");
            let number = |row: u32| match cells.get(&(row, 5)).map(|c| &c.value) {
                Some(Value::Number(x)) => *x,
                other => panic!("F{}: {other:?}", row + 1),
            };
            let figures = [number(vat - 1), number(vat), number(with)];
            println!(
                "{name} bill: total {:.2}, VAT {:.2}, with VAT {:.2} (rows {}, {}, {})",
                figures[0],
                figures[1],
                figures[2],
                vat,
                vat + 1,
                with + 1
            );
            if figures.iter().zip(priced.figures).any(|(ours, theirs)| (ours - theirs).abs() > 0.005) {
                failures.push(format!("{name}: {figures:?}, not {:?}", priced.figures));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
