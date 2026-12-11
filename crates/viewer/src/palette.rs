//! The command palette (docs/DESIGN.md §6.4): every menu command under its
//! menu name ("View: Zoom extents"), its shortcut on the right, recently used
//! first, AutoCAD command names as synonyms (LA, LAYISO, Z E).
//!
//! Rows come from the app menus gpui-kit already holds, so a command has one
//! name everywhere. Commands run from the element that had focus when the
//! palette opened, exactly as if their shortcut had been pressed there.

use gpui_kit::component::{
    ActiveTheme as _, GlobalState, Sizable as _, WindowExt as _,
    command::{Command, CommandItem, CommandState},
    h_flex,
    kbd::Kbd,
};
use gpui_kit::{
    Action, App, AppContext as _, FocusHandle, Focusable as _, Global, OwnedMenuItem, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};

/// AutoCAD command names and plain words people type for a command.
fn synonyms(action: &str) -> &'static [&'static str] {
    match action {
        "viewer::OpenDrawing" => &["OPEN", "dwg", "file"],
        "viewer::CloseDrawing" => &["CLOSE"],
        "viewer::Undo" => &["U", "UNDO"],
        "viewer::Redo" => &["REDO"],
        "viewer::ZoomIn" => &["Z", "ZOOM", "bigger"],
        "viewer::ZoomOut" => &["Z", "ZOOM", "smaller"],
        "viewer::ZoomToContent" => &["fit", "home", "whole drawing"],
        "viewer::ZoomExtents" => &["Z E", "ZE", "ZOOM EXTENTS", "everything"],
        "viewer::BackToOpeningView" => &["start", "first view", "saved view", "reset view", "100%"],
        "viewer::PreviousView" => &["Z P", "ZP", "ZOOM PREVIOUS", "back"],
        "viewer::NextView" => &["forward"],
        "viewer::IsolateLayer" => &["LAYISO", "only this layer"],
        "viewer::UnisolateLayers" => &["LAYUNISO", "restore layers"],
        "viewer::ResetLayers" => &["all layers", "layers as in the file", "hidden layers"],
        "viewer::ToggleLayersPanel" => &["LA", "LAYER", "layer manager"],
        "viewer::ToggleIssuesPanel" => &["problems", "missing fonts", "warnings"],
        "viewer::ToggleAllPanels" => &["full screen", "clean screen", "docks"],
        "viewer::ShowKeyboardShortcuts" => &["keys", "hotkeys", "keyboard", "help"],
        "viewer::ShowWhatsNew" => &["changes", "release notes", "version", "help"],
        "viewer::ShowAbout" => &["version", "help"],
        "viewer::ChooseFontsFolder" => &["shx", "missing fonts", "arabic", "settings"],
        "app::Exit" => &["QUIT", "close window"],
        "app::UseDarkTheme" => &["dark mode", "colours", "appearance"],
        "app::UseLightTheme" => &["light mode", "colours", "appearance"],
        _ => &[],
    }
}

struct Entry {
    label: SharedString,
    action: Box<dyn Action>,
}

/// Commands from the menus, labelled "Menu: Item" (submenus by their own name).
fn entries(cx: &App) -> Vec<Entry> {
    fn walk(category: &str, items: &[OwnedMenuItem], out: &mut Vec<Entry>) {
        for item in items {
            match item {
                OwnedMenuItem::Action { name, action, disabled: false, .. } => {
                    out.push(Entry { label: format!("{category}: {name}").into(), action: action.boxed_clone() })
                }
                OwnedMenuItem::Submenu(menu) if !menu.disabled => walk(&menu.name, &menu.items, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    for menu in GlobalState::global(cx).app_menus().iter().filter(|m| !m.disabled) {
        walk(&menu.name, &menu.items, &mut out);
    }
    out
}

/// How well `query` matches a command, lower is better; `None` if it does not.
/// A synonym typed exactly wins (AutoCAD users type "LA"), then every word
/// starting a word of the label, then words inside the label, then the
/// letters in order (fuzzy).
pub(crate) fn rank(query: &str, label: &str, synonyms: &[&str]) -> Option<u32> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some(0);
    }
    let squash = |s: &str| s.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect::<String>();
    if synonyms.iter().any(|s| squash(s) == squash(&q)) {
        return Some(0);
    }
    let label = label.to_lowercase();
    let words: Vec<&str> = label.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let terms: Vec<&str> = q.split_whitespace().collect();
    if terms.iter().all(|t| words.iter().any(|w| w.starts_with(t))) {
        return Some(1);
    }
    let haystack = format!("{label} {}", synonyms.join(" ").to_lowercase());
    if terms.iter().all(|t| haystack.contains(t)) {
        return Some(2);
    }
    // Letters in order; each gap costs one.
    let mut gaps = 0u32;
    let mut chars = label.chars().filter(|c| !c.is_whitespace());
    'next: for qc in q.chars().filter(|c| !c.is_whitespace()) {
        for lc in chars.by_ref() {
            if lc == qc {
                continue 'next;
            }
            gaps += 1;
        }
        return None;
    }
    Some(3 + gaps)
}

/// Commands run from the palette, most recent first (this session).
#[derive(Default)]
struct Recent(Vec<&'static str>);

impl Global for Recent {}

const RECENT: usize = 5;

/// Open the palette. `context` is where commands run: the element that had
/// focus, so they behave as if their shortcut was pressed there.
pub(crate) fn open(context: FocusHandle, window: &mut Window, cx: &mut App) {
    let state = cx.new(|cx| CommandState::new(window, cx));
    let first_frame = std::cell::Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        // On the first frame, not at opening: View > Command palette puts
        // focus back on the menu as it closes, after the dialog opened.
        if first_frame.replace(false) {
            let search = state.read(cx).focus_handle(cx);
            search.focus(window, cx);
        }
        let query = state.read(cx).query(cx);
        let recent = cx.try_global::<Recent>().map(|r| r.0.clone()).unwrap_or_default();
        let mut found: Vec<(u32, usize, usize, Entry)> = entries(cx)
            .into_iter()
            .enumerate()
            // Handlers on the focus path, or app-wide ones (Exit, Theme).
            .filter(|(_, e)| {
                window.is_action_available_in(e.action.as_ref(), &context, cx)
                    || cx.is_action_available(e.action.as_ref())
            })
            .filter_map(|(order, e)| {
                let name = e.action.name();
                let score = rank(&query, &e.label, synonyms(name))?;
                let recency = recent.iter().position(|r| *r == name).unwrap_or(usize::MAX);
                Some((score, recency, order, e))
            })
            .collect();
        found.sort_by_key(|(score, recency, order, _)| (*score, *recency, *order));
        let actions: Vec<Box<dyn Action>> = found.iter().map(|(.., e)| e.action.boxed_clone()).collect();
        let items = found.into_iter().map(|(.., e)| {
            let (label, action, context) = (e.label.clone(), e.action, context.clone());
            CommandItem::new().label(e.label).child(move |window, cx| {
                let key = Kbd::binding_for_action_in(action.as_ref(), &context, window);
                h_flex()
                    .w_full()
                    .gap_3()
                    .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                    .children(key)
                    .text_color(cx.theme().foreground)
            })
        });
        let context = context.clone();
        dialog.w(px(560.)).margin_top(px(96.)).close_button(false).p_0().child(
            Command::new(&state)
                .items(items)
                .filterable(false)
                .bordered(false)
                .large()
                .placeholder("Type a command")
                .max_h(px(360.))
                .empty(|_, _, cx| {
                    div().p_3().text_sm().text_color(cx.theme().muted_foreground).child("No matching command")
                })
                .on_query(|_, window, _| window.refresh())
                .on_confirm(move |ix, window, cx| {
                    let Some(action) = actions.get(ix.row) else {
                        return;
                    };
                    let name = action.name();
                    let recent = &mut cx.default_global::<Recent>().0;
                    recent.retain(|r| *r != name);
                    recent.insert(0, name);
                    recent.truncate(RECENT);
                    window.close_dialog(cx);
                    context.dispatch_action(action.as_ref(), window, cx);
                }),
        )
    });
}

#[cfg(test)]
mod tests {
    use super::rank;

    #[test]
    fn autocad_names_words_and_fuzzy_letters_all_find_commands() {
        let ze = ["Z E", "ZE"];
        assert_eq!(rank("ze", "View: Zoom extents", &ze), Some(0));
        assert_eq!(rank("Z E", "View: Zoom extents", &ze), Some(0));
        assert_eq!(rank("zoom ext", "View: Zoom extents", &ze), Some(1));
        assert_eq!(rank("tents", "View: Zoom extents", &ze), Some(2));
        assert!(rank("zmext", "View: Zoom extents", &ze).is_some_and(|r| r > 2));
        assert_eq!(rank("layiso", "View: Zoom extents", &ze), None);
        assert_eq!(rank("", "anything", &[]), Some(0));
    }
}
