//! Help (docs/DESIGN.md §5.1, §8): the keyboard shortcut sheet (Ctrl+?) and
//! About.
//!
//! The sheet lists the menu commands that have a key, read from the menus
//! and the keymap so it can never disagree with them, then the drawing's own
//! keys and mouse gestures. It is a reference: search narrows it, Up and Down
//! move through it, Esc closes it, and nothing in it runs a command (the
//! palette does that).

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::{
    ActiveTheme as _, GlobalState, IndexPath, StyledExt as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    kbd::Kbd,
    list::{List, ListDelegate, ListItem, ListState},
    v_flex,
};
use gpui_kit::{
    Action, App, AppContext as _, ClipboardItem, Context, InteractiveElement as _, IntoElement, KeyContext, Keystroke,
    OwnedMenuItem, ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    TestSupportExt as _, Window, div, px,
};

use crate::actions::*;
use crate::workspace::APP_NAME;

/// What a row shows on the right: its keys from the keymap (the one menus
/// show first, then the others), or words for keys and gestures that are not
/// one keystroke.
enum Keys {
    Strokes(Vec<Keystroke>),
    Words(&'static str),
}

struct Row {
    section: SharedString,
    label: SharedString,
    keys: Keys,
}

impl Row {
    fn key_text(&self) -> String {
        match &self.keys {
            Keys::Strokes(keys) => keys.iter().map(Kbd::format).collect::<Vec<_>>().join(" or "),
            Keys::Words(w) => w.to_string(),
        }
    }

    /// Every word of the query appears in the row's section, name or keys.
    fn matches(&self, query: &str) -> bool {
        let haystack = format!("{} {} {}", self.section, self.label, self.key_text()).to_lowercase();
        query.split_whitespace().all(|term| haystack.contains(&term.to_lowercase()))
    }
}

/// Every key bound to `action` where `context` applies, the one menus show
/// (the last binding) first; `None` if it has no key.
fn keys_for(action: &dyn Action, context: &str, window: &Window) -> Option<Keys> {
    let Ok(context) = KeyContext::parse(context) else { return None };
    let mut keys: Vec<Keystroke> = Vec::new();
    for binding in window.bindings_for_action_in_context(action, context).iter().rev() {
        let Some(key) = binding.keystrokes().first() else { continue };
        let key = Keystroke { modifiers: *key.modifiers(), key: key.key().into(), key_char: None };
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    (!keys.is_empty()).then_some(Keys::Strokes(keys))
}

fn rows(window: &Window, cx: &App) -> Vec<Row> {
    fn walk(section: &SharedString, items: &[OwnedMenuItem], window: &Window, out: &mut Vec<Row>) {
        for item in items {
            match item {
                OwnedMenuItem::Action { name, action, .. } => {
                    if let Some(keys) = keys_for(action.as_ref(), crate::actions::WORKSPACE, window) {
                        out.push(Row { section: section.clone(), label: name.clone().into(), keys });
                    }
                }
                OwnedMenuItem::Submenu(menu) => walk(section, &menu.items, window, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    for menu in GlobalState::global(cx).app_menus() {
        walk(&menu.name, &menu.items, window, &mut out);
    }
    // Keys outside the menus, looked up where they apply.
    let keyed: [(&str, &str, &dyn Action, &str); 5] = [
        ("Layers", "Turn layer on or off", &ToggleSelectedLayer, "LayerList"),
        ("Moving around", "Next region", &NextRegion, crate::actions::WORKSPACE),
        ("Moving around", "Previous region", &PreviousRegion, crate::actions::WORKSPACE),
        ("Moving around", "Back to the drawing", &FocusDrawing, crate::actions::WORKSPACE),
        ("Moving around", "Context menu", &gpui_kit::component::menu::ShowContextMenu, crate::actions::WORKSPACE),
    ];
    for (section, label, action, context) in keyed {
        if let Some(keys) = keys_for(action, context, window) {
            out.push(Row { section: section.into(), label: label.into(), keys });
        }
    }
    let described: [(&str, &str, &'static str); 6] = [
        ("Drawing", "Pan", "Arrow keys"),
        ("Drawing", "Pan a little", "Ctrl+Arrow keys"),
        ("Mouse", "Zoom at the pointer", "Wheel or pinch"),
        ("Mouse", "Pan", "Middle-drag"),
        ("Mouse", "Zoom to main content", "Double-click wheel"),
        ("Mouse", "Context menu", "Right-click"),
    ];
    for (section, label, words) in described {
        out.push(Row { section: section.into(), label: label.into(), keys: Keys::Words(words) });
    }
    out
}

/// The sheet's rows, grouped by section and narrowed by the search.
struct ShortcutList {
    rows: Vec<Row>,
    /// Section name and the rows in it that match the search.
    shown: Vec<(SharedString, Vec<usize>)>,
    selected: Option<IndexPath>,
}

impl ShortcutList {
    fn new(rows: Vec<Row>) -> Self {
        let mut list = Self { rows, shown: Vec::new(), selected: None };
        list.filter("");
        list
    }

    fn filter(&mut self, query: &str) {
        self.shown.clear();
        for (i, row) in self.rows.iter().enumerate().filter(|(_, r)| r.matches(query)) {
            match self.shown.last_mut() {
                Some((section, rows)) if *section == row.section => rows.push(i),
                _ => self.shown.push((row.section.clone(), vec![i])),
            }
        }
    }

    /// Rows plus section headings, which share one height.
    fn lines(&self) -> usize {
        self.shown.iter().map(|(_, rows)| rows.len() + 1).sum()
    }
}

impl ListDelegate for ShortcutList {
    type Item = ListItem;

    fn sections_count(&self, _: &App) -> usize {
        self.shown.len()
    }

    fn items_count(&self, section: usize, _: &App) -> usize {
        self.shown.get(section).map_or(0, |(_, rows)| rows.len())
    }

    fn render_section_header(
        &mut self,
        section: usize,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<impl IntoElement> {
        let (name, _) = self.shown.get(section)?;
        Some(
            h_flex()
                .h(LINE)
                .px_3()
                .items_end()
                .pb_1()
                .text_xs()
                .font_semibold()
                .text_color(cx.theme().muted_foreground)
                .child(name.clone()),
        )
    }

    fn render_item(&mut self, ix: IndexPath, _: &mut Window, _: &mut Context<ListState<Self>>) -> Option<ListItem> {
        let i = *self.shown.get(ix.section)?.1.get(ix.row)?;
        let row = &self.rows[i];
        let keys = match &row.keys {
            Keys::Strokes(keys) => h_flex().gap_1().children(keys.iter().cloned().map(Kbd::new)).into_any_element(),
            Keys::Words(w) => Kbd::label(*w).into_any_element(),
        };
        Some(
            ListItem::new(("shortcut", i))
                .selected(self.selected == Some(ix))
                .accessibility_label(format!("{}, {}", row.label, row.key_text()))
                .h(LINE)
                .py_0()
                .child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .child(div().flex_1().min_w_0().truncate().child(row.label.clone()))
                        .child(div().flex_none().child(keys)),
                ),
        )
    }

    fn set_selected_index(&mut self, ix: Option<IndexPath>, _: &mut Window, cx: &mut Context<ListState<Self>>) {
        self.selected = ix;
        cx.notify();
    }

    fn render_empty(&mut self, _: &mut Window, cx: &mut Context<ListState<Self>>) -> impl IntoElement {
        div().px_3().py_2().text_sm().text_color(cx.theme().muted_foreground).child("No matching shortcut")
    }

    fn perform_search(&mut self, query: &str, window: &mut Window, _: &mut Context<ListState<Self>>) -> Task<()> {
        self.filter(query);
        // The dialog sizes itself to the rows.
        window.refresh();
        Task::ready(())
    }
}

/// One row or heading of the sheet.
const LINE: Pixels = px(28.);
/// The search field above the rows.
const SEARCH: Pixels = px(41.);

/// Help > Keyboard shortcuts (Ctrl+? or F1). The search has focus; Up and
/// Down move through the rows, so the whole sheet is reachable by keyboard.
pub(crate) fn open_shortcuts(window: &mut Window, cx: &mut App) {
    let rows = rows(window, cx);
    let list = cx.new(|cx| ListState::new(ShortcutList::new(rows), window, cx).searchable(true));
    let first_frame = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        // On the first frame, not at opening: a menu that ran this command
        // puts focus back as it closes, after the dialog opened.
        if first_frame.replace(false) {
            list.update(cx, |list, cx| list.focus(window, cx));
        }
        let lines = list.read(cx).delegate().lines().max(1);
        // A small window moves the dialog up to fit (gpui-kit).
        let height = (SEARCH + LINE * lines as f32).min(px(480.));
        dialog
            .w(px(560.))
            .margin_top(px(96.))
            .p_0()
            .title(div().px_4().pt_4().child("Keyboard shortcuts"))
            .child(div().h(height).px_1().pb_1().child(List::new(&list).search_placeholder("Search shortcuts")))
    });
}

/// "Etqan Toolkit 0.1.0, linux x86_64": what a bug report needs.
fn version_info() -> String {
    format!("{APP_NAME} {}, {} {}", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH)
}

/// Help > About Etqan Toolkit. Close has focus, so Enter or Esc closes it.
pub(crate) fn open_about(window: &mut Window, cx: &mut App) {
    let copied = Rc::new(Cell::new(false));
    let [close, copy_button] = [cx.focus_handle(), cx.focus_handle()];
    let first_frame = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        // On the first frame, as for the shortcut sheet.
        if first_frame.replace(false) {
            close.focus(window, cx);
        }
        let theme = cx.theme();
        let copy = {
            let copied = copied.clone();
            move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                cx.write_to_clipboard(ClipboardItem::new_string(version_info()));
                copied.set(true);
                window.refresh();
            }
        };
        // Enter on a button runs the dialog's OK before the button sees it:
        // on Copy it copies, anywhere else it closes.
        let ok = {
            let (copy, copy_button) = (copy.clone(), copy_button.clone());
            move |event: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                if copy_button.is_focused(window) {
                    copy(event, window, cx);
                    return false;
                }
                true
            }
        };
        dialog
            .w(px(400.))
            .close_button(false)
            .title(APP_NAME)
            .on_ok(ok)
            .child(
                v_flex().gap_1().child(format!("Version {}", env!("CARGO_PKG_VERSION"))).child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child("Views AutoCAD drawings (DWG), measures their rooms and writes the bill of quantities."),
                ),
            )
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("copy-version")
                            .label(if copied.get() { "Copied" } else { "Copy version info" })
                            .track_focus(&copy_button)
                            .on_click(copy),
                    )
                    .child(
                        Button::new("close-about")
                            .primary()
                            .label("Close")
                            .track_focus(&close)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
    });
}

/// What changed in each version, the newest first, in the user's words:
/// what they can do now, not how it was built. Each change is a few words
/// to find it by and a sentence or two on what to do.
const NEWS: &[(&str, &[(&str, &str)])] = &[(
    "0.2.0",
    &[
        (
            "Rooms found more reliably",
            "Hatching and dimension lines are no longer taken for walls, and a door drawn in an opening closes it, \
             so the rooms either side are measured apart. Where the app is unsure, the Rooms panel lists openings \
             to check; F8 goes to the next one.",
        ),
        (
            "A bill you can price",
            "Import the office's item list (Rooms > Import item list…). The export is then the office's bill, \
             with the measured quantities filled in and the totals adding up as prices are typed.",
        ),
        (
            "Items picked from the list",
            "Type in a finish's item field to pick an item. Its unit and how it is measured follow the item.",
        ),
        (
            "A check before exporting",
            "Export asks for the floor and lists what to look at first, such as rooms without a type and items \
             that are not in the list.",
        ),
        (
            "Typed prices stay",
            "Export again over a priced bill and what was typed in it stays: prices, typed quantities and \
             general items. The old file is copied to the backups folder first.",
        ),
        (
            "Floors are remembered",
            "Exporting a floor again starts from its name and its file. A new floor's bill starts with the \
             prices already typed for the drawing.",
        ),
    ],
)];

/// Help > What's new. Close has focus, so Enter or Esc closes it.
pub(crate) fn open_whats_new(window: &mut Window, cx: &mut App) {
    let close = cx.focus_handle();
    let first_frame = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        // On the first frame, as for the shortcut sheet.
        if first_frame.replace(false) {
            close.focus(window, cx);
        }
        let theme = cx.theme();
        let versions = NEWS.iter().enumerate().map(|(v, (version, changes))| {
            let said: Vec<String> = changes.iter().map(|(what, how)| format!("{what}. {how}")).collect();
            v_flex()
                .id(("whats-new", v))
                .test_support()
                .aria_label(format!("Version {version}. {}", said.join(" ")))
                .gap_3()
                .child(div().text_color(theme.muted_foreground).child(format!("Version {version}")))
                .children(changes.iter().map(|(what, how)| {
                    v_flex()
                        .gap_1()
                        .child(div().font_semibold().child(*what))
                        .child(div().text_color(theme.muted_foreground).child(*how))
                }))
        });
        dialog.w(px(480.)).close_button(false).title("What's new").child(v_flex().gap_4().children(versions)).footer(
            h_flex().w_full().justify_end().child(
                Button::new("close-whats-new")
                    .primary()
                    .label("Close")
                    .track_focus(&close)
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            ),
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whats_new_starts_with_this_version() {
        // A new version says what it changed before it ships.
        assert_eq!(NEWS[0].0, env!("CARGO_PKG_VERSION"));
        for (_, changes) in NEWS {
            assert!(!changes.is_empty());
            for (what, how) in *changes {
                assert!(!what.ends_with('.') && how.ends_with('.'), "{what}: {how}");
            }
        }
    }

    #[test]
    fn search_matches_every_word_in_name_section_or_keys() {
        let row = Row {
            section: "View".into(),
            label: "Issues".into(),
            keys: Keys::Strokes(vec![Keystroke::parse("ctrl-j").unwrap(), Keystroke::parse("f12").unwrap()]),
        };
        assert!(row.matches(""));
        assert!(row.matches("issues"));
        assert!(row.matches("view iss"));
        assert!(row.matches("ctrl+j"), "keys are searchable as shown: {}", row.key_text());
        assert!(row.matches("f12"), "every key is searchable: {}", row.key_text());
        assert!(!row.matches("layers"));
    }
}
