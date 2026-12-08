//! The room setup as a file (DESIGN §5.2c): where it goes by default,
//! whether it was made on the open drawing, and the choice when it wasn't.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::{
    ActiveTheme as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
};
use gpui_kit::{App, ParentElement as _, SharedString, Styled as _, Window, div, px};

/// What to take from a setup made on another drawing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Take {
    /// The whole setup, as for a revised copy of the same plan.
    Everything,
    /// Its room types, added to the drawing's own.
    RoomTypes,
}

/// Where a room setup goes by default: beside the drawing, as "<drawing>
/// room setup.json".
pub(crate) fn setup_name(drawing: &Path) -> (PathBuf, String) {
    crate::rooms::beside(drawing, "room setup.json")
}

/// Whether a setup made on `made_on` belongs to the drawing `open`. Names
/// are compared as Windows does, ignoring case; a file that doesn't say
/// where it was made belongs anywhere.
pub(crate) fn made_here(made_on: Option<&str>, open: &str) -> bool {
    made_on.is_none_or(|m| m.to_lowercase() == open.to_lowercase())
}

/// "Room setup from another drawing": take everything, the room types only
/// (the default: Enter), or nothing (Cancel, Esc).
pub(crate) fn ask_what_to_take(
    file: SharedString,
    made_on: String,
    take: impl Fn(Take, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let take = Rc::new(take);
    let [cancel, everything, types_only] = [cx.focus_handle(), cx.focus_handle(), cx.focus_handle()];
    let first_frame = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        // On the first frame, as for the About dialog (help.rs).
        if first_frame.replace(false) {
            types_only.focus(window, cx);
        }
        let choose = |what: Take| {
            let take = take.clone();
            move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                window.close_dialog(cx);
                take(what, window, cx);
            }
        };
        // Enter runs the dialog's OK before the focused button sees it, so
        // OK does what the focused button does.
        let ok = {
            let (take, cancel, everything) = (take.clone(), cancel.clone(), everything.clone());
            move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                if !cancel.is_focused(window) {
                    take(if everything.is_focused(window) { Take::Everything } else { Take::RoomTypes }, window, cx);
                }
                true
            }
        };
        dialog
            .w(px(440.))
            .title("Room setup from another drawing")
            .on_ok(ok)
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(format!(
                "{file} was made on {made_on}. Its boundaries and room tags are placed for that drawing, \
                 and its rooms get their types by number, or by name where they have none."
            )))
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("setup-cancel")
                            .label("Cancel")
                            .track_focus(&cancel)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("setup-everything")
                            .label("Everything")
                            .track_focus(&everything)
                            .on_click(choose(Take::Everything)),
                    )
                    .child(
                        Button::new("setup-types-only")
                            .primary()
                            .label("Room types only")
                            .track_focus(&types_only)
                            .on_click(choose(Take::RoomTypes)),
                    ),
            )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setup_is_saved_beside_its_drawing() {
        let dir = std::env::temp_dir();
        let (at, name) = setup_name(&dir.join("D01.dwg"));
        assert_eq!((at, name.as_str()), (dir, "D01 room setup.json"));
    }

    #[test]
    fn setups_belong_to_the_drawing_they_name() {
        assert!(made_here(Some("D01.dwg"), "D01.dwg"));
        assert!(made_here(Some("d01.DWG"), "D01.dwg"), "Windows names ignore case");
        assert!(made_here(None, "D01.dwg"), "a file that doesn't say opens anywhere");
        assert!(!made_here(Some("D02.dwg"), "D01.dwg"));
        assert!(!made_here(Some("D01 rev B.dwg"), "D01.dwg"));
    }
}
