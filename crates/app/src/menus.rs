//! The menu bar (docs/DESIGN.md §5.1). Every command has one name and is
//! reachable here; menus show the shortcuts from the keymap.

use etk_viewer::*;
use gpui_kit::component::{GlobalState, ThemeMode, menu::AppMenuBar};
use gpui_kit::{App, Entity, Menu, MenuItem, actions};

use crate::theme;

actions!(app, [Exit, UseDarkTheme, UseLightTheme]);

pub fn bind_keys(cx: &mut App) {
    cx.on_action(|_: &Exit, cx| cx.quit());
    cx.on_action(|_: &UseDarkTheme, cx| theme::set_mode(ThemeMode::Dark, cx));
    cx.on_action(|_: &UseLightTheme, cx| theme::set_mode(ThemeMode::Light, cx));
    // Ctrl+Q is not bound (DESIGN §6.4); Alt+F4 closes the window on Windows.
}

fn menus() -> Vec<Menu> {
    vec![
        Menu::new("File").items([
            MenuItem::action("Open drawing…", OpenDrawing),
            MenuItem::action("Close", CloseDrawing),
            MenuItem::separator(),
            MenuItem::action("Exit", Exit),
        ]),
        Menu::new("Edit").items([MenuItem::action("Undo", Undo), MenuItem::action("Redo", Redo)]),
        Menu::new("View").items([
            MenuItem::action("Command palette…", OpenCommandPalette),
            MenuItem::separator(),
            MenuItem::action("Zoom in", ZoomIn),
            MenuItem::action("Zoom out", ZoomOut),
            MenuItem::action("Zoom to main content", ZoomToContent),
            MenuItem::action("Zoom extents", ZoomExtents),
            MenuItem::separator(),
            MenuItem::action("Previous view", PreviousView),
            MenuItem::action("Next view", NextView),
            MenuItem::separator(),
            MenuItem::action("Isolate layer", IsolateLayer),
            MenuItem::action("Unisolate layers", UnisolateLayers),
            MenuItem::separator(),
            MenuItem::action("Layers and sheets", ToggleLayersPanel),
            MenuItem::action("Issues", ToggleIssuesPanel),
            MenuItem::action("Hide or show panels", ToggleAllPanels),
            MenuItem::separator(),
            MenuItem::submenu(
                Menu::new("Theme")
                    .items([MenuItem::action("Dark", UseDarkTheme), MenuItem::action("Light", UseLightTheme)]),
            ),
        ]),
    ]
}

/// Give the menus to the platform and to gpui-kit's in-window menu bar.
pub fn install(menu_bar: &Entity<AppMenuBar>, cx: &mut App) {
    cx.set_menus(menus());
    GlobalState::global_mut(cx).set_app_menus(menus().into_iter().map(|m| m.owned()).collect());
    menu_bar.update(cx, |bar, cx| bar.reload(cx));
}
