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
//! ```
//!
//! Each amount is a difference already explained (a part of the sheet's
//! quantity on another floor, a choice the setup makes differently); what is
//! left must be within the allowed percentage. Items marked `report` are
//! printed, not checked, until their differences are explained.

use std::path::{Path, PathBuf};

use etk_drawing::{LoadOptions, Rect, load};
use etk_rooms::boq::{Setup, take_off};
use etk_rooms::{Settings, find, plan};

struct Item {
    number: String,
    sheet: f64,
    allowed: Option<f64>,
    adjustments: Vec<(f64, String)>,
}

struct Case {
    file: PathBuf,
    view: Rect,
    unit_m: f64,
    setup: PathBuf,
    items: Vec<Item>,
}

fn cases() -> Vec<Case> {
    let Some(dir) = std::env::var_os("ETK_SAMPLES").map(PathBuf::from) else {
        eprintln!("ETK_SAMPLES is not set; skipping the BOQ check");
        return Vec::new();
    };
    cases_in(&dir)
}

fn cases_in(dir: &Path) -> Vec<Case> {
    let Ok(text) = std::fs::read_to_string(dir.join("boq-answers.txt")) else {
        eprintln!("no boq-answers.txt in ETK_SAMPLES; skipping the BOQ check");
        return Vec::new();
    };
    let mut cases: Vec<Case> = Vec::new();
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
            other => panic!("unknown line kind {other}"),
        }
    }
    cases
}

#[test]
fn items_match_the_engineers_sheet() {
    let mut failures = Vec::new();
    for case in cases() {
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
        "# a comment\ncase | D99.dwg | 0,0,10,10 | 1 | setup.json\nitem | 3-1 | 100 | 1 | -10 first floor; +2.5 corner\nitem | 1-1 | 50 | report |\n",
    )
    .unwrap();
    let cases = cases_in(&dir);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(cases.len(), 1);
    assert_eq!(cases[0].setup, Path::new(&dir).join("setup.json"));
    let items = &cases[0].items;
    assert_eq!(items.len(), 2);
    assert_eq!((items[0].number.as_str(), items[0].sheet, items[0].allowed), ("3-1", 100.0, Some(1.0)));
    assert_eq!(items[0].adjustments, [(-10.0, "first floor".to_string()), (2.5, "corner".to_string())]);
    assert_eq!(items[1].allowed, None);
    assert!(items[1].adjustments.is_empty());
}
