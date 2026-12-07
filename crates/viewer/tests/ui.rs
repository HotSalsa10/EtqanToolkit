//! The viewer in a headless window, driven through real input events.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use etk_drawing::{Drawing, MissingFont};
use etk_viewer::{ChooseFontsFolder, DetectRooms, Region, Workspace, persist};
use gpui_kit::component::{GlobalState, WindowExt as _, menu::AppMenuBar};
use gpui_kit::test::{ClickOptions, TestQueryExt as _, TestWindowExt};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Entity, Menu, MenuItem, MouseButton, OwnedMenu, Role, ScrollDelta,
    TestAppContext, Window, WindowBounds, WindowOptions, point, px, size,
};

/// A 1,000 × 1,000 plan of 400 short lines, plus one stray line far away
/// that "zoom extents" includes and "zoom to main content" leaves out.
fn plan() -> Drawing {
    let mut lines = Vec::new();
    for i in 0..20 {
        for j in 0..20 {
            let (x, y) = (i as f64 * 50.0, j as f64 * 50.0);
            lines.push(((i % 2) as u16, vec![[x, y], [x + 40.0, y + 40.0]]));
        }
    }
    lines.push((1, vec![[100_000.0, 100_000.0], [100_010.0, 100_010.0]]));
    let mut drawing = Drawing::from_polylines(&[("Walls", [255, 0, 0]), ("Furniture", [0, 200, 0])], &lines);
    drawing.path = plan_path();
    drawing
}

/// Where the plan "is": a path that does not exist, so reopening it from the
/// recent list fails the way a moved file does.
fn plan_path() -> PathBuf {
    std::env::temp_dir().join("etk-ui-test-moved-away").join("plan.dwg")
}

fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Workspace>) {
    open_with_menus(cx, Vec::new())
}

/// `open` with these menus in the menu bar.
fn open_with_menus(cx: &mut TestAppContext, menus: Vec<OwnedMenu>) -> (AnyWindowHandle, Entity<Workspace>) {
    open_in(cx, menus, size(px(1000.), px(700.)))
}

/// `open` with these menus, in a window of this size.
fn open_in(
    cx: &mut TestAppContext,
    menus: Vec<OwnedMenu>,
    window_size: gpui_kit::Size<gpui_kit::Pixels>,
) -> (AnyWindowHandle, Entity<Workspace>) {
    // Tiles render on rayon's threads, so finished tiles wake the UI from
    // outside the test scheduler. The checks below do not depend on that timing.
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        // Remembered for this test only; nothing is read from or written to disk.
        persist::init_in_memory(cx);
        etk_viewer::init(cx);
        GlobalState::global_mut(cx).set_app_menus(menus);
    });
    let (handle, workspace) = cx.update(|cx| {
        let menu_bar = AppMenuBar::new(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), window_size))),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(menu_bar, window, cx)))
            .expect("open test window")
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |ws, cx| ws.open_drawing(plan(), window, cx));
        window.render_frame(cx);
        // The camera exists after the first layout; the status bar shows it on the next frame.
        window.render_frame(cx);
    })
    .unwrap();
    (handle, workspace)
}

fn zoom(window: &mut Window) -> String {
    window.find("status-zoom").label().expect("the status bar shows the zoom").to_string()
}

#[gpui_kit::test]
fn navigation_follows_autocad(cx: &mut TestAppContext) {
    let (handle, _) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(zoom(window), "100%", "opens on the main content");

        // One wheel notch forward zooms in one step at the pointer.
        window.scroll("drawing-canvas", ScrollDelta::Lines(point(0., 3.)), cx);
        assert_eq!(zoom(window), "125%");
        window.scroll("drawing-canvas", ScrollDelta::Lines(point(0., -3.)), cx);
        assert_eq!(zoom(window), "100%");

        window.press("ctrl-=", cx);
        assert_eq!(zoom(window), "150%");

        // Double-click of the wheel: zoom to the main content.
        window.click_with_options(
            "drawing-canvas",
            ClickOptions::new().with_button(MouseButton::Middle).with_count(2),
            cx,
        );
        assert_eq!(zoom(window), "100%");

        // Alt+Left goes back through the views, Alt+Right forward again.
        window.press("alt-left", cx);
        assert_eq!(zoom(window), "150%");
        window.press("alt-right", cx);
        assert_eq!(zoom(window), "100%");

        // Zoom extents includes the stray line, so everything gets much smaller.
        // GPUI runs a dispatched action after this update returns.
        window.dispatch_action(Box::new(etk_viewer::ZoomExtents), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let extents: f64 = zoom(window).trim_end_matches('%').parse().unwrap();
        assert!(extents < 5.0, "zoom extents should include the far stray, got {extents}%");
        window.press("ctrl-0", cx);
        assert_eq!(zoom(window), "100%");

        // Opening a panel changes the canvas size but not the drawing's
        // scale, so the zoom number must not move.
        window.press("ctrl-j", cx);
        assert_eq!(zoom(window), "100%");
    })
    .unwrap();
}

#[gpui_kit::test]
fn layer_toggles_are_undoable(cx: &mut TestAppContext) {
    let (handle, workspace) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        // Layers are listed by name: Furniture (layer 1) first, then Walls (layer 0).
        window.click(("layer-on", 0usize), cx);
        assert_eq!(workspace.read(cx).is_layer_on(0, cx), Some(false));
        assert_eq!(workspace.read(cx).is_layer_on(1, cx), Some(true));
        window.press("ctrl-z", cx);
        assert_eq!(workspace.read(cx).is_layer_on(0, cx), Some(true));
        window.press("ctrl-y", cx);
        assert_eq!(workspace.read(cx).is_layer_on(0, cx), Some(false));
    })
    .unwrap();
}

#[gpui_kit::test]
fn palette_runs_commands_by_their_autocad_names(cx: &mut TestAppContext) {
    let (handle, _) = open(cx);
    cx.update(|cx| {
        let view = Menu::new("View").items([
            MenuItem::action("Zoom to main content", etk_viewer::ZoomToContent),
            MenuItem::action("Zoom extents", etk_viewer::ZoomExtents),
        ]);
        GlobalState::global_mut(cx).set_app_menus(vec![view.owned()]);
    });
    cx.update_window(handle, |_, window, cx| window.press("ctrl-shift-p", cx)).unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx), "Ctrl+Shift+P opens the palette");
        window.input("ze", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let z: f64 = zoom(window).trim_end_matches('%').parse().unwrap();
        assert!(z < 5.0, "ZE should run Zoom extents, zoom is {z}%");
        assert!(!window.has_active_dialog(cx), "running a command closes the palette");
    })
    .unwrap();
}

/// Settle, render, and repeat until `done` (work on other threads, such as
/// reading a file, finishes outside the test scheduler).
fn wait_for(cx: &mut TestAppContext, handle: AnyWindowHandle, what: &str, done: impl Fn(&mut Window) -> bool) {
    let start = Instant::now();
    loop {
        cx.run_until_parked();
        let ok = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                done(window)
            })
            .unwrap();
        if ok {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui_kit::test]
fn drawings_reopen_where_they_were_left(cx: &mut TestAppContext) {
    let (handle, workspace) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        window.press("ctrl-=", cx);
        window.click(("layer-on", 0usize), cx);
        assert_eq!(zoom(window), "150%");
        window.press("ctrl-w", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        let state = persist::state(cx).unwrap();
        assert_eq!(state.recent.first().map(|r| r.path.clone()), Some(plan_path()), "closed drawings are recent");
        assert_eq!(state.session, None, "a closed drawing is not reopened at the next start");
        let memory = state.memory(&plan_path()).expect("the drawing's view and layers are remembered");
        assert_eq!(memory.layers.len(), 1, "only the layer the user changed is stored");
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |ws, cx| ws.open_drawing(plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        assert_eq!(zoom(window), "150%", "the last view comes back, measured against the file's own view");
        assert_eq!(workspace.read(cx).is_layer_on(0, cx), Some(false));
        assert_eq!(workspace.read(cx).is_layer_on(1, cx), Some(true));
    })
    .unwrap();
    cx.update(|cx| assert_eq!(persist::state(cx).unwrap().session, Some(plan_path())));
}

#[gpui_kit::test]
fn missing_recent_drawings_say_so_and_can_be_removed(cx: &mut TestAppContext) {
    let (handle, _) = open(cx);
    cx.update_window(handle, |_, window, cx| window.press("ctrl-w", cx)).unwrap();
    // The empty state lists the drawing; Enter reopens the most recent one,
    // whose file has gone.
    wait_for(cx, handle, "the recent list", |window| window.try_find(("recent", 0usize)).is_some());
    cx.update_window(handle, |_, window, cx| window.press("enter", cx)).unwrap();
    wait_for(cx, handle, "the missing-file message", |window| window.try_find("failure-remove").is_some());
    cx.update_window(handle, |_, window, cx| window.click("failure-remove", cx)).unwrap();
    cx.run_until_parked();
    cx.update(|cx| assert!(persist::state(cx).unwrap().recent.is_empty(), "Remove from list removes it"));
    wait_for(cx, handle, "the empty state without the list", |window| {
        window.try_find("open-drawing").is_some() && window.try_find(("recent", 0usize)).is_none()
    });
}

#[gpui_kit::test]
fn a_drawing_that_closed_the_app_is_not_reopened(cx: &mut TestAppContext) {
    let (handle, workspace) = open(cx);
    cx.update_window(handle, |_, window, cx| window.press("ctrl-w", cx)).unwrap();
    cx.run_until_parked();

    // Normal start: the last drawing reopens. Its file has gone, so the start
    // screen stays, quietly, and it is not tried again next time.
    cx.update(|cx| persist::update(cx, |s| s.session = Some(plan_path())));
    cx.update_window(handle, |_, window, cx| workspace.update(cx, |ws, cx| ws.restore_session(window, cx))).unwrap();
    cx.update(|cx| assert_eq!(persist::state(cx).unwrap().restoring, Some(plan_path()), "marked before opening"));
    wait_for(cx, handle, "the failed reopen to settle", |_| true);
    let start = Instant::now();
    while cx.update(|cx| persist::state(cx).unwrap().restoring.is_some()) {
        assert!(start.elapsed() < Duration::from_secs(10), "the reopen never finished");
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
    }
    cx.update(|cx| assert_eq!(persist::state(cx).unwrap().session, None));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("failure-remove").is_none(), "a vanished last drawing is not an error");
    })
    .unwrap();

    // The mark is still there at the next start: reopening it closed the app.
    cx.update(|cx| {
        persist::update(cx, |s| {
            s.session = Some(plan_path());
            s.restoring = Some(plan_path());
        })
    });
    cx.update_window(handle, |_, window, cx| workspace.update(cx, |ws, cx| ws.restore_session(window, cx))).unwrap();
    cx.update(|cx| {
        let state = persist::state(cx).unwrap();
        assert_eq!((state.session.clone(), state.restoring.clone()), (None, None), "not tried again");
    });
}

fn region(workspace: &Entity<Workspace>, window: &Window, cx: &App) -> Option<Region> {
    workspace.read(cx).focused_region(window, cx)
}

#[gpui_kit::test]
fn f6_moves_between_regions_and_esc_returns_to_the_drawing(cx: &mut TestAppContext) {
    let (handle, ws) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(region(&ws, window, cx), Some(Region::Drawing), "an opened drawing has focus");
        // Issues is closed, so F6 wraps from the drawing to the menu bar.
        window.press("f6", cx);
        assert_eq!(region(&ws, window, cx), Some(Region::MenuBar));
        window.press("f6", cx);
        assert_eq!(region(&ws, window, cx), Some(Region::LeftPanel));
        window.render_frame(cx);
        assert!(window.try_find("layers-focus-ring").is_some(), "the focused layer list shows it");
        window.press("f6", cx);
        assert_eq!(region(&ws, window, cx), Some(Region::Drawing));

        window.press("ctrl-j", cx);
        window.press("f6", cx);
        assert_eq!(region(&ws, window, cx), Some(Region::BottomPanel), "an open Issues panel joins the cycle");
        window.press("shift-f6", cx);
        assert_eq!(region(&ws, window, cx), Some(Region::Drawing));
        window.press("shift-f6", cx);
        assert_eq!(region(&ws, window, cx), Some(Region::LeftPanel), "Shift+F6 goes back");

        // Esc in the layer list: nothing closer uses it, so back to the drawing.
        window.press("escape", cx);
        assert_eq!(region(&ws, window, cx), Some(Region::Drawing));
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_drawing_shows_keyboard_focus_but_not_after_a_click(cx: &mut TestAppContext) {
    let (handle, _) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        window.press("f6", cx);
        window.press("shift-f6", cx);
        window.render_frame(cx);
        assert!(window.try_find("canvas-focus-ring").is_some(), "keyboard focus on the drawing is visible");
        window.click("drawing-canvas", cx);
        window.render_frame(cx);
        assert!(window.try_find("canvas-focus-ring").is_none(), "a click focuses without the ring");
        window.press("right", cx);
        window.render_frame(cx);
        assert!(window.try_find("canvas-focus-ring").is_some(), "the ring returns with the next key");
    })
    .unwrap();
}

/// The open menu's items, with "(off)" after the disabled ones.
fn menu_items(window: &Window) -> Vec<String> {
    window
        .find_all_by_role(Role::MenuItem)
        .iter()
        .map(|e| {
            let label = e.label().unwrap_or_default();
            if e.disabled() == Some(true) { format!("{label} (off)") } else { label.to_string() }
        })
        .collect()
}

/// Settle after a key or click that opens or runs a menu item: menus are
/// built and actions run after the event returns.
fn settle(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| window.render_frame(cx)).unwrap();
}

#[gpui_kit::test]
fn right_click_menus_offer_what_applies_where_you_click(cx: &mut TestAppContext) {
    let (handle, ws) = open(cx);
    cx.update_window(handle, |_, window, cx| window.right_click("drawing-canvas", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(
            menu_items(window),
            [
                "Zoom to main content",
                "Zoom extents",
                "Previous view (off)",
                "Next view (off)",
                "Undo (off)",
                "Redo (off)",
                "Unisolate layers (off)",
            ],
            "nothing to go back to, undo or unisolate yet"
        );
        window.press("down", cx);
        window.press("down", cx);
        window.press("enter", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        let z: f64 = zoom(window).trim_end_matches('%').parse().unwrap();
        assert!(z < 5.0, "the menu ran Zoom extents, zoom is {z}%");
        assert!(menu_items(window).is_empty(), "running an item closes the menu");
        // Layer 1 (Furniture) is the first row; right-clicking the second row
        // (Walls, layer 0) selects it and offers its commands.
        window.right_click(("layer", 0usize), cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(
            menu_items(window),
            ["Turn layer off", "Isolate layer", "Unisolate layers (off)", "Undo (off)", "Redo (off)"]
        );
        window.press("down", cx);
        window.press("down", cx);
        window.press("enter", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(ws.read(cx).is_layer_on(0, cx), Some(true), "the right-clicked layer stays on");
        assert_eq!(ws.read(cx).is_layer_on(1, cx), Some(false), "every other layer is off");
        // From the keyboard: Shift+F10 opens the drawing's menu, which now
        // offers going back and unisolating.
        window.press("escape", cx);
        window.press("shift-f10", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, _| {
        let items = menu_items(window);
        assert!(items.contains(&"Previous view".to_string()), "{items:?}");
        assert!(items.contains(&"Unisolate layers".to_string()), "{items:?}");
        assert!(items.contains(&"Undo".to_string()), "{items:?}");
    })
    .unwrap();
}

/// The shortcut sheet's rows on screen, as "Name, keys".
fn shortcut_rows(window: &Window) -> Vec<String> {
    window
        .elements()
        .into_iter()
        .filter(|e| matches!(e.path().last(), Some(gpui_kit::ElementId::NamedInteger(name, _)) if name == "shortcut"))
        .map(|row| row.label().unwrap_or_default().to_string())
        .collect()
}

/// Menus with the app's keyed commands, as the real menus have them.
fn keyed_menus() -> Vec<OwnedMenu> {
    use etk_viewer::*;
    let file = Menu::new("File")
        .items([MenuItem::action("Open drawing…", OpenDrawing), MenuItem::action("Close", CloseDrawing)]);
    let edit = Menu::new("Edit").items([MenuItem::action("Undo", Undo), MenuItem::action("Redo", Redo)]);
    let view = Menu::new("View").items([
        MenuItem::action("Command palette…", OpenCommandPalette),
        MenuItem::action("Zoom in", ZoomIn),
        MenuItem::action("Zoom out", ZoomOut),
        MenuItem::action("Zoom to main content", ZoomToContent),
        MenuItem::action("Zoom extents", ZoomExtents),
        MenuItem::action("Previous view", PreviousView),
        MenuItem::action("Next view", NextView),
        MenuItem::action("Layers and sheets", ToggleLayersPanel),
        MenuItem::action("Issues", ToggleIssuesPanel),
        MenuItem::action("Hide or show panels", ToggleAllPanels),
    ]);
    let help = Menu::new("Help").items([MenuItem::action("Keyboard shortcuts", ShowKeyboardShortcuts)]);
    vec![file.owned(), edit.owned(), view.owned(), help.owned()]
}

#[gpui_kit::test]
fn the_shortcut_sheet_lists_real_keys_and_searches_them(cx: &mut TestAppContext) {
    let (handle, ws) = open_with_menus(cx, keyed_menus());
    cx.update_window(handle, |_, window, cx| window.press("f1", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert!(window.has_active_dialog(cx), "F1 opens the sheet");
        let rows = shortcut_rows(window);
        assert!(
            rows.iter().any(|r| r.starts_with("Issues, ") && r.ends_with('J')),
            "keys come from the keymap: {rows:?}"
        );
        assert!(!rows.iter().any(|r| r.starts_with("Zoom extents")), "commands without a key are left out: {rows:?}");
        assert!(!rows.iter().any(|r| r == "Context menu, Right-click"), "the last row starts off screen: {rows:?}");
        // The list wraps: Up from the search goes to the last row.
        window.press("up", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        let rows = shortcut_rows(window);
        assert!(rows.iter().any(|r| r == "Context menu, Right-click"), "Up reaches the last row: {rows:?}");
        assert!(rows.iter().any(|r| r == "Pan, Middle-drag"), "{rows:?}");
        let context_menu = rows.iter().find(|r| r.starts_with("Context menu, ")).expect("context menu row");
        assert!(context_menu.contains("Shift+F10"), "laptops have no Menu key: {context_menu}");
        window.input("f6", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        let rows = shortcut_rows(window);
        assert_eq!(rows.len(), 2, "F6 and Shift+F6: {rows:?}");
        assert!(rows.iter().all(|r| r.contains("F6")), "{rows:?}");
        window.press("escape", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert!(!window.has_active_dialog(cx), "Esc closes the sheet");
        assert_eq!(region(&ws, window, cx), Some(Region::Drawing), "focus goes back where it was");
    })
    .unwrap();
}

#[gpui_kit::test]
fn about_shows_the_version_and_enter_closes_it(cx: &mut TestAppContext) {
    let (handle, _) = open(cx);
    cx.update_window(handle, |_, window, cx| window.dispatch_action(Box::new(etk_viewer::ShowAbout), cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert!(window.has_active_dialog(cx));
        let focused = |id: &'static str| window.try_find(id).and_then(|e| e.focused());
        assert_eq!(focused("close-about"), Some(true), "Close has focus");
        assert_eq!(focused("copy-version"), Some(false));
        window.press("enter", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert!(!window.has_active_dialog(cx), "Close has focus, so Enter closes")
    })
    .unwrap();
}

/// Help menu items open their dialogs with focus inside, though the menu
/// puts focus back where it was as it closes.
#[gpui_kit::test]
fn help_menu_dialogs_take_the_keyboard(cx: &mut TestAppContext) {
    let help = Menu::new("Help").items([
        MenuItem::action("Keyboard shortcuts", etk_viewer::ShowKeyboardShortcuts),
        MenuItem::action("About Etqan Toolkit", etk_viewer::ShowAbout),
        MenuItem::action("Command palette…", etk_viewer::OpenCommandPalette),
    ]);
    let (handle, ws) = open_with_menus(cx, vec![help.owned()]);
    for (downs, typed) in [(1, true), (2, false), (3, true)] {
        // Keyboard into the menu bar, open Help, pick the item.
        cx.update_window(handle, |_, window, cx| window.press("escape", cx)).unwrap();
        settle(cx, handle);
        for _ in 0..4 {
            let at_menus =
                cx.update_window(handle, |_, window, cx| region(&ws, window, cx)).unwrap() == Some(Region::MenuBar);
            if at_menus {
                break;
            }
            cx.update_window(handle, |_, window, cx| window.press("f6", cx)).unwrap();
            settle(cx, handle);
        }
        cx.update_window(handle, |_, window, cx| {
            assert_eq!(region(&ws, window, cx), Some(Region::MenuBar));
            window.press("enter", cx);
        })
        .unwrap();
        settle(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            for _ in 0..downs {
                window.press("down", cx);
            }
            window.press("enter", cx);
        })
        .unwrap();
        settle(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            assert!(window.has_active_dialog(cx), "item {downs} opens a dialog");
            if typed {
                window.input("region", cx);
            }
        })
        .unwrap();
        settle(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            if typed && downs == 1 {
                assert_eq!(
                    shortcut_rows(window),
                    ["Next region, F6", "Previous region, Shift+F6"],
                    "typing reaches the search"
                );
            }
            window.press("escape", cx);
        })
        .unwrap();
        settle(cx, handle);
        if downs == 3 {
            // The palette's first Esc clears what was typed, so it is still
            // open only if the typing reached it.
            cx.update_window(handle, |_, window, cx| {
                assert!(window.has_active_dialog(cx), "the palette took the typing");
                window.press("escape", cx);
            })
            .unwrap();
            settle(cx, handle);
        }
        cx.update_window(handle, |_, window, cx| {
            assert!(!window.has_active_dialog(cx), "Esc closes dialog {downs}");
            assert_eq!(region(&ws, window, cx), Some(Region::Drawing), "focus goes to the drawing, not nowhere");
        })
        .unwrap();
    }
}

/// At the smallest window (960 × 600) the whole sheet stays inside it:
/// gpui-kit moves a dialog up when it would not fit.
#[gpui_kit::test]
fn the_shortcut_sheet_fits_the_smallest_window(cx: &mut TestAppContext) {
    let (handle, _) = open_in(cx, keyed_menus(), size(px(960.), px(600.)));
    cx.update_window(handle, |_, window, cx| window.press("f1", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, _| {
        let bottom = window
            .elements()
            .into_iter()
            .filter(
                |e| matches!(e.path().last(), Some(gpui_kit::ElementId::NamedInteger(name, _)) if name == "shortcut"),
            )
            .filter(|e| e.visible())
            .map(|e| e.bounds().bottom())
            .fold(px(0.), |a, b| a.max(b));
        assert!(bottom > px(0.), "rows are shown");
        assert!(bottom <= window.viewport_size().height, "the sheet ends at {bottom:?}, inside the window");
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_status_bar_zoom_opens_the_zoom_commands(cx: &mut TestAppContext) {
    let (handle, ws) = open(cx);
    let before = cx.update_window(handle, |_, window, _| zoom(window)).unwrap();
    cx.update_window(handle, |_, window, cx| window.click("status-zoom", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(
            menu_items(window),
            ["Zoom in", "Zoom out", "Zoom to main content", "Zoom extents", "Previous view (off)", "Next view (off)",]
        );
        window.press("down", cx);
        window.press("enter", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert!(menu_items(window).is_empty(), "the menu closed");
        assert_ne!(zoom(window), before, "a zoom command ran");
        assert_eq!(region(&ws, window, cx), Some(Region::Drawing), "the drawing has the keyboard again");
        window.click("status-zoom", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, _| {
        let items = menu_items(window);
        assert!(items.contains(&"Previous view".to_string()), "there is a view to go back to: {items:?}");
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_title_shows_the_full_path_on_hover(cx: &mut TestAppContext) {
    let (handle, _) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        assert!(window.try_find("title-path").is_none(), "no tooltip before hovering");
        window.hover("window-title", cx);
    })
    .unwrap();
    // Tooltips wait half a second.
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx, handle);
    cx.update_window(handle, |_, window, _| {
        let tip = window.try_find("title-path").expect("the tooltip shows");
        assert_eq!(tip.label().map(|l| l.to_string()), Some(plan_path().display().to_string()));
    })
    .unwrap();
}

/// The plan, with two SHX fonts missing that 30 of its texts use.
fn plan_missing_fonts() -> Drawing {
    let mut drawing = plan();
    drawing.report.missing_fonts = vec![
        MissingFont { name: "xarb.shx".into(), texts: 28, ..Default::default() },
        MissingFont { name: "romans.shx".into(), texts: 2, ..Default::default() },
    ];
    drawing
}

/// A new folder holding these (empty) files.
fn folder_with(name: &str, files: &[&str]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("etk-ui-fonts-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for file in files {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"").unwrap();
    }
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Answer the folder prompt the app is showing.
fn choose_folder(cx: &mut TestAppContext, dir: &std::path::Path) {
    cx.run_until_parked();
    assert!(cx.did_prompt_for_paths(), "a folder prompt opened");
    cx.simulate_path_prompt_response(|options| {
        assert!(options.directories && !options.files, "it asks for a folder");
        Some(vec![dir.to_path_buf()])
    });
    cx.run_until_parked();
}

fn banner(window: &mut Window) -> String {
    window.try_find("banner-text").and_then(|b| b.label().map(|l| l.to_string())).unwrap_or_default()
}

#[gpui_kit::test]
fn missing_fonts_lead_to_choosing_a_fonts_folder(cx: &mut TestAppContext) {
    let (handle, workspace) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |ws, cx| ws.open_drawing(plan_missing_fonts(), window, cx));
        window.render_frame(cx);
        assert_eq!(
            banner(window),
            "2 SHX fonts are missing, so 30 texts use a stand-in font; Arabic may show as Latin letters."
        );
        window.click("choose-fonts", cx);
    })
    .unwrap();

    // A folder without them changes nothing and isn't kept.
    let elsewhere = folder_with("elsewhere", &["other.shx"]);
    choose_folder(cx, &elsewhere);
    cx.update(|cx| assert!(persist::state(cx).unwrap().font_dirs.is_empty(), "not kept"));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(banner(window).starts_with("2 SHX fonts"), "the drawing wasn't reopened: {}", banner(window));
        // The Issues panel says what each font changes, and offers the same.
        window.press("ctrl-j", cx);
        window.render_frame(cx);
        let first = window.find(("issue", 0usize)).label().map(|l| l.to_string());
        assert_eq!(first.as_deref(), Some("SHX font xarb.shx not found: 28 texts drawn in a stand-in font"));
        window.click("issues-choose-fonts", cx);
    })
    .unwrap();

    // A folder with one of them, in a subfolder and in other letter case,
    // is kept and the drawing reopens (the test plan's file is gone, so
    // reopening it ends in "Can't open").
    let office = folder_with("office", &["AutoCAD 2024/Fonts/XARB.SHX"]);
    choose_folder(cx, &office);
    cx.update(|cx| assert_eq!(persist::state(cx).unwrap().font_dirs, vec![office.clone()]));
    wait_for(cx, handle, "the drawing to reopen", |window| banner(window).starts_with("Can't open plan.dwg"));

    // With no drawing open, the folder is kept for the next one.
    cx.update_window(handle, |_, window, cx| {
        window.press("ctrl-w", cx);
        window.dispatch_action(Box::new(ChooseFontsFolder), cx);
    })
    .unwrap();
    choose_folder(cx, &elsewhere);
    cx.update(|cx| assert_eq!(persist::state(cx).unwrap().font_dirs, vec![elsewhere.clone(), office.clone()]));
    for dir in [elsewhere, office] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// Two rooms side by side in millimetres, 4 × 3 m and 6 × 3 m, tagged on an
/// area layer, and a tag with no room around it.
fn rooms_plan() -> Drawing {
    let mut drawing = Drawing::from_polylines(
        &[("A-WALL", [255, 255, 255]), ("A-AREA-IDEN", [255, 255, 255])],
        &[
            (0, vec![[0.0, 0.0], [10_000.0, 0.0], [10_000.0, 3_000.0], [0.0, 3_000.0], [0.0, 0.0]]),
            (0, vec![[4_000.0, 0.0], [4_000.0, 3_000.0]]),
        ],
    )
    .with_labels(&[
        (1, "G-1", [2_000.0, 1_500.0], 300.0),
        (1, "G-2", [7_000.0, 1_500.0], 300.0),
        (1, "مستودع", [9_000.0, 5_000.0], 300.0),
    ]);
    // Its own path, so the test plan's remembered view isn't restored for it.
    drawing.path = std::env::temp_dir().join("etk-ui-test-moved-away").join("rooms.dwg");
    drawing
}

fn label_of(window: &mut Window, id: impl Into<gpui_kit::ElementId>) -> String {
    window.try_find(id).and_then(|e| e.label().map(|l| l.to_string())).unwrap_or_default()
}

#[gpui_kit::test]
fn rooms_in_view_are_measured_listed_and_linked_to_the_plan(cx: &mut TestAppContext) {
    let (handle, ws) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_drawing(rooms_plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        window.press("ctrl-r", cx);
    })
    .unwrap();
    wait_for(cx, handle, "the rooms", |window| !label_of(window, "rooms-summary").is_empty());
    cx.update_window(handle, |_, window, cx| {
        // Largest first; the unit is guessed from the tags (300 units tall).
        assert_eq!(label_of(window, "rooms-summary"), "2 rooms  30.00 m²");
        assert_eq!(label_of(window, ("room-row", 0usize)), "G-2: 18.00 m²");
        assert_eq!(label_of(window, ("room-row", 1usize)), "G-1: 12.00 m²");
        // The tag outside every room is listed, not dropped.
        assert_eq!(label_of(window, ("room-row", 2usize)), "مستودع: not measured, no closed outline around its tag");
        assert_eq!(label_of(window, "rooms-unit"), "1 unit = 1 mm (guessed)");
        let (unit, _) = ws.read(cx).measured_rooms(cx).unwrap();
        assert_eq!(unit, 0.001);

        // A click on the plan picks the room there: the middle of the view is in G-2.
        window.click("drawing-canvas", cx);
        assert_eq!(ws.read(cx).selected_room(cx).as_deref(), Some("G-2"));
    })
    .unwrap();
    // The table hears of the pick once the click is handled.
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        // A click in the table picks the room there, and the plan follows
        // without zooming; a double-click frames it.
        let zoom_before = zoom(window);
        window.click(("room-row", 0usize), cx);
        window.click(("room-row", 1usize), cx);
        window.render_frame(cx);
        assert_eq!(ws.read(cx).selected_room(cx).as_deref(), Some("G-1"));
        assert_eq!(zoom(window), zoom_before, "clicks on two rows don't zoom");
    })
    .unwrap();
    std::thread::sleep(Duration::from_millis(600));
    cx.update_window(handle, |_, window, cx| {
        let zoom_before = zoom(window);
        window.click(("room-row", 1usize), cx);
        window.render_frame(cx);
        assert_eq!(zoom(window), zoom_before, "nor do two slow clicks on one row");
        window.click(("room-row", 1usize), cx);
        window.render_frame(cx);
        assert_ne!(zoom(window), zoom_before, "a double-click zooms to the room");
        window.press("alt-left", cx);
        window.render_frame(cx);
        assert_eq!(zoom(window), zoom_before, "and Previous view goes back");

        // From the keyboard: F6 from the drawing reaches the table, which
        // follows what was picked on the plan (Down from G-2, its first row,
        // is G-1).
        window.click("drawing-canvas", cx);
        assert_eq!(ws.read(cx).selected_room(cx).as_deref(), Some("G-2"), "picked again on the plan");
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.press("f6", cx);
        assert_eq!(ws.read(cx).focused_region(window, cx), Some(Region::BottomPanel));
        assert_eq!(ws.read(cx).selected_room(cx).as_deref(), Some("G-2"));
        window.press("down", cx);
        assert_eq!(ws.read(cx).selected_room(cx).as_deref(), Some("G-1"));
        // Esc clears the selection and gives the drawing its focus back.
        window.press("escape", cx);
        assert_eq!(ws.read(cx).selected_room(cx), None);
        assert_eq!(ws.read(cx).focused_region(window, cx), Some(Region::Drawing));

        // A click on the plan outside every room clears the table as well:
        // back in the table, the selection starts again from the top.
        window.click(("room-row", 1usize), cx);
        window.click_at("drawing-canvas", gpui_kit::point(px(5.), px(5.)), cx);
        assert_eq!(ws.read(cx).selected_room(cx), None);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.press("f6", cx);
        assert_eq!(ws.read(cx).focused_region(window, cx), Some(Region::BottomPanel));
        assert_eq!(ws.read(cx).selected_room(cx).as_deref(), Some("G-2"));

        // Another unit measures again where the last detection looked.
        window.dispatch_action(Box::new(etk_viewer::RoomsInCentimetres), cx);
    })
    .unwrap();
    wait_for(cx, handle, "the rooms in centimetres", |window| {
        label_of(window, "rooms-summary") == "2 rooms  3,000.00 m²"
    });
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(label_of(window, "rooms-unit"), "1 unit = 1 cm");
        window.dispatch_action(Box::new(etk_viewer::GuessRoomsUnit), cx);
    })
    .unwrap();
    wait_for(cx, handle, "the guessed unit again", |window| label_of(window, "rooms-summary") == "2 rooms  30.00 m²");

    // Export: the save dialog suggests a name beside the drawing; the sheet is written.
    let out = std::env::temp_dir().join(format!("etk-ui-rooms-{}.xlsx", std::process::id()));
    cx.update_window(handle, |_, window, cx| window.press("ctrl-shift-e", cx)).unwrap();
    cx.run_until_parked();
    assert!(cx.did_prompt_for_new_path(), "a save dialog opened");
    cx.simulate_new_path_selection(|_| Some(out.clone()));
    let start = Instant::now();
    while !out.exists() {
        cx.run_until_parked();
        assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for the export");
        std::thread::sleep(Duration::from_millis(10));
    }
    let bytes = std::fs::read(&out).unwrap();
    assert_eq!(&bytes[..2], b"PK", "an xlsx is a zip file");
    std::fs::remove_file(&out).unwrap();
}

#[gpui_kit::test]
fn detecting_rooms_where_there_are_none_says_what_is_missing(cx: &mut TestAppContext) {
    let (handle, _) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        // Before detecting: what to do first.
        window.press("ctrl-j", cx);
        window.render_frame(cx);
        window.dispatch_action(Box::new(DetectRooms), cx);
    })
    .unwrap();
    // The test plan's short diagonal lines close nothing, and it has no tags.
    wait_for(cx, handle, "the result", |window| !label_of(window, "rooms-note").is_empty());
    cx.update_window(handle, |_, window, _| {
        assert_eq!(label_of(window, "rooms-note"), "No closed rooms in view.");
        assert!(window.try_find("rooms-export").is_some(), "export is offered but unavailable");
    })
    .unwrap();
}
