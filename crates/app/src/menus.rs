//! The menu bar (docs/DESIGN.md §5.1). Every command has one name and is
//! reachable here; menus show the shortcuts from the keymap.

use etk_viewer::persist::{self, Persist, RecentDrawing};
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

/// File > Open recent: the last 10 drawings, then "Clear list".
fn open_recent(recent: &[RecentDrawing]) -> MenuItem {
    let mut items: Vec<MenuItem> = recent_menu_labels(recent)
        .into_iter()
        .map(|(label, path)| MenuItem::action(label, OpenRecent { path }))
        .collect();
    if items.is_empty() {
        items.push(MenuItem::action("No recent drawings", ClearRecentDrawings).disabled(true));
    } else {
        items.extend([MenuItem::separator(), MenuItem::action("Clear list", ClearRecentDrawings)]);
    }
    MenuItem::submenu(Menu::new("Open recent").items(items))
}

/// Rooms > Room names (DESIGN §5.2e): the same lines as the Names button in
/// the Rooms header, then the command for the layer selected in Layers.
fn room_names(names: &RoomNamesMenu) -> MenuItem {
    let (auto, layers) = names_items(names.chosen.as_deref(), names.layers.as_deref(), names.finding);
    let item = |i: NamesItem| {
        MenuItem::action(i.label, ReadRoomNames { layer: i.layer }).checked(i.checked).disabled(i.disabled)
    };
    let mut items = vec![item(auto), MenuItem::separator()];
    items.extend(layers.into_iter().map(item));
    items.extend([MenuItem::separator(), MenuItem::action("Read room names from layer", ReadRoomNamesFromLayer)]);
    MenuItem::submenu(Menu::new("Room names").items(items))
}

fn menus(recent: &[RecentDrawing], names: &RoomNamesMenu) -> Vec<Menu> {
    vec![
        Menu::new("File").items([
            MenuItem::action("Open drawing…", OpenDrawing),
            open_recent(recent),
            MenuItem::action("Close", CloseDrawing),
            MenuItem::separator(),
            // Where Settings… goes once there is one (DESIGN §5.1).
            MenuItem::action("Choose fonts folder…", ChooseFontsFolder),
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
            MenuItem::action("Back to opening view", BackToOpeningView),
            MenuItem::separator(),
            MenuItem::action("Previous view", PreviousView),
            MenuItem::action("Next view", NextView),
            MenuItem::separator(),
            MenuItem::action("Isolate layer", IsolateLayer),
            MenuItem::action("Unisolate layers", UnisolateLayers),
            MenuItem::action("Reset layers", ResetLayers),
            MenuItem::separator(),
            MenuItem::action("Layers and sheets", ToggleLayersPanel),
            MenuItem::action("Rooms and issues", ToggleIssuesPanel),
            MenuItem::action("Hide or show panels", ToggleAllPanels),
            MenuItem::action("Reset layout", ResetLayout),
            MenuItem::separator(),
            MenuItem::submenu(
                Menu::new("Theme")
                    .items([MenuItem::action("Dark", UseDarkTheme), MenuItem::action("Light", UseLightTheme)]),
            ),
        ]),
        Menu::new("Rooms").items([
            MenuItem::action("Detect rooms in view", DetectRooms),
            MenuItem::action("Next opening to check", NextRoomCheck),
            MenuItem::submenu(Menu::new("Drawing unit").items([
                MenuItem::action("Guess from room tags", GuessRoomsUnit),
                MenuItem::separator(),
                MenuItem::action("Metres", RoomsInMetres),
                MenuItem::action("Centimetres", RoomsInCentimetres),
                MenuItem::action("Millimetres", RoomsInMillimetres),
            ])),
            room_names(names),
            MenuItem::separator(),
            MenuItem::action("Draw boundary", DrawBoundary),
            MenuItem::action("Add room tag", AddRoomTag),
            MenuItem::action("Add room type", AddRoomType),
            MenuItem::action("Give rooms a type", GiveRoomsType),
            MenuItem::separator(),
            MenuItem::action("Open room setup…", OpenRoomSetup),
            MenuItem::action("Save room setup…", SaveRoomSetup),
            MenuItem::separator(),
            MenuItem::action("Import item list…", ImportItemList),
            MenuItem::action("Remove item list", RemoveItemList),
            MenuItem::separator(),
            MenuItem::action("Export rooms to Excel…", ExportRooms),
        ]),
        Menu::new("Help").items([
            MenuItem::action("Keyboard shortcuts", ShowKeyboardShortcuts),
            MenuItem::action("What's new", ShowWhatsNew),
            MenuItem::separator(),
            MenuItem::action("About Etqan Toolkit", ShowAbout),
        ]),
    ]
}

/// Give the menus to the platform and to gpui-kit's in-window menu bar, and
/// rebuild them whenever the recent list or Rooms > Room names changes.
pub fn install(menu_bar: &Entity<AppMenuBar>, cx: &mut App) {
    build(menu_bar, cx);
    let mut shown = persist::state(cx).map(|s| s.recent.clone()).unwrap_or_default();
    let bar = menu_bar.clone();
    cx.observe_global::<Persist>(move |cx| {
        let recent = persist::state(cx).map(|s| s.recent.clone()).unwrap_or_default();
        // Labels depend on paths only, so a reopened drawing moving to the top
        // is the only change that matters; times are not shown in menus.
        let paths = |r: &[RecentDrawing]| r.iter().map(|d| d.path.clone()).collect::<Vec<_>>();
        if paths(&recent) != paths(&shown) {
            shown = recent;
            build(&bar, cx);
        }
    })
    .detach();
    // The workspace sets it only when it changes.
    let bar = menu_bar.clone();
    cx.observe_global::<RoomNamesMenu>(move |cx| build(&bar, cx)).detach();
}

fn build(menu_bar: &Entity<AppMenuBar>, cx: &mut App) {
    let recent = persist::state(cx).map(|s| s.recent.clone()).unwrap_or_default();
    let names = cx.try_global::<RoomNamesMenu>().cloned().unwrap_or_default();
    cx.set_menus(menus(&recent, &names));
    GlobalState::global_mut(cx).set_app_menus(menus(&recent, &names).into_iter().map(|m| m.owned()).collect());
    menu_bar.update(cx, |bar, cx| bar.reload(cx));
}
