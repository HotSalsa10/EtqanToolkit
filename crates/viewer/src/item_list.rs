//! The office's item list in the app (DESIGN §5.2f): what an import says,
//! and its issues as rows of the Issues tab. Reading the workbook is
//! `etk_rooms::import`; the list itself lives in the room setup.

use std::collections::HashMap;

use etk_rooms::boq::{Check, TakeOff};
use etk_rooms::items::{BillRow, ItemKey, ItemList, item_key};

use crate::format::{count, plural};
use crate::issues::{Effect, Issue};

/// Most item numbers one line of a note names.
const NAMED: usize = 6;

/// What a note says about an import: its message, and a line for each thing
/// to look at.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Imported {
    pub message: String,
    pub lines: Vec<String>,
    /// The list has issues to show.
    pub issues: usize,
}

/// The items of `list` by number: their words and unit.
fn items(list: &ItemList) -> HashMap<String, (&str, &str)> {
    fn item(row: &BillRow) -> Option<(String, (&str, &str))> {
        match (row, item_key(row.number())) {
            (BillRow::Item { text, unit, .. }, Some(ItemKey::Number(n))) => Some((n, (text.as_str(), unit.as_str()))),
            _ => None,
        }
    }
    list.rows.iter().filter_map(item).collect()
}

/// How `list` differs from `old` by item number: "3 changed, 1 removed".
/// Empty when their items are the same.
fn difference(list: &ItemList, old: &ItemList) -> String {
    let (new, old) = (items(list), items(old));
    let added = new.keys().filter(|n| !old.contains_key(*n)).count();
    let changed = new.iter().filter(|(n, item)| old.get(*n).is_some_and(|was| was != *item)).count();
    let removed = old.keys().filter(|n| !new.contains_key(*n)).count();
    let parts = [(added, "added"), (changed, "changed"), (removed, "removed")];
    let said: Vec<String> =
        parts.iter().filter(|(n, _)| *n > 0).map(|(n, what)| format!("{} {what}", count(*n))).collect();
    said.join(", ")
}

/// "4-6, 8-3", or the first few and how many more.
fn named(numbers: &[&str]) -> String {
    let shown = numbers[..numbers.len().min(NAMED)].join(", ");
    match numbers.len().saturating_sub(NAMED) {
        0 => shown,
        more => format!("{shown} and {} more", count(more)),
    }
}

/// What to say once `list` is the drawing's item list in place of `old`,
/// with `take` measured against it.
pub(crate) fn imported(list: &ItemList, old: Option<&ItemList>, take: &TakeOff) -> Imported {
    let [sections, _, _, items] = list.counts();
    let (items, from) = (plural(items, "item", "items"), &list.source);
    let message = match old {
        None => format!(
            "Imported {items} in {} from {from}. Ctrl+Z removes the list.",
            plural(sections, "section", "sections")
        ),
        Some(old) if old == list => format!("{from} is the item list this drawing already has."),
        Some(old) => {
            let difference = difference(list, old);
            let colon = if difference.is_empty() { "" } else { ": " };
            format!("Imported {items} from {from}{colon}{difference}. Ctrl+Z puts back the list you had.")
        }
    };

    // What the finishes already set up make of the new list.
    let checks = take.checks(Some(list));
    let numbers = |wanted: fn(&Check) -> bool| {
        let mut numbers: Vec<&str> = checks
            .iter()
            .filter(|c| wanted(c))
            .filter_map(|c| take.lines.get(c.line()))
            .map(|l| l.key.as_str())
            .collect();
        numbers.dedup();
        numbers
    };
    // One line for each kind of misfit: its count, in one or many words, and
    // the numbers.
    let mut lines = Vec::new();
    let mut say = |numbers: Vec<&str>, one: &str, many: &str| match numbers.len() {
        0 => {}
        1 => lines.push(format!("1 {one}: {}.", named(&numbers))),
        n => lines.push(format!("{} {many}: {}.", count(n), named(&numbers))),
    };
    say(
        numbers(|c| matches!(c, Check::NotInList { .. })),
        "item used by finishes isn't in the list",
        "items used by finishes aren't in the list",
    );
    say(
        numbers(|c| matches!(c, Check::NotAnItem { .. })),
        "number used by finishes is a heading or clause in the list, not an item",
        "numbers used by finishes are headings or clauses in the list, not items",
    );
    say(
        numbers(|c| matches!(c, Check::UnitDiffers { .. })),
        "item's unit doesn't fit how its finishes are measured",
        "items' units don't fit how their finishes are measured",
    );
    say(
        numbers(|c| matches!(c, Check::LabelDiffers { .. })),
        "item reads differently in the list",
        "items read differently in the list",
    );
    match list.issues.len() {
        0 => {}
        n => lines.push(format!("{} in the item list.", plural(n, "issue", "issues"))),
    }
    Imported { message, lines, issues: list.issues.len() }
}

/// The list's issues as rows of the Issues tab, after the drawing's own.
pub(crate) fn issues(list: &ItemList) -> Vec<Issue> {
    let row = |issue: &etk_rooms::items::ListIssue| Issue {
        effect: Effect::Note,
        title: format!("Item list: {}", issue.text()),
        consequence: format!("In {}", list.source),
        path: None,
    };
    list.issues.iter().map(row).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use etk_rooms::boq::{Finish, Measure, RoomType, Setup, take_off};
    use etk_rooms::items::ListIssue;
    use etk_rooms::{Found, Room};

    use super::*;

    fn item(number: &str, text: &str, unit: &str) -> BillRow {
        BillRow::Item { number: number.into(), text: text.into(), unit: unit.into(), price: None }
    }

    fn list(rows: Vec<BillRow>) -> ItemList {
        ItemList { source: "D01 bill.xlsx".into(), sheet: "bill".into(), rows, ..ItemList::default() }
    }

    fn floors() -> ItemList {
        list(vec![
            BillRow::Section { number: "4".into(), title: "أعمال الأرضيات".into() },
            item("4-1", "بلاط تيرازو", "م2"),
            item("4-2", "بلاط بورسلان", "م2"),
            item("4-3", "وزرة رخام", "م.ط"),
        ])
    }

    /// One room whose type has `finishes`, measured against `list`.
    fn take(finishes: &[&str], list: &ItemList) -> TakeOff {
        let room = Room { number: "G-1".into(), area_m2: 20.0, perimeter_m: 18.0, wall_m: 18.0, ..Room::default() };
        let found = Found { rooms: vec![room], ..Found::default() };
        let mut setup = Setup { item_list: Some(Arc::new(list.clone())), ..Setup::default() };
        let finishes = finishes.iter().map(|f| Finish { item: (*f).into(), measure: Measure::Floor }).collect();
        setup.types.push(RoomType { name: "غرفة".into(), finishes });
        setup.assign.insert("G-1".into(), "غرفة".into());
        take_off(&found, &setup)
    }

    #[test]
    fn a_first_import_says_what_came_in() {
        let list = floors();
        let said = imported(&list, None, &take(&["4-1 بلاط"], &list));
        assert_eq!(said.message, "Imported 3 items in 1 section from D01 bill.xlsx. Ctrl+Z removes the list.");
        assert_eq!((said.lines, said.issues), (vec![], 0));
    }

    #[test]
    fn importing_again_says_what_changed() {
        let old = floors();
        // 4-1 reworded, 4-3 gone, 4-4 new.
        let new = list(vec![
            BillRow::Section { number: "4".into(), title: "أعمال الأرضيات".into() },
            item("٤-١", "بلاط تيرازو 30×30", "م2"),
            item("4-2", "بلاط بورسلان", "م2"),
            item("4-4", "بلاط رخام", "م2"),
        ]);
        let nothing = take(&[], &new);
        assert_eq!(
            imported(&new, Some(&old), &nothing).message,
            "Imported 3 items from D01 bill.xlsx: 1 added, 1 changed, 1 removed. Ctrl+Z puts back the list you had."
        );
        // The same items under another title: nothing to count.
        let mut retitled = old.clone();
        retitled.band = "الأعمال المعمارية".into();
        assert_eq!(
            imported(&retitled, Some(&old), &nothing).message,
            "Imported 3 items from D01 bill.xlsx. Ctrl+Z puts back the list you had."
        );
        assert_eq!(
            imported(&old, Some(&old), &nothing).message,
            "D01 bill.xlsx is the item list this drawing already has."
        );
    }

    #[test]
    fn finishes_the_list_does_not_fit_are_named() {
        let mut list = floors();
        list.issues = vec![ListIssue::ItemWithoutNumber { row: 9 }, ListIssue::OtherSheet { name: "ملخص".into() }];
        // 4-1 as the list has it, 4-2 under other words, 4-6 and 8-3 not in
        // the list, 4 a section, and 4-3 a length measured as a floor.
        let finishes = ["4-1 بلاط", "4-2 دهان بلاستيك", "4-6 سيراميك", "8-3 دهان", "4 أرضيات", "4-3 وزرة"];
        let take = take(&finishes, &list);
        let said = imported(&list, None, &take);
        assert_eq!(
            said.lines,
            [
                "2 items used by finishes aren't in the list: 4-6, 8-3.",
                "1 number used by finishes is a heading or clause in the list, not an item: 4.",
                "1 item's unit doesn't fit how its finishes are measured: 4-3.",
                "1 item reads differently in the list: 4-2.",
                "2 issues in the item list.",
            ]
        );
        assert_eq!(said.issues, 2);
        // Many are named up to a point.
        let numbers = ["1", "2", "3", "4", "5", "6", "7", "8"];
        assert_eq!(named(&numbers), "1, 2, 3, 4, 5, 6 and 2 more");
        assert_eq!(named(&numbers[..6]), "1, 2, 3, 4, 5, 6");
    }

    #[test]
    fn list_issues_are_rows_of_the_issues_tab() {
        let mut list = floors();
        list.issues = vec![ListIssue::SectionTwice { number: "2".into(), rows: [13, 17] }];
        let rows = issues(&list);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "Item list: Section 2 appears twice (rows 13 and 17).");
        assert_eq!((rows[0].consequence.as_str(), rows[0].effect), ("In D01 bill.xlsx", Effect::Note));
    }
}
