//! The office's item list (ADR-0007), and how a finish is matched to one of
//! its items: by the item's number, however the engineer wrote it.
//!
//! The list is the office's own bill workbook read row by row: its sections,
//! sub-headings, clauses and items, word for word. A finish names an item as
//! free text, its number first ("4-1 بلاط تيرازو"); the number binds it, so a
//! label that has drifted from the list's wording still finds its item, and
//! "٤-١" or "4.1" finds it too. The item's unit decides how it may be
//! measured: an area item on floors, ceilings or walls, a length item along
//! the walls. Counted items, lump sums and volumes are typed in the bill.

use serde::{Deserialize, Serialize};

/// The office's item list, read from its bill workbook: its rows in order,
/// text exactly as written, ends trimmed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemList {
    /// The workbook's file name, never its folder.
    pub source: String,
    /// The sheet the list was read from.
    pub sheet: String,
    /// The header's labels and values, in order ("المشروع  /", …).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub header: Vec<(String, String)>,
    /// The label beside the bill's total ("إجمالي تكلفة الاعمال المعمارية:").
    #[serde(skip_serializing_if = "String::is_empty")]
    pub total_label: String,
    /// The band above the headings ("الأعمال المعمارية").
    #[serde(skip_serializing_if = "String::is_empty")]
    pub band: String,
    pub rows: Vec<BillRow>,
    /// What couldn't be read cleanly, kept while the list is in use.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<ListIssue>,
}

/// One row of the list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BillRow {
    /// A section: a whole number and its title ("4", "أعمال تبليط الأرضيات").
    Section { number: String, title: String },
    /// A sub-heading inside a section ("7-1", "الأبواب المعدنية :").
    Heading { number: String, title: String },
    /// Words that belong to the bill but price nothing, numbered as written:
    /// "-", "" or "5-1".
    Clause { number: String, text: String },
    /// An item to price.
    Item {
        number: String,
        text: String,
        /// As written ("م2", "م.ط", "عدد", "مقطوعية").
        unit: String,
        /// The workbook's unit price, when it had one (an estimate).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        price: Option<f64>,
    },
}

impl BillRow {
    /// The number as written.
    pub fn number(&self) -> &str {
        match self {
            BillRow::Section { number, .. }
            | BillRow::Heading { number, .. }
            | BillRow::Clause { number, .. }
            | BillRow::Item { number, .. } => number,
        }
    }

    /// The title, the clause's words or the item's description.
    pub fn text(&self) -> &str {
        match self {
            BillRow::Section { title, .. } | BillRow::Heading { title, .. } => title,
            BillRow::Clause { text, .. } | BillRow::Item { text, .. } => text,
        }
    }
}

impl ItemList {
    /// How many sections, sub-headings, clauses and items it has, in that
    /// order: what an import reports.
    pub fn counts(&self) -> [usize; 4] {
        let mut counts = [0; 4];
        for row in &self.rows {
            counts[match row {
                BillRow::Section { .. } => 0,
                BillRow::Heading { .. } => 1,
                BillRow::Clause { .. } => 2,
                BillRow::Item { .. } => 3,
            }] += 1;
        }
        counts
    }

    /// The title of the section row `row` is in; empty before the first.
    pub fn section_title(&self, row: usize) -> &str {
        self.rows[..=row.min(self.rows.len().saturating_sub(1))]
            .iter()
            .rev()
            .find_map(|r| match r {
                BillRow::Section { title, .. } => Some(title.as_str()),
                _ => None,
            })
            .unwrap_or("")
    }

    /// The row of the section `row` is in: the nearest one above it.
    pub fn section_row(&self, row: usize) -> Option<usize> {
        self.rows.get(..=row)?.iter().rposition(|r| matches!(r, BillRow::Section { .. }))
    }

    /// The rows of the items a finish can pick: those in a unit the app
    /// measures that match `query`. Every word typed must be in the item's
    /// number, its description or its section's title, as [`search_text`]
    /// reads them, and a number matches however it is typed ("4.1" finds
    /// 4-1); no words match every item. Items whose number starts with the
    /// first word come first; each part keeps the list's order.
    pub fn picks(&self, query: &str) -> Vec<usize> {
        let query = search_text(query);
        let words: Vec<&str> = query.split(' ').filter(|word| !word.is_empty()).collect();
        // A word that is a number, as numbers are read: "4.1" and "4-" are
        // "4-1" and "4-".
        let as_number = |word: &str| match item_key(word) {
            Some(ItemKey::Number(n)) if item_label(word).is_empty() => {
                let open = word.ends_with(['-', '.', '/', '–', '—']);
                Some(if open { format!("{n}-") } else { n })
            }
            _ => None,
        };
        let (mut first, mut rest) = (Vec::new(), Vec::new());
        for (row, r) in self.rows.iter().enumerate() {
            let BillRow::Item { number, text, unit, .. } = r else { continue };
            if !unit_kind(unit).measured() {
                continue;
            }
            let key = match item_key(number) {
                Some(ItemKey::Number(n)) => n,
                _ => String::new(),
            };
            let read = search_text(&format!("{number} {text} {}", self.section_title(row)));
            let has = |word: &&str| read.contains(*word) || as_number(word).is_some_and(|n| key.contains(&n));
            if !words.iter().all(has) {
                continue;
            }
            let starts = words.first().is_some_and(|word| match as_number(word) {
                Some(n) => key.starts_with(&n),
                None => search_text(number).starts_with(word),
            });
            if starts { first.push(row) } else { rest.push(row) }
        }
        first.extend(rest);
        first
    }

    /// The row of the section numbered as `number`'s first part ("10" for
    /// "10-5"), where an item the list doesn't have goes.
    pub fn section_for(&self, number: &str) -> Option<usize> {
        let first = ItemKey::Number(number.split('-').next()?.to_string());
        self.rows
            .iter()
            .position(|r| matches!(r, BillRow::Section { .. }) && item_key(r.number()) == Some(first.clone()))
    }
}

/// What the import couldn't read cleanly. Rows are the workbook's, from 1.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "issue", rename_all = "snake_case")]
pub enum ListIssue {
    SectionTwice {
        number: String,
        rows: [u32; 2],
    },
    ItemTwice {
        number: String,
        rows: [u32; 2],
    },
    /// Two items whose numbers differ only in what isn't read, a letter:
    /// "4-1-أ" and "4-1-ب".
    ItemsReadAlike {
        numbers: [String; 2],
        rows: [u32; 2],
    },
    HeadingsWithoutItems {
        numbers: Vec<String>,
    },
    /// Rows under the total the list ends at (`row`), without a unit, whose
    /// numbers carry the list's on.
    LeftOutAfterTotal {
        row: u32,
        numbers: Vec<String>,
    },
    /// Rows under the total the list ends at (`row`) that have a unit, but
    /// nothing else an item is known by: no number the app reads, no
    /// price, and a unit the app doesn't know.
    UnitRowsLeftOut {
        row: u32,
        rows: Vec<u32>,
    },
    ItemWithoutNumber {
        row: u32,
    },
    /// An item whose number's cell holds what isn't read as a number: "ع-1".
    NumberNotRead {
        row: u32,
        number: String,
    },
    NumberReadAsDate {
        row: u32,
        value: String,
    },
    /// A unit as written, and the rows of the items that have it.
    UnknownUnit {
        unit: String,
        rows: Vec<u32>,
    },
    /// A date above the headings, where the project's lines are: it reads as
    /// a number, and was left out.
    HeaderDate {
        row: u32,
        value: String,
    },
    OtherSheet {
        name: String,
    },
    /// A sheet that couldn't be read, and why.
    SheetNotRead {
        name: String,
        why: String,
    },
}

impl ListIssue {
    /// What the engineer reads in Issues and the CLI.
    pub fn text(&self) -> String {
        match self {
            ListIssue::SectionTwice { number, rows } => {
                format!("Section {number} appears twice (rows {} and {}).", rows[0], rows[1])
            }
            ListIssue::ItemTwice { number, rows } => {
                format!("Item {number} appears twice (rows {} and {}); finishes use the first.", rows[0], rows[1])
            }
            ListIssue::ItemsReadAlike { numbers, rows } => format!(
                "Items {} and {} (rows {} and {}) read as one number: a letter in a number isn't read. Finishes use the first.",
                numbers[0], numbers[1], rows[0], rows[1]
            ),
            ListIssue::HeadingsWithoutItems { numbers } => {
                let (verb, they) =
                    if numbers.len() == 1 { ("has", "it is a heading") } else { ("have", "they are headings") };
                format!(
                    "{} {verb} no unit and nothing numbered under {}, so {they}.",
                    and_list(numbers),
                    if numbers.len() == 1 { "it" } else { "them" }
                )
            }
            ListIssue::LeftOutAfterTotal { row, numbers } => {
                let (comes, was, it_is, its_unit) = if numbers.len() == 1 {
                    ("comes", "was", "it is an item", "its unit")
                } else {
                    ("come", "were", "they are items", "their units")
                };
                format!(
                    "The list ends at the total in row {row}. {} {comes} after it without a unit and {was} left out: if {it_is}, type {its_unit} in the office's file and import again.",
                    and_list(numbers)
                )
            }
            ListIssue::UnitRowsLeftOut { row, rows } => {
                let (first, last) =
                    (rows.first().copied().unwrap_or_default(), rows.last().copied().unwrap_or_default());
                let which = match rows.len() {
                    1 => format!(
                        "Row {first} comes after it with a unit, but no price and no number the app reads, and was left out: if it is an item, number it like 4-1"
                    ),
                    n => format!(
                        "{n} rows after it (rows {first} to {last}) have a unit, but no price and no number the app reads, and were left out: if they are items, number them like 4-1"
                    ),
                };
                format!("The list ends at the total in row {row}. {which} in the office's file and import again.")
            }
            ListIssue::ItemWithoutNumber { row } => {
                format!("Row {row}: an item without a number; finishes can't use it.")
            }
            ListIssue::NumberNotRead { row, number } => format!(
                "Row {row}: the item's number «{number}» isn't read as a number, so finishes can't use it. A number is digits joined by dashes or dots, like 4-1."
            ),
            ListIssue::NumberReadAsDate { row, value } => format!(
                "Row {row}: the item number reads {value}. If it was typed like 4-1, Excel took it for a date: format the column as Text in the office's file, type the number again and import again."
            ),
            ListIssue::UnknownUnit { unit, rows } => {
                let keeps = if rows.len() == 1 { "the item keeps" } else { "the items keep" };
                format!(
                    "{}: unit «{unit}» isn't one the app knows; {keeps} it as written. If it is an area or a length, type م2 or م.ط in the office's file and import again.",
                    rows_text(rows)
                )
            }
            ListIssue::HeaderDate { row, value } => format!(
                "Row {row}: the value beside the label reads {value}, which is how Excel stores a date, so it was left empty. Type it in the bill's header."
            ),
            ListIssue::OtherSheet { name } => format!("Sheet {name} also has bill columns; only the first was read."),
            ListIssue::SheetNotRead { name, why } => format!("Sheet {name} couldn't be read ({why}) and was left out."),
        }
    }
}

/// "Row 5", "Rows 5, 8 and 12", "Rows 5, 8, 12, 14 and 9 more".
fn rows_text(rows: &[u32]) -> String {
    const SHOWN: usize = 4;
    let shown: Vec<String> = rows.iter().take(SHOWN).map(u32::to_string).collect();
    match rows.len() {
        1 => format!("Row {}", shown[0]),
        n if n <= SHOWN => format!("Rows {}", and_list(&shown)),
        n => format!("Rows {} and {} more", shown.join(", "), n - SHOWN),
    }
}

/// "a", "a and b", "a, b and c".
fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// How a finish or a list item is matched: by its number when it starts with
/// one, else by its words.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ItemKey {
    /// Digits joined by "-" ("4-1"), whatever digits and separators were typed.
    Number(String),
    /// The whole text, trimmed, its spaces joined.
    Text(String),
}

impl ItemKey {
    /// The number, or the words.
    pub fn as_str(&self) -> &str {
        match self {
            ItemKey::Number(s) | ItemKey::Text(s) => s,
        }
    }
}

/// What may close a number before its words: "4-1) بلاط", "4-1: بلاط".
const CLOSERS: [char; 6] = [')', ']', ':', ';', ',', '،'];

/// The key `item` is matched by: "٤-١ بلاط", "4.1 بلاط" and "4-1 بلاط" are
/// all number 4-1; "بلاط" is its words. `None` for an empty item.
///
/// The number is the item's first word. A word typed straight after it
/// still leaves a number when the number has a dash ("4-1بلاط"); a size
/// does not, with or without a space ("60x60 بلاط", "60 × 60 بلاط",
/// "1.20 م وزرة"), or two tiles of one width would be one item.
pub fn item_key(item: &str) -> Option<ItemKey> {
    let text = item.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return None;
    }
    let word = text.split(' ').next().unwrap_or_default();
    let lead: String = word
        .chars()
        .map(|c| match c {
            '.' | '/' | '–' | '—' => '-',
            c => ascii_digit(c).unwrap_or(c),
        })
        .take_while(|c| c.is_ascii_digit() || *c == '-')
        .collect();
    let number = lead.trim_end_matches('-');
    let well_formed = !number.is_empty()
        && number.split('-').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
    // Each character of the lead stands for one of the word's.
    let read = lead.chars().count();
    let dashed = word.chars().take(read).any(|c| matches!(c, '-' | '–' | '—'));
    let alone = match word.chars().nth(read) {
        // A bare number before "x 60" or "سم" is a size.
        None => dashed || !text.split(' ').nth(1).is_some_and(sizes),
        Some(next) => dashed && next.is_alphabetic() || CLOSERS.contains(&next),
    };
    Some(if well_formed && alone { ItemKey::Number(number.to_string()) } else { ItemKey::Text(text) })
}

/// Whether `word`, after a number, makes the number a size: a sign of
/// multiplying ("×", "*", "x", "x60") or a unit of length ("سم", "m").
fn sizes(word: &str) -> bool {
    let mut chars = word.chars();
    match chars.next() {
        Some('×' | '*') => true,
        Some('x' | 'X') => chars.next().is_none_or(|c| c.is_ascii_digit() || ascii_digit(c).is_some()),
        _ => matches!(word.to_lowercase().as_str(), "سم" | "مم" | "ملم" | "م" | "متر" | "cm" | "mm" | "m"),
    }
}

/// The words after an item's number: "بلاط تيرازو" for "4-1 بلاط تيرازو";
/// the whole item, trimmed, when it has no number.
pub fn item_label(item: &str) -> &str {
    let item = item.trim();
    match item_key(item) {
        Some(ItemKey::Number(_)) => item
            .trim_start_matches(|c: char| {
                c.is_ascii_digit() || ascii_digit(c).is_some() || matches!(c, '-' | '.' | '/' | '–' | '—')
            })
            // What closes the number or joins it to its words: "4-1) بلاط",
            // "4-1 - بلاط".
            .trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '–' | '—') || CLOSERS.contains(&c))
            .trim_end(),
        _ => item,
    }
}

/// The most characters of a description a pick writes.
const PICK_CHARS: usize = 40;

/// What a pick writes in a finish's field: the item's number, then the first
/// line of its description, cut after a word. The finish binds by the
/// number; the words are for the reader. Where the words would change how
/// the number reads (a bare "12" before a size), a dash keeps them apart.
pub fn pick_text(number: &str, text: &str) -> String {
    let (number, words) = (number.trim(), short_text(text, PICK_CHARS));
    let plain = format!("{number} {words}");
    if item_key(&plain) == item_key(number) { plain.trim_end().to_string() } else { format!("{number} - {words}") }
}

/// The first line of `text` as a pick writes it: up to a line break or a run
/// of three spaces, cut after a word to at most `max` characters.
pub fn short_text(text: &str, max: usize) -> String {
    let first = text.lines().next().unwrap_or("");
    let first = first.split("   ").next().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
    if first.chars().count() <= max {
        return first;
    }
    let mut out = String::new();
    for word in first.split(' ') {
        if out.chars().count() + usize::from(!out.is_empty()) + word.chars().count() > max {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    if out.is_empty() { first.chars().take(max).collect() } else { out }
}

/// An Arabic-Indic or Persian digit as its ASCII digit.
pub(crate) fn ascii_digit(c: char) -> Option<char> {
    match c {
        '\u{660}'..='\u{669}' => char::from_digit(c as u32 - 0x660, 10),
        '\u{6F0}'..='\u{6F9}' => char::from_digit(c as u32 - 0x6F0, 10),
        _ => None,
    }
}

/// What a unit measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UnitKind {
    /// Square metres: floors, ceilings, walls to a height.
    Area,
    /// Metres along the walls.
    Length,
    /// A count (عدد).
    Count,
    /// A lump sum (مقطوعية).
    Lump,
    /// Cubic metres.
    Volume,
    /// A unit the app doesn't know.
    Other,
}

impl UnitKind {
    /// The app measures this kind on rooms.
    pub fn measured(self) -> bool {
        matches!(self, UnitKind::Area | UnitKind::Length)
    }
}

/// What `unit` measures, however it is written: "م2", "م²", "متر مربع" and
/// "بالمتر المربع" are areas; "م.ط", "م/ط", "متر طولي" and "م" lengths;
/// "عدد" and "بالعدد" counts; "مقطوعية" and "مقطوعه" lump sums.
pub fn unit_kind(unit: &str) -> UnitKind {
    // A word as it is compared, without its article: "بالمتر" is "متر".
    let word = |word: &str| -> String {
        let folded: String = word
            .chars()
            .filter(|c| !matches!(c, '.' | '/' | '\u{640}'))
            .map(|c| match c {
                'أ' | 'إ' | 'آ' => 'ا',
                'ة' => 'ه',
                'ى' => 'ي',
                '²' => '2',
                '³' => '3',
                c => ascii_digit(c).unwrap_or(c),
            })
            .flat_map(char::to_lowercase)
            .collect();
        let bare = ["بال", "ال"].iter().find_map(|lead| folded.strip_prefix(lead).filter(|rest| !rest.is_empty()));
        bare.map(str::to_string).unwrap_or(folded)
    };
    let u: String = unit.split_whitespace().map(word).collect();
    match u.as_str() {
        "م2" | "مترمربع" | "ممربع" | "مترمسطح" | "متر2" | "m2" | "sqm" => UnitKind::Area,
        "مط" | "طم" | "مترطولي" | "مطولي" | "متر" | "م" | "lm" | "ml" | "m" | "rm" => {
            UnitKind::Length
        }
        "عدد" | "نمره" | "قطعه" | "حبه" | "no" | "nr" | "pcs" => UnitKind::Count,
        "مقطوعه" | "مقطوعيه" | "مقطوع" | "مبلغمقطوع" | "ls" | "lumpsum" => UnitKind::Lump,
        "م3" | "مترمكعب" | "متر3" | "m3" => UnitKind::Volume,
        _ => UnitKind::Other,
    }
}

/// `s` as searches compare it: without tatweel and diacritics, alef forms as
/// one, ى as ي, ة as ه, ؤ as و, ئ as ي, Arabic-Indic digits as ASCII, Latin
/// letters in lower case, spaces joined.
pub fn search_text(s: &str) -> String {
    let folded: String = s
        .chars()
        .filter(|&c| !matches!(c, '\u{640}' | '\u{64B}'..='\u{65F}' | '\u{670}'))
        .map(|c| match c {
            'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
            'ى' => 'ي',
            'ة' => 'ه',
            'ؤ' => 'و',
            'ئ' => 'ي',
            c => ascii_digit(c).unwrap_or(c),
        })
        .flat_map(char::to_lowercase)
        .collect();
    folded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A finish's label agrees with its item unless none of its words of three
/// letters or more (a leading ال dropped) is in the item's description or its
/// section's title: a list renumbered under the finishes. An empty label
/// always agrees.
pub fn label_agrees(item_text: &str, section_title: &str, label: &str) -> bool {
    let words = |s: &str| -> Vec<String> {
        search_text(s)
            .split(|c: char| !c.is_alphanumeric())
            .map(|w| w.strip_prefix("ال").filter(|r| r.chars().count() >= 3).unwrap_or(w).to_string())
            .filter(|w| w.chars().count() >= 3 && !w.chars().all(|c| c.is_ascii_digit()))
            .collect()
    };
    let label = words(label);
    if label.is_empty() {
        return true;
    }
    let against = format!("{} {}", search_text(item_text), search_text(section_title));
    label.iter().any(|w| against.contains(w.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(s: &str) -> Option<ItemKey> {
        Some(ItemKey::Number(s.into()))
    }

    #[test]
    fn item_keys_read_arabic_digits_dots_and_dashes() {
        for item in ["4-1 بلاط", "٤-١ بلاط", "4.1 بلاط", "4/1 بلاط", "۴–۱ بلاط", "4-1بلاط", " 4-1. بلاط ", "4-1"]
        {
            assert_eq!(item_key(item), number("4-1"), "{item}");
        }
        assert_eq!(item_key("7-1-1 باب"), number("7-1-1"));
        assert_eq!(item_key("11 سجاد"), number("11"));
        assert_eq!(item_key("بلاط  تيرازو "), Some(ItemKey::Text("بلاط تيرازو".into())));
        for text in ["- بند", "4--1 بلاط", "-4 بلاط"] {
            assert!(matches!(item_key(text), Some(ItemKey::Text(_))), "{text}");
        }
        assert_eq!(item_key("  "), None);
        // A size is not a number: tiles of two sizes are two items.
        for text in ["60x60 بلاط", "60×60 بلاط", "60*60 بلاط", "60x120 بلاط", "1.20م وزرة", "30سم بلاط", "4.1بلاط"]
        {
            assert_eq!(item_key(text), Some(ItemKey::Text(text.into())), "{text}");
        }
        assert_eq!(item_label("60x60 بلاط"), "60x60 بلاط");
        // Nor is it one with spaces in it, or with its unit a word apart.
        for text in [
            "60 x 60 بلاط",
            "60 × 60 بلاط",
            "60 ×60 بلاط",
            "60 X60 Tiles",
            "60 x٦٠ بلاط",
            "60 * 60 بلاط",
            "٦٠ × ٦٠ بلاط",
            "30 سم بلاط",
            "1.20 م وزرة",
            "10 CM Skirting",
        ] {
            assert_eq!(item_key(text), Some(ItemKey::Text(text.into())), "{text}");
            assert_eq!(item_label(text), text);
        }
        // A number typed with a dash is an item's, whatever follows, and a
        // word that only starts like a sign is a word.
        for (item, key) in [("4-1 م وزرة", "4-1"), ("4-1 x 2 بلاط", "4-1"), ("11 XPS عزل", "11")] {
            assert_eq!(item_key(item), number(key), "{item}");
        }
        assert_eq!(item_key("4-1×2 بلاط"), Some(ItemKey::Text("4-1×2 بلاط".into())));
        // A number closed before its words, or with them typed straight on.
        for (item, key) in [("4–1Carpet", "4-1"), ("4-1) بلاط", "4-1"), ("4-1: بلاط", "4-1"), ("11، سجاد", "11")]
        {
            assert_eq!(item_key(item), number(key), "{item}");
        }
        assert_eq!((item_label("4-1) بلاط"), item_label("11: سجاد")), ("بلاط", "سجاد"));
    }

    #[test]
    fn labels_are_the_words_after_the_number() {
        assert_eq!(item_label("4-1 بلاط تيرازو"), "بلاط تيرازو");
        assert_eq!(item_label(" ٤-١. بلاط "), "بلاط");
        assert_eq!(item_label("4-1بلاط"), "بلاط");
        assert_eq!(item_label("4-1"), "");
        assert_eq!(item_label(" وزرة رخام "), "وزرة رخام");
        // A dash or a colon between the number and its words is neither's.
        for item in ["4-1 - بلاط تيرازو", "4-1 – بلاط تيرازو", "4-1 : بلاط تيرازو", "4-1- بلاط تيرازو", "4-1)  بلاط تيرازو"]
        {
            assert_eq!(item_label(item), "بلاط تيرازو", "{item}");
        }
    }

    #[test]
    fn short_texts_end_at_the_first_line_and_a_word() {
        assert_eq!(short_text("توريد وتركيب بلاط\nمقاس 40", 40), "توريد وتركيب بلاط");
        assert_eq!(short_text("بلاط تيرازو   حسب المواصفات", 40), "بلاط تيرازو");
        assert_eq!(short_text("one two three", 9), "one two");
        assert_eq!(short_text("abcdefghij", 4), "abcd");
    }

    #[test]
    fn sections_are_found_for_rows_and_numbers() {
        let list = ItemList {
            rows: vec![
                BillRow::Clause { number: "-".into(), text: "عام".into() },
                BillRow::Section { number: "4".into(), title: "أعمال تبليط الأرضيات".into() },
                BillRow::Item { number: "4-1".into(), text: "بلاط".into(), unit: "م2".into(), price: None },
                BillRow::Section { number: "١٠".into(), title: "الوزرات".into() },
            ],
            ..ItemList::default()
        };
        assert_eq!(list.section_title(0), "");
        assert_eq!(list.section_title(2), "أعمال تبليط الأرضيات");
        assert_eq!(list.section_for("4-9"), Some(1));
        assert_eq!(list.section_for("10-5"), Some(3));
        assert_eq!(list.section_for("7-1"), None);
    }

    #[test]
    fn picks_are_the_measurable_items_that_match_every_word() {
        let section = |number: &str, title: &str| BillRow::Section { number: number.into(), title: title.into() };
        let item = |number: &str, text: &str, unit: &str| BillRow::Item {
            number: number.into(),
            text: text.into(),
            unit: unit.into(),
            price: None,
        };
        let list = ItemList {
            rows: vec![
                item("1", "تجهيز الموقع", "مقطوعية"),
                section("4", "أعمال تبليط الأرضيات"),
                item("4-1", "بلاط تيرازو 30×30", "م2"),
                item("4-2", "بلاط بورسلان", "م2"),
                item("4-10", "وزرة رخام", "م.ط"),
                section("7", "أعمال الأبواب"),
                item("7-1", "باب خشب", "عدد"),
                section("14", "أعمال الدهانات"),
                item("14-1", "دهان بلاستيك للأسقف", "م2"),
                item("٤٠", "سجاد", "M2"),
            ],
            ..ItemList::default()
        };
        // No words: every item the app can measure, in the list's order.
        assert_eq!(list.picks(""), [2, 3, 4, 8, 9]);
        assert_eq!(list.picks("  "), [2, 3, 4, 8, 9]);
        // A number, however typed: those that start with it first.
        assert_eq!(list.picks("4-1"), [2, 4, 8]);
        assert_eq!(list.picks("4.1"), [2, 4, 8]);
        assert_eq!(list.picks("٤-١"), [2, 4, 8]);
        assert_eq!(list.picks("4"), [2, 3, 4, 9, 8]);
        assert_eq!(list.picks("4-"), [2, 3, 4, 8]);
        assert_eq!(list.picks("14"), [8]);
        // Words, folded as searches fold them, in the description or the
        // section's title; every one must be there.
        assert_eq!(list.picks("بلاط"), [2, 3]);
        assert_eq!(list.picks("بلاط 30"), [2]);
        assert_eq!(list.picks("الارضيات"), [2, 3, 4]);
        assert_eq!(list.picks("أسقف"), [8]);
        assert_eq!(list.picks("4 بلاط"), [2, 3]);
        assert_eq!(list.picks("بلاط خشب"), Vec::<usize>::new());
        // Items the app can't measure are never offered.
        assert_eq!(list.picks("باب"), Vec::<usize>::new());
        assert_eq!(list.picks("تجهيز"), Vec::<usize>::new());
        // Sections.
        assert_eq!([0, 2, 5, 6, 9].map(|row| list.section_row(row)), [None, Some(1), Some(5), Some(5), Some(7)]);
        assert_eq!(list.section_row(99), None);
    }

    #[test]
    fn a_pick_writes_the_number_and_the_start_of_the_description() {
        assert_eq!(pick_text("4-1", "بلاط تيرازو 30×30"), "4-1 بلاط تيرازو 30×30");
        assert_eq!(pick_text(" 4-1 ", "بلاط تيرازو\nالسعر يشمل الجلي"), "4-1 بلاط تيرازو");
        assert_eq!(pick_text("4-1", ""), "4-1");
        let long = "توريد وتركيب أسقف من ألواح الجبس المقاومة للرطوبة مقاس 240";
        assert_eq!(pick_text("3-2", long), "3-2 توريد وتركيب أسقف من ألواح الجبس");
        // The number stays the number whatever follows it.
        for (number, text) in [("12", "سجاد مساجد"), ("12", "60 x 60 بلاط"), ("12", "سم 2 لباد"), ("4-1", "x بلاط")]
        {
            let written = pick_text(number, text);
            assert_eq!(item_key(&written), item_key(number), "{written}");
        }
        assert_eq!(pick_text("12", "× 60 بلاط"), "12 - × 60 بلاط");
    }

    #[test]
    fn unit_kinds_cover_every_office_spelling() {
        for (unit, kind) in [
            ("م2", UnitKind::Area),
            ("م²", UnitKind::Area),
            ("متر مربع", UnitKind::Area),
            ("M2", UnitKind::Area),
            ("م.ط", UnitKind::Length),
            ("م . ط ", UnitKind::Length),
            ("متر طولي", UnitKind::Length),
            ("متر", UnitKind::Length),
            ("م", UnitKind::Length),
            ("عدد", UnitKind::Count),
            ("بالعدد", UnitKind::Count),
            ("مقطوعة", UnitKind::Lump),
            ("مقطوعه", UnitKind::Lump),
            ("مقطوعية ", UnitKind::Lump),
            ("بالمقطوعية", UnitKind::Lump),
            ("م3", UnitKind::Volume),
            ("طن", UnitKind::Other),
            ("", UnitKind::Other),
            // Spelled out, each word with its article or without.
            ("بالمتر المربع", UnitKind::Area),
            ("المتر المربع", UnitKind::Area),
            ("متر2", UnitKind::Area),
            ("م/ط", UnitKind::Length),
            ("ط.م", UnitKind::Length),
            ("متر طولى", UnitKind::Length),
            ("بالمتر الطولي", UnitKind::Length),
            ("ML", UnitKind::Length),
            ("حبة", UnitKind::Count),
            ("مبلغ مقطوع", UnitKind::Lump),
            ("Lump Sum", UnitKind::Lump),
            ("المتر المكعب", UnitKind::Volume),
            ("م³", UnitKind::Volume),
            ("متر3", UnitKind::Volume),
            // A tatweel stretches a word and changes nothing.
            ("عـــدد", UnitKind::Count),
            ("مـ2", UnitKind::Area),
            // An article alone is no unit.
            ("ال", UnitKind::Other),
            ("بال", UnitKind::Other),
        ] {
            assert_eq!(unit_kind(unit), kind, "{unit:?}");
        }
        assert!(UnitKind::Area.measured() && UnitKind::Length.measured() && !UnitKind::Count.measured());
    }

    #[test]
    fn search_text_drops_diacritics_and_alef_forms() {
        assert_eq!(search_text("أرضيَّات  الـمبنى"), search_text("ارضيات المبني"));
        assert_eq!(search_text("إنارة"), "اناره");
        assert_eq!(search_text("٤-١ Tiles"), "4-1 tiles");
    }

    #[test]
    fn labels_agree_unless_no_word_matches() {
        let item = "توريد وتركيب بلاط تيرازو مقاس 40×40 سم";
        let section = "أعمال تبليط الأرضيات";
        assert!(label_agrees(item, section, "بلاط تيرازو"));
        assert!(label_agrees(item, section, "البلاط"));
        assert!(label_agrees(item, section, "تبليط"));
        assert!(label_agrees(item, section, ""));
        assert!(label_agrees(item, section, "4-1"));
        assert!(!label_agrees(item, section, "دهان بلاستيك"));
    }
}
