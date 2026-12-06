//! The viewer in a headless window, driven through real input events.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use etk_drawing::Drawing;
use etk_viewer::{Region, Workspace, persist};
use gpui_kit::component::{GlobalState, WindowExt as _, menu::AppMenuBar};
use gpui_kit::test::{ClickOptions, TestQueryExt as _, TestWindowExt};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Entity, Menu, MenuItem, MouseButton, Role, ScrollDelta,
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
    // Tiles render on rayon's threads, so finished tiles wake the UI from
    // outside the test scheduler. The checks below do not depend on that timing.
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        // Remembered for this test only; nothing is read from or written to disk.
        persist::init_in_memory(cx);
        etk_viewer::init(cx);
    });
    let (handle, workspace) = cx.update(|cx| {
        let menu_bar = AppMenuBar::new(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(1000.), px(700.))))),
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
