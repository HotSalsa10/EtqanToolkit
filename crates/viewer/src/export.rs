//! Export to Excel… (docs/DESIGN.md §5.2f, §8): before the save dialog, the
//! floor the bill is for and what to check about it. A checklist, not an
//! error: exporting with things to check is the engineer's choice. Only
//! room numbers found twice make Cancel the default, since a total counted
//! twice leaves the app unnoticed.

use etk_rooms::Found;
use etk_rooms::boq::{Binding, Setup, TakeOff};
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
        let names = take.untyped_rooms(found);
        let more = names.len().saturating_sub(MOST_NAMES);
        let mut named = names.iter().take(MOST_NAMES).cloned().collect::<Vec<_>>().join(", ");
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

/// What the dialog asks and offers.
pub(crate) struct Ask {
    pub lines: Vec<Line>,
    /// Ask for the floor: the export is a bill.
    pub floor: bool,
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
    let floor = ask.floor.then(|| cx.new(|cx| InputState::new(window, cx).placeholder("Optional")));
    let export = std::rc::Rc::new({
        let floor = floor.as_ref().map(|floor| floor.downgrade());
        move |window: &mut Window, cx: &mut App| {
            let name = floor.as_ref().and_then(|floor| floor.upgrade()).map(|floor| floor.read(cx).value().to_string());
            let name = name.unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
            export(name, window, cx);
        }
    });
    let [cancel, go] = [cx.focus_handle(), cx.focus_handle()];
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
            let (export, cancel) = (export.clone(), cancel.clone());
            move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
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
                                this.child(h_flex().child(
                                    Button::new("export-import-list").small().label("Import item list…").on_click(
                                        |_, window, cx| {
                                            window.close_dialog(cx);
                                            window.dispatch_action(Box::new(ImportItemList), cx);
                                        },
                                    ),
                                ))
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
            untagged: vec![Space { outline: vec![], area_m2: 2.5 }, Space { outline: vec![], area_m2: 1.25 }],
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
