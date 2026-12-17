//! Export to Excel… (docs/DESIGN.md §5.2f, §8): before the save dialog, the
//! floor the bill is for and what to check about it. A checklist, not an
//! error: exporting with things to check is the engineer's choice. Only
//! room numbers found twice make Cancel the default, since a total counted
//! twice leaves the app unnoticed.

use std::path::{Path, PathBuf};

use etk_rooms::Found;
use etk_rooms::bill::Carried;
use etk_rooms::boq::{Binding, Setup, TakeOff};
use etk_rooms::previous::Kept;
use etk_rooms::repeats::{Repeat, repeats_text};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, InteractiveElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window, div, prelude::FluentBuilder as _,
};

use crate::actions::ImportItemList;
use crate::format::{count, ltr, number, plural};

/// The most lines the dialog lists; the rest are counted.
const MOST_LINES: usize = 8;
/// The most rooms a line names.
const MOST_NAMES: usize = 5;

/// The most copies of replaced files kept.
const MOST_BACKUPS: usize = 50;
/// The most replaced quantities and unmatched rows a notification names.
const MOST_NAMED: usize = 3;

/// How a line of the checklist reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    /// Something to look at before the bill is handed in.
    Check,
    /// Something to know.
    Note,
    /// Nothing to look at.
    Good,
}

/// One line of the checklist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub tone: Tone,
    pub text: String,
}

fn line(tone: Tone, text: String) -> Line {
    Line { tone, text }
}

/// Room numbers found more than once: rooms may be counted twice.
pub(crate) fn repeats_line(repeated: &[Repeat]) -> Option<Line> {
    (!repeated.is_empty()).then(|| {
        let text =
            format!("{}: another copy of this floor was in view. Rooms may be counted twice.", repeats_text(repeated));
        line(Tone::Check, text)
    })
}

/// What to look at before a bill of these rooms leaves the app: what the
/// bill's own notes say, in the order they matter.
pub(crate) fn checklist(found: &Found, repeated: &[Repeat], setup: &Setup, take: &TakeOff) -> Vec<Line> {
    let list = setup.item_list.as_deref();
    let mut lines: Vec<Line> = repeats_line(repeated).into_iter().collect();
    if !take.untyped.is_empty() {
        // The rooms named and the rest add up to the count: a number two
        // rooms share is named once and stands for both.
        let (names, more) = take.untyped_named(found, MOST_NAMES);
        let mut named = names.join(", ");
        if more > 0 {
            named.push_str(&format!(" and {} more", count(more)));
        }
        let n = take.untyped.len();
        let verb = if n == 1 { "counts" } else { "count" };
        let rooms = plural(n, "room", "rooms");
        lines.push(line(Tone::Check, format!("{rooms} without a type {verb} towards no item: {named}.")));
    }
    if !found.untagged.is_empty() {
        let area: f64 = found.untagged.iter().map(|s| s.area_m2).sum();
        let n = found.untagged.len();
        let verb = if n == 1 { "counts" } else { "count" };
        let spaces = plural(n, "space", "spaces");
        let text = format!("{spaces} without a room tag ({} m²) {verb} towards no item.", number(area, 2));
        lines.push(line(Tone::Check, text));
    }
    match found.open_tags.len() {
        0 => {}
        1 => lines.push(line(Tone::Check, "1 room tag wasn't measured.".into())),
        n => lines.push(line(Tone::Check, format!("{} room tags weren't measured.", count(n)))),
    }
    lines.extend(take.checks(list).iter().map(|check| line(Tone::Check, check.text(take, list))));
    let clear = lines.is_empty();
    match list {
        Some(list) => {
            if clear {
                lines.push(line(Tone::Good, "Every room has a type and every item is in the list.".into()));
            }
            let items = list.counts()[3];
            let measured = take.lines.iter().filter(|l| matches!(l.binding, Binding::Bound { .. })).count();
            let left = items.saturating_sub(measured);
            if left > 0 {
                let text = format!(
                    "{} of the list's {} {} no measured quantity; type {} in Excel.",
                    count(left),
                    plural(items, "item", "items"),
                    if left == 1 { "has" } else { "have" },
                    if left == 1 { "its" } else { "theirs" },
                );
                lines.push(line(Tone::Note, text));
            }
        }
        None => {
            if clear {
                lines.push(line(Tone::Good, "Every room has a type.".into()));
            }
            lines.push(line(Tone::Note, "No item list: the bill lists only the measured items.".into()));
        }
    }
    lines
}

/// The lines the dialog shows, and what it says of the rest.
pub(crate) fn shown(lines: &[Line]) -> (&[Line], Option<String>) {
    let more = lines.len().saturating_sub(MOST_LINES);
    let rest = (more > 0).then(|| format!("and {} more (listed in the bill's notes)", count(more)));
    (&lines[..lines.len() - more], rest)
}

/// What an export did about the file it replaced.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Replaced {
    /// What the new bill kept of what was typed in the old one.
    pub carried: Carried,
    /// How much of the old bill could be kept; `None` when there was no
    /// file, or it wasn't one of the app's bills.
    pub kept: Option<Kept>,
    /// The copy made of the old file.
    pub backup: Option<PathBuf>,
    /// For a new file: the name of the drawing's last bill, which what was
    /// typed came from instead.
    pub last: Option<String>,
    /// Why the file replaced couldn't be read: nothing typed in it was kept.
    pub unreadable: Option<String>,
}

/// Why an export wrote nothing: the file it would replace couldn't be
/// copied first.
#[derive(Debug)]
pub(crate) struct NoBackup(pub String);

impl std::fmt::Display for NoBackup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the old file couldn't be backed up ({})", self.0)
    }
}

impl std::error::Error for NoBackup {}

/// Copy `file`, which an export is about to replace, into `dir` as "<name>
/// <stamp>.xlsx" (`stamp` is the local time, "2026-12-11 143005"), and keep
/// the newest copies only.
pub(crate) fn back_up(file: &Path, dir: &Path, stamp: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let part = |part: Option<&std::ffi::OsStr>| part.map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let (stem, extension) = (part(file.file_stem()), part(file.extension()));
    let mut copy = dir.join(format!("{stem} {stamp}.{extension}"));
    // Two exports within one second: both old files are kept.
    let mut n = 2;
    while copy.exists() {
        copy = dir.join(format!("{stem} {stamp} ({n}).{extension}"));
        n += 1;
    }
    std::fs::copy(file, &copy)?;
    prune(dir);
    Ok(copy)
}

/// The time in a copy's name. Copies are told apart by it, not by the
/// file's own time, which Windows copies from the original.
fn stamp_of(name: &str) -> Option<&str> {
    let shape = b"dddd-dd-dd dddddd";
    let fits =
        |window: &[u8]| window.iter().zip(shape).all(|(c, s)| if *s == b'd' { c.is_ascii_digit() } else { c == s });
    let bytes = name.as_bytes();
    let at = (0..=bytes.len().checked_sub(shape.len())?).rev().find(|&i| fits(&bytes[i..i + shape.len()]))?;
    name.get(at..at + shape.len())
}

/// Remove all but the newest copies in `dir`. Files that are no copies of
/// the app's are left alone.
fn prune(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut copies: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            Some((format!("{} {name}", stamp_of(&name)?), entry.path()))
        })
        .collect();
    copies.sort();
    let extra = copies.len().saturating_sub(MOST_BACKUPS);
    for (_, old) in copies.into_iter().take(extra) {
        let _ = std::fs::remove_file(old);
    }
}

/// What the notification says under "Exported to …": what the new bill
/// kept of the old file, and what it didn't.
pub(crate) fn kept_lines(replaced: &Replaced) -> Vec<String> {
    let carried = &replaced.carried;
    let copy = if replaced.backup.is_some() { " A copy is in backups." } else { "" };
    let mut lines = Vec::new();
    // A new file starts from the drawing's last bill. That one is usually
    // another floor's, so what it has beyond prices is not missed.
    if let Some(last) = &replaced.last {
        let prices = plural(carried.prices, "price", "prices");
        let quantities = plural(carried.quantities, "typed quantity", "typed quantities");
        let took = match (carried.prices, carried.quantities) {
            (0, 0) => return lines,
            (_, 0) => prices,
            (0, _) => quantities,
            _ => format!("{prices} and {quantities}"),
        };
        lines.push(format!("Took {took} from {last}, this drawing's last bill."));
        return lines;
    }
    if let Some(why) = &replaced.unreadable {
        lines.push(format!("The old file couldn't be read: {why}. Nothing typed in it was kept.{copy}"));
        return lines;
    }
    match &replaced.kept {
        Some(Kept::Nothing { drawing }) => lines.push(format!(
            "The old file was exported from another drawing ({drawing}); nothing was kept from it.{copy}"
        )),
        Some(Kept::NotQuantities) => lines.push(format!(
            "The old file was for another part of the drawing, so its typed quantities weren't kept.{copy}"
        )),
        Some(Kept::All) | None => {}
    }
    let prices = plural(carried.prices, "price", "prices");
    let quantities = plural(carried.quantities, "typed quantity", "typed quantities");
    match (carried.prices, carried.quantities) {
        (0, 0) => {}
        (_, 0) => lines.push(format!("Kept {prices} from the old file.")),
        (0, _) => lines.push(format!("Kept {quantities} from the old file.")),
        _ => lines.push(format!("Kept {prices} and {quantities} from the old file.")),
    }
    for (item, typed) in carried.replaced.iter().take(MOST_NAMED) {
        lines.push(format!("{item} is measured now; its typed quantity ({typed}) was replaced."));
    }
    let more = carried.replaced.len().saturating_sub(MOST_NAMED);
    if more > 0 {
        let quantities = plural(more, "typed quantity was", "typed quantities were");
        lines.push(format!("{quantities} replaced the same way (listed in the bill's notes)."));
    }
    if !carried.unmatched.is_empty() {
        let n = carried.unmatched.len();
        let mut named = carried.unmatched.iter().take(MOST_NAMED).cloned().collect::<Vec<_>>().join(", ");
        if n > MOST_NAMED {
            named.push_str(&format!(" and {} more", count(n - MOST_NAMED)));
        }
        let (rows, verb, kept) = if n == 1 { ("row", "matches", "wasn't") } else { ("rows", "match", "weren't") };
        lines.push(format!(
            "{} {rows} with a typed price or quantity {verb} no row of the new bill and {kept} kept: {named}.{copy}",
            count(n)
        ));
    }
    lines
}

/// What the dialog asks and offers.
pub(crate) struct Ask {
    pub lines: Vec<Line>,
    /// Ask for the floor, starting from this name (the one this part of
    /// the drawing was last exported under, or none): the export is a bill.
    pub floor: Option<String>,
    /// Room numbers repeat: Cancel is the default, and the other button
    /// says "anyway".
    pub repeats: bool,
    /// There is no item list: offer to import one.
    pub import: bool,
}

/// The dialog "Export to Excel". `export` gets the floor's name as typed,
/// trimmed (empty for none), and goes on to the save dialog. Enter does
/// what the focused button does; in the floor's field it exports.
pub(crate) fn open_export_dialog(
    ask: Ask,
    export: impl Fn(String, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let floor = ask
        .floor
        .clone()
        .map(|name| cx.new(|cx| InputState::new(window, cx).placeholder("Optional").default_value(name)));
    let export = std::rc::Rc::new({
        let floor = floor.as_ref().map(|floor| floor.downgrade());
        move |window: &mut Window, cx: &mut App| {
            let name = floor.as_ref().and_then(|floor| floor.upgrade()).map(|floor| floor.read(cx).value().to_string());
            let name = name.unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
            export(name, window, cx);
        }
    });
    let [cancel, go, import] = [cx.focus_handle(), cx.focus_handle(), cx.focus_handle()];
    let first_frame = std::cell::Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        // On the first frame, as for the room tag's dialog (rooms.rs).
        if first_frame.replace(false) {
            match &floor {
                _ if ask.repeats => cancel.focus(window, cx),
                Some(floor) => floor.update(cx, |s, cx| s.focus(window, cx)),
                None => go.focus(window, cx),
            }
        }
        // Enter runs the dialog's OK before the focused button sees it, so
        // OK does what the focused button does.
        let ok = {
            let (export, cancel, import) = (export.clone(), cancel.clone(), import.clone());
            move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                if import.is_focused(window) {
                    // As its button does, which closes the dialog itself.
                    window.close_dialog(cx);
                    window.dispatch_action(Box::new(ImportItemList), cx);
                    return false;
                }
                if !cancel.is_focused(window) {
                    export(window, cx);
                }
                true
            }
        };
        let theme = cx.theme();
        let (muted, warning) = (theme.muted_foreground, theme.warning);
        let (lines, rest) = shown(&ask.lines);
        let checks = lines.iter().enumerate().map(|(i, line)| {
            // An icon and words, never colour alone.
            let (icon, color) = match line.tone {
                Tone::Check => (Lucide::TriangleAlert, warning),
                Tone::Note => (Lucide::Info, muted),
                Tone::Good => (Lucide::Check, muted),
            };
            h_flex()
                .id(("export-check", i))
                .test_support()
                .aria_label(SharedString::from(line.text.clone()))
                .items_start()
                .gap_2()
                .text_sm()
                .child(Icon::new(icon).small().flex_none().text_color(color))
                .child(div().flex_1().min_w_0().child(ltr(&line.text)))
        });
        let go_button = {
            let export = export.clone();
            let button = if ask.repeats {
                Button::new("export-anyway").label("Export anyway…")
            } else {
                Button::new("export-go").primary().label("Export…")
            };
            button.track_focus(&go).on_click(move |_, window, cx| {
                window.close_dialog(cx);
                export(window, cx);
            })
        };
        let cancel_button = Button::new("export-cancel")
            .label("Cancel")
            .when(ask.repeats, |button| button.primary())
            .track_focus(&cancel)
            .on_click(|_, window, cx| window.close_dialog(cx));
        dialog
            .title("Export to Excel")
            .on_ok(ok)
            .child(
                v_flex()
                    .gap_4()
                    .when_some(floor.as_ref(), |this, floor| {
                        this.child(
                            v_flex()
                                .gap_1()
                                .child(div().text_sm().child("Floor"))
                                .child(Input::new(floor).id("export-floor").aria_label("Floor"))
                                .child(
                                    div().text_sm().text_color(muted).child("Shown in the bill's header and file name"),
                                ),
                        )
                    })
                    .child(
                        v_flex()
                            .gap_2()
                            .children(checks)
                            .when_some(rest, |this, rest| {
                                this.child(
                                    div()
                                        .id("export-more")
                                        .test_support()
                                        .aria_label(SharedString::from(rest.clone()))
                                        .text_sm()
                                        .text_color(muted)
                                        .child(rest),
                                )
                            })
                            .when(ask.import, |this| {
                                this.child(
                                    h_flex().child(
                                        Button::new("export-import-list")
                                            .small()
                                            .label("Import item list…")
                                            .track_focus(&import)
                                            .on_click(|_, window, cx| {
                                                window.close_dialog(cx);
                                                window.dispatch_action(Box::new(ImportItemList), cx);
                                            }),
                                    ),
                                )
                            }),
                    ),
            )
            .footer(h_flex().w_full().justify_end().gap_2().child(cancel_button).child(go_button))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use etk_rooms::boq::{Finish, Measure, RoomType, take_off};
    use etk_rooms::items::{BillRow, ItemList};
    use etk_rooms::{Room, Space};
    use std::sync::Arc;

    fn room(number: &str, name: &str) -> Room {
        Room { number: number.into(), name: name.into(), area_m2: 10.0, wall_m: 12.0, ..Room::default() }
    }

    fn setup(items: &[&str], list: bool) -> Setup {
        let finishes = items.iter().map(|item| Finish { item: item.to_string(), measure: Measure::Floor }).collect();
        let mut setup = Setup { types: vec![RoomType { name: "Office".into(), finishes }], ..Setup::default() };
        setup.assign.insert("G-1".into(), "Office".into());
        let item = |number: &str, text: &str| BillRow::Item {
            number: number.into(),
            text: text.into(),
            unit: "م2".into(),
            price: None,
        };
        let rows = vec![
            BillRow::Section { number: "4".into(), title: "Floors".into() },
            item("4-1", "Tiles"),
            item("4-2", "Carpet"),
            item("4-3", "Marble"),
        ];
        setup.item_list = list.then(|| Arc::new(ItemList { rows, ..ItemList::default() }));
        setup
    }

    fn texts(lines: &[Line]) -> Vec<(Tone, &str)> {
        lines.iter().map(|l| (l.tone, l.text.as_str())).collect()
    }

    #[test]
    fn a_bill_with_nothing_to_check_says_so() {
        let found = Found { rooms: vec![room("G-1", "Office")], ..Found::default() };
        let with_list = setup(&["4-1 Tiles"], true);
        let take = take_off(&found, &with_list);
        assert_eq!(
            texts(&checklist(&found, &[], &with_list, &take)),
            [
                (Tone::Good, "Every room has a type and every item is in the list."),
                (Tone::Note, "2 of the list's 3 items have no measured quantity; type theirs in Excel."),
            ]
        );
        let without = setup(&["4-1 Tiles"], false);
        let take = take_off(&found, &without);
        assert_eq!(
            texts(&checklist(&found, &[], &without, &take)),
            [
                (Tone::Good, "Every room has a type."),
                (Tone::Note, "No item list: the bill lists only the measured items."),
            ]
        );
        // Every item measured: nothing more to say.
        let all = setup(&["4-1", "4-2", "4-3"], true);
        let take = take_off(&found, &all);
        assert_eq!(texts(&checklist(&found, &[], &all, &take)).len(), 1);
    }

    #[test]
    fn what_counts_nowhere_is_listed_before_the_items_checks() {
        let mut found = Found {
            rooms: vec![room("G-1", "Office"), room("G-2", "Store"), room("", "Shaft")],
            untagged: vec![
                Space { outline: vec![], area_m2: 2.5, islands: vec![] },
                Space { outline: vec![], area_m2: 1.25, islands: vec![] },
            ],
            open_tags: vec![0],
            ..Found::default()
        };
        let setup = setup(&["4-1 Tiles", "4-9 Vinyl"], true);
        let take = take_off(&found, &setup);
        let repeated = [Repeat { number: "G-1".into(), times: 2 }];
        assert_eq!(
            texts(&checklist(&found, &repeated, &setup, &take)),
            [
                (Tone::Check, "G-1 appears twice: another copy of this floor was in view. Rooms may be counted twice."),
                (Tone::Check, "2 rooms without a type count towards no item: G-2, Shaft."),
                (Tone::Check, "2 spaces without a room tag (3.75 m²) count towards no item."),
                (Tone::Check, "1 room tag wasn't measured."),
                (Tone::Check, "4-9 is not in the item list. It goes at the end of section 4."),
                (Tone::Note, "2 of the list's 3 items have no measured quantity; type theirs in Excel."),
            ]
        );
        // One of each reads in the singular, and long lists of rooms are cut.
        found.untagged.truncate(1);
        found.rooms = (1..=8).map(|i| room(&format!("G-{i}"), "Room")).collect();
        let take = take_off(&found, &setup);
        let lines = checklist(&found, &[], &setup, &take);
        assert_eq!(lines[0].text, "7 rooms without a type count towards no item: G-2, G-3, G-4, G-5, G-6 and 2 more.");
        assert_eq!(lines[1].text, "1 space without a room tag (2.50 m²) counts towards no item.");
        found.rooms.truncate(2);
        let take = take_off(&found, &setup);
        assert_eq!(checklist(&found, &[], &setup, &take)[0].text, "1 room without a type counts towards no item: G-2.");
        // In the order of their numbers, however they were found; a number
        // on two rooms is named once, and the rest still add up.
        found.rooms = ["G-12", "G-9", "G-9", "G-3", "G-10", "G-7", "G-5", "G-4"].map(|n| room(n, "Room")).to_vec();
        let take = take_off(&found, &setup);
        let lines = checklist(&found, &[], &setup, &take);
        assert_eq!(lines[0].text, "8 rooms without a type count towards no item: G-3, G-4, G-5, G-7, G-9 and 2 more.");
    }

    #[test]
    fn replaced_files_are_copied_first_and_old_copies_go() {
        let dir = std::env::temp_dir().join(format!("etk-export-backups-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (file, backups) = (dir.join("D01 quantities.xlsx"), dir.join("backups"));
        std::fs::write(&file, "priced").unwrap();
        let copy = back_up(&file, &backups, "2026-12-11 143005").unwrap();
        assert_eq!(copy, backups.join("D01 quantities 2026-12-11 143005.xlsx"));
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "priced");
        // The same second again: another copy, not the first written over.
        std::fs::write(&file, "priced again").unwrap();
        let second = back_up(&file, &backups, "2026-12-11 143005").unwrap();
        assert_eq!(second, backups.join("D01 quantities 2026-12-11 143005 (2).xlsx"));
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "priced");
        // The 50 newest stay, whatever drawing they are of; other files in
        // the folder are not the app's to remove.
        std::fs::write(backups.join("notes.txt"), "mine").unwrap();
        for minute in 10..70 {
            back_up(&file, &backups, &format!("2026-12-12 09{minute}00")).unwrap();
        }
        let mut names: Vec<String> = std::fs::read_dir(&backups)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        assert_eq!(names.len(), 51);
        assert_eq!(names[0], "D01 quantities 2026-12-12 092000.xlsx", "the oldest ten and the day before went");
        assert_eq!(names[50], "notes.txt");
        // A folder that can't be made says so.
        assert!(back_up(&file, &file.join("backups"), "2026-12-12 100000").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(stamp_of("D01 2026-12-11 143005 (2).xlsx"), Some("2026-12-11 143005"));
        assert_eq!(stamp_of("الأرضي 2026-12-11 143005.xlsx"), Some("2026-12-11 143005"));
        assert_eq!(stamp_of("D01 quantities.xlsx"), None);
        assert_eq!(stamp_of("x"), None);
    }

    #[test]
    fn an_export_says_what_it_kept_of_the_old_file() {
        let none = Replaced::default();
        assert_eq!(kept_lines(&none), [""; 0]);
        let carried = Carried { prices: 61, quantities: 22, ..Carried::default() };
        let all = Replaced { carried, kept: Some(Kept::All), backup: Some("copy.xlsx".into()), ..Replaced::default() };
        assert_eq!(kept_lines(&all), ["Kept 61 prices and 22 typed quantities from the old file."]);
        let one = Replaced { carried: Carried { prices: 1, ..Carried::default() }, ..all.clone() };
        assert_eq!(kept_lines(&one), ["Kept 1 price from the old file."]);
        let one = Replaced { carried: Carried { quantities: 1, ..Carried::default() }, ..all.clone() };
        assert_eq!(kept_lines(&one), ["Kept 1 typed quantity from the old file."]);
        // What wasn't kept is said, with where the old file is.
        let other = Replaced { kept: Some(Kept::Nothing { drawing: "D02.dwg".into() }), ..all.clone() };
        assert_eq!(
            kept_lines(&Replaced { carried: Carried::default(), ..other })[0],
            "The old file was exported from another drawing (D02.dwg); nothing was kept from it. A copy is in backups."
        );
        let part = Replaced {
            carried: Carried { prices: 3, ..Carried::default() },
            kept: Some(Kept::NotQuantities),
            ..Replaced::default()
        };
        assert_eq!(
            kept_lines(&part),
            [
                "The old file was for another part of the drawing, so its typed quantities weren't kept.",
                "Kept 3 prices from the old file."
            ]
        );
        let replaced: Vec<(String, String)> = (1..=5).map(|i| (format!("4-{i}"), "416".to_string())).collect();
        let unmatched = ["9-6", "4-11", "وزرة", "8-1"].map(String::from).to_vec();
        let mixed = Replaced { carried: Carried { prices: 2, quantities: 0, replaced, unmatched }, ..all.clone() };
        assert_eq!(
            kept_lines(&mixed),
            [
                "Kept 2 prices from the old file.",
                "4-1 is measured now; its typed quantity (416) was replaced.",
                "4-2 is measured now; its typed quantity (416) was replaced.",
                "4-3 is measured now; its typed quantity (416) was replaced.",
                "2 typed quantities were replaced the same way (listed in the bill's notes).",
                "4 rows with a typed price or quantity match no row of the new bill and weren't kept: 9-6, 4-11, وزرة and 1 more. A copy is in backups.",
            ]
        );
        let single = Carried {
            unmatched: vec!["9-6".into()],
            replaced: mixed.carried.replaced[..4].to_vec(),
            ..Carried::default()
        };
        let lines = kept_lines(&Replaced { carried: single, kept: Some(Kept::All), ..Replaced::default() });
        // A new file that started from the drawing's last bill says only
        // what it took: that bill is another floor's.
        let unmatched = vec!["9-6".to_string()];
        let from_last = Replaced {
            carried: Carried { prices: 61, unmatched, ..Carried::default() },
            kept: Some(Kept::NotQuantities),
            last: Some("D01 quantities Ground.xlsx".into()),
            ..Replaced::default()
        };
        assert_eq!(
            kept_lines(&from_last),
            ["Took 61 prices from D01 quantities Ground.xlsx, this drawing's last bill."]
        );
        assert_eq!(kept_lines(&Replaced { carried: Carried::default(), ..from_last }), [""; 0]);
        // An old file that couldn't be read: nothing of it was kept.
        let locked = Replaced {
            unreadable: Some("it is protected with a password".into()),
            backup: Some("copy.xlsx".into()),
            ..Replaced::default()
        };
        assert_eq!(
            kept_lines(&locked),
            [
                "The old file couldn't be read: it is protected with a password. Nothing typed in it was kept. A copy is in backups."
            ]
        );
        assert_eq!(lines[3], "1 typed quantity was replaced the same way (listed in the bill's notes).");
        assert_eq!(
            lines[4],
            "1 row with a typed price or quantity matches no row of the new bill and wasn't kept: 9-6."
        );
    }

    #[test]
    fn the_dialog_lists_eight_lines_and_counts_the_rest() {
        let lines: Vec<Line> = (0..11).map(|i| line(Tone::Check, format!("Line {i}"))).collect();
        let (first, rest) = shown(&lines);
        assert_eq!(first.len(), 8);
        assert_eq!(rest.as_deref(), Some("and 3 more (listed in the bill's notes)"));
        let (first, rest) = shown(&lines[..8]);
        assert_eq!((first.len(), rest), (8, None));
    }
}
