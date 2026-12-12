//! The viewer in a headless window, driven through real input events.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use etk_drawing::{Drawing, MissingFont, Rect};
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

/// The output of a task the executor has already run to the end, such as
/// opening a window after `run_until_parked` (as gpui-kit's own tests do).
fn ready<T: 'static>(task: gpui_kit::Task<T>) -> T {
    use std::future::Future as _;
    let mut task = std::pin::pin!(task);
    match task.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
        std::task::Poll::Ready(output) => output,
        std::task::Poll::Pending => panic!("the task has not finished; run the executor first"),
    }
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
    open_remembering(cx, menus, window_size, |_| {})
}

/// `open_in`, with the app remembering what `remember` sets.
fn open_remembering(
    cx: &mut TestAppContext,
    menus: Vec<OwnedMenu>,
    window_size: gpui_kit::Size<gpui_kit::Pixels>,
    remember: impl FnOnce(&mut persist::State),
) -> (AnyWindowHandle, Entity<Workspace>) {
    // Tiles render on rayon's threads, so finished tiles wake the UI from
    // outside the test scheduler. The checks below do not depend on that timing.
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        // Remembered for this test only; nothing is read from or written to disk.
        persist::init_in_memory(cx);
        persist::update(cx, remember);
        etk_viewer::init(cx);
        GlobalState::global_mut(cx).set_app_menus(menus);
    });
    let opening = cx.update(|cx| {
        let menu_bar = AppMenuBar::new(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), window_size))),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(menu_bar, window, cx)))
    });
    // The window opens on the executor (gpui-kit 0.13).
    cx.run_until_parked();
    let (handle, workspace) = ready(opening).expect("open test window");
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
    wait_until(cx, handle, what, |window, _| done(window));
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

/// `plan` as a file saved zoomed in on one corner, with Furniture frozen,
/// as D01 opens on a detail with a layer frozen.
fn saved_plan() -> Drawing {
    let mut drawing = plan();
    drawing.saved_view = Some(Rect::new([0.0, 0.0], [200.0, 200.0]));
    drawing.layers[1].frozen = true;
    drawing.path = std::env::temp_dir().join("etk-ui-test-moved-away").join("saved plan.dwg");
    drawing
}

#[gpui_kit::test]
fn layers_and_view_changed_last_time_have_a_way_back(cx: &mut TestAppContext) {
    let (handle, ws) = open(cx);
    let view = |cx: &mut TestAppContext| cx.update(|cx| ws.read(cx).view_rect(cx)).unwrap();
    let on = |cx: &mut TestAppContext, layer: usize| cx.update(|cx| ws.read(cx).is_layer_on(layer, cx)).unwrap();
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_drawing(saved_plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    let first = view(cx);
    assert!(!on(cx, 1), "frozen in the file, so off");
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(zoom(window), "100%");
        assert!(window.try_find("layers-changed").is_none() && window.try_find("status-layers-changed").is_none());
        // Exploring: Walls off, Furniture on, the main content in view.
        window.click(("layer-on", 0usize), cx);
        window.render_frame(cx);
        assert_eq!(label_of(window, "layers-changed"), "Layers changed: 1 off");
        window.click(("layer-on", 1usize), cx);
        window.press("ctrl-0", cx);
        window.render_frame(cx);
        assert_eq!(label_of(window, "layers-changed"), "Layers changed: 1 off, 1 on");
        window.press("ctrl-w", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Next time, it opens as it was left, and says so.
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_drawing(saved_plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        assert_ne!(zoom(window), "100%");
        assert_eq!(label_of(window, "layers-changed"), "Layers changed: 1 off, 1 on");
        assert_eq!(label_of(window, "status-layers-changed"), "Layers changed: 1 off, 1 on");
        // One click for the layers.
        window.click("status-reset-layers", cx);
        window.render_frame(cx);
        assert!(window.try_find("layers-changed").is_none() && window.try_find("status-layers-changed").is_none());
        // The zoom menu for the view.
        window.click("status-zoom", cx);
    })
    .unwrap();
    assert!(on(cx, 0) && !on(cx, 1), "as in the file");
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| click_label(window, "Back to opening view", cx)).unwrap();
    settle(cx, handle);
    assert_eq!(view(cx), first, "the screen it first opened on");
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(zoom(window), "100%");
        // Both can be taken back.
        window.press("ctrl-z", cx);
        window.press("alt-left", cx);
        window.render_frame(cx);
        assert_ne!(zoom(window), "100%");
    })
    .unwrap();
    assert!(!on(cx, 0) && on(cx, 1), "Ctrl+Z turns them back");
}

#[gpui_kit::test]
fn back_to_opening_view_comes_back_whole_at_100_percent_or_under(cx: &mut TestAppContext) {
    let (handle, ws) = open(cx);
    let view = |cx: &mut TestAppContext| cx.update(|cx| ws.read(cx).view_rect(cx)).unwrap();
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_drawing(saved_plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    let first = view(cx);
    // Elsewhere, in a window of this size, then back: the zoom it shows.
    let back_in = |cx: &mut TestAppContext, width: f32, height: f32| {
        cx.simulate_window_resize(handle, size(px(width), px(height)));
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.press("ctrl-0", cx);
            window.dispatch_action(Box::new(etk_viewer::BackToOpeningView), cx);
        })
        .unwrap();
        settle(cx, handle);
        cx.update_window(handle, |_, window, _| zoom(window)).unwrap()
    };
    // The file's own view is 200 units square.
    let whole = |r: Rect| r.min[0] <= 0.0 && r.min[1] <= 0.0 && r.max[0] >= 200.0 && r.max[1] >= 200.0;
    // In a larger window, at 100% with more around it.
    assert_eq!(back_in(cx, 1400.0, 900.0), "100%");
    let shown = view(cx);
    assert!(whole(shown) && shown.width() > first.width() && shown.height() > first.height(), "{shown:?} {first:?}");
    // In one a little smaller, still at 100%: it fits, with less around it.
    assert_eq!(back_in(cx, 990.0, 695.0), "100%");
    assert!(whole(view(cx)), "{:?}", view(cx));
    // In a much smaller one, whole, under 100%.
    let under = back_in(cx, 960.0, 600.0);
    assert!(under.trim_end_matches('%').parse::<f64>().unwrap() < 100.0, "{under}");
    assert!(whole(view(cx)), "{:?}", view(cx));
    // In the size it opened at, the first screen.
    assert_eq!(back_in(cx, 1000.0, 700.0), "100%");
    assert_eq!(view(cx), first);
}

#[gpui_kit::test]
fn reset_layers_runs_from_the_menus_and_ends_isolate(cx: &mut TestAppContext) {
    let (handle, ws) = open(cx);
    let on = |cx: &mut TestAppContext| cx.update(|cx| (ws.read(cx).is_layer_on(0, cx), ws.read(cx).is_layer_on(1, cx)));
    // The drawing's menu, then a layer's: with a layer turned off and
    // another isolated, each offers Reset layers, which turns every layer
    // as the file has it (Unisolate would leave Furniture off) and ends
    // Isolate too.
    for (menu, row) in [("drawing", None), ("layer", Some(1usize))] {
        cx.update_window(handle, |_, window, cx| window.click(("layer-on", 1usize), cx)).unwrap();
        settle(cx, handle);
        cx.update_window(handle, |_, window, cx| window.click(("layer", 0usize), cx)).unwrap();
        settle(cx, handle);
        cx.update_window(handle, |_, window, cx| window.dispatch_action(Box::new(etk_viewer::IsolateLayer), cx))
            .unwrap();
        settle(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            assert!(window.try_find("unisolate").is_some());
            // The Layers panel offers Unisolate instead; the status bar says what changed.
            assert!(window.try_find("layers-changed").is_none(), "{menu}");
            assert_eq!(label_of(window, "status-layers-changed"), "Layers changed: 1 off");
            match row {
                None => window.right_click("drawing-canvas", cx),
                Some(row) => window.right_click(("layer", row), cx),
            }
        })
        .unwrap();
        settle(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            let items = menu_items(window);
            assert!(items.contains(&"Reset layers".to_string()), "{menu}: {items:?}");
            click_menu_item(window, "Reset layers", cx);
        })
        .unwrap();
        settle(cx, handle);
        cx.update_window(handle, |_, window, _| {
            assert!(window.try_find("unisolate").is_none(), "{menu}: Isolate ends with it");
            assert!(window.try_find("status-layers-changed").is_none(), "{menu}");
        })
        .unwrap();
        assert_eq!(on(cx), (Some(true), Some(true)), "{menu}");
    }

    // A tool's prompt takes the status bar's place; the notice comes back after it.
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_drawing(two_copies_plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        window.press("ctrl-r", cx);
    })
    .unwrap();
    wait_for(cx, handle, "the rooms", |window| label_of(window, "rooms-summary") == "4 rooms  60.00 m²");
    cx.update_window(handle, |_, window, cx| window.click(("layer-on", 1usize), cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(label_of(window, "status-layers-changed"), "Layers changed: 1 off");
        window.press("ctrl-shift-d", cx);
        window.render_frame(cx);
        assert!(label_of(window, "tool-prompt").starts_with("Draw boundary"));
        assert!(window.try_find("status-layers-changed").is_none(), "the prompt has the room");
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("tool-prompt").is_none());
        assert_eq!(label_of(window, "status-layers-changed"), "Layers changed: 1 off");
    })
    .unwrap();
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
        // With the bottom panel closed, F6 wraps from the drawing to the menu bar.
        window.press("ctrl-j", cx);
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
        assert_eq!(region(&ws, window, cx), Some(Region::BottomPanel), "an open bottom panel joins the cycle");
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
                "Back to opening view",
                "Previous view (off)",
                "Next view (off)",
                "Undo (off)",
                "Redo (off)",
                "Unisolate layers (off)",
                "Reset layers (off)",
            ],
            "nothing to go back to, undo, unisolate or reset yet"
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
            [
                "Turn layer off",
                "Isolate layer",
                "Unisolate layers (off)",
                "Reset layers (off)",
                "Read room names from layer",
                "Undo (off)",
                "Redo (off)"
            ]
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

#[gpui_kit::test]
fn whats_new_opens_from_the_help_menu_and_enter_closes_it(cx: &mut TestAppContext) {
    let help = Menu::new("Help").items([MenuItem::action("What's new", etk_viewer::ShowWhatsNew)]);
    let (handle, ws) = open_with_menus(cx, vec![help.owned()]);
    // Keyboard into the menu bar, open Help, pick the item.
    for _ in 0..4 {
        if cx.update_window(handle, |_, window, cx| region(&ws, window, cx)).unwrap() == Some(Region::MenuBar) {
            break;
        }
        cx.update_window(handle, |_, window, cx| window.press("f6", cx)).unwrap();
        settle(cx, handle);
    }
    cx.update_window(handle, |_, window, cx| window.press("enter", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.press("down", cx);
        window.press("enter", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert!(window.has_active_dialog(cx));
        // The newest version is the one running, and says what it changed.
        let said = label_of(window, ("whats-new", 0usize));
        assert!(said.starts_with(&format!("Version {}. ", env!("CARGO_PKG_VERSION"))), "{said}");
        assert!(said.contains("Typed prices stay."), "{said}");
        assert_eq!(window.try_find("close-whats-new").and_then(|e| e.focused()), Some(true), "Close has focus");
        window.press("enter", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| assert!(!window.has_active_dialog(cx))).unwrap();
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
            [
                "Zoom in",
                "Zoom out",
                "Zoom to main content",
                "Zoom extents",
                "Back to opening view",
                "Previous view (off)",
                "Next view (off)",
            ]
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
        // The Issues panel says what each font changes, and offers the same.
        window.click("show-issues", cx);
        window.render_frame(cx);
        let first = window.find(("issue", 0usize)).label().map(|l| l.to_string());
        assert_eq!(first.as_deref(), Some("SHX font xarb.shx not found: 28 texts drawn in a stand-in font"));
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
        // The note saying so is still sliding in over the end of the banner
        // (test time stands still), so the Issues panel's button this time.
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
        // Above the rooms, and in view with the Rooms panel open in the
        // smallest window.
        (1, "مستودع", [9_000.0, 3_600.0], 300.0),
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
        assert_eq!(label_of(window, "rooms-hint"), "Zoom to one floor, with no other plan in view, then press Ctrl+R.");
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

#[gpui_kit::test]
fn rooms_are_measured_in_what_stays_in_view_once_their_panel_opens(cx: &mut TestAppContext) {
    let (handle, ws) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_drawing(rooms_plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        // The Rooms panel is open at the start; closed, the drawing shows more.
        window.press("ctrl-j", cx);
    })
    .unwrap();
    settle(cx, handle);
    let before = cx.update(|cx| ws.read(cx).view_rect(cx)).unwrap();
    cx.update_window(handle, |_, window, cx| window.press("ctrl-r", cx)).unwrap();
    wait_for(cx, handle, "the rooms", |window| !label_of(window, "rooms-summary").is_empty());
    settle(cx, handle);
    let (measured, after) = cx.update(|cx| (ws.read(cx).measured_area(cx), ws.read(cx).view_rect(cx)));
    let (measured, after) = (measured.unwrap(), after.unwrap());
    assert!(after.height() < before.height() * 0.8, "the panel opened below the drawing: {before:?} {after:?}");
    // What was measured is what stays in view, to a pixel.
    let width = cx.update_window(handle, |_, window, _| window.find("drawing-canvas").bounds().size.width).unwrap();
    let pixel = after.width() / f64::from(f32::from(width));
    for (m, a) in [(measured.min, after.min), (measured.max, after.max)] {
        assert!((m[0] - a[0]).abs() <= pixel && (m[1] - a[1]).abs() <= pixel, "{measured:?} {after:?}");
    }
    // With the panel open, Ctrl+R measures the view as it is.
    cx.update_window(handle, |_, window, cx| window.press("ctrl-r", cx)).unwrap();
    wait_until(cx, handle, "the view as it is", |_, cx| ws.read(cx).measured_area(cx) == Some(after));
}

/// Two copies of `rooms_plan`'s two rooms, 10 m apart, as a take-off sheet
/// draws one floor several times.
fn two_copies_plan() -> Drawing {
    let copy = |x: f64| {
        [
            (0, vec![[x, 0.0], [x + 10_000.0, 0.0], [x + 10_000.0, 3_000.0], [x, 3_000.0], [x, 0.0]]),
            (0, vec![[x + 4_000.0, 0.0], [x + 4_000.0, 3_000.0]]),
        ]
    };
    let lines: Vec<_> = copy(0.0).into_iter().chain(copy(20_000.0)).collect();
    let mut drawing = Drawing::from_polylines(&[("A-WALL", [255, 255, 255]), ("A-AREA-IDEN", [255, 255, 255])], &lines)
        .with_labels(&[
            (1, "G-1", [2_000.0, 1_500.0], 300.0),
            (1, "G-2", [7_000.0, 1_500.0], 300.0),
            (1, "G-1", [22_000.0, 1_500.0], 300.0),
            (1, "G-2", [27_000.0, 1_500.0], 300.0),
        ]);
    drawing.path = std::env::temp_dir().join("etk-ui-test-moved-away").join("two copies.dwg");
    drawing
}

#[gpui_kit::test]
fn a_room_setup_counts_on_the_floor_it_was_drawn_on(cx: &mut TestAppContext) {
    use etk_rooms::boq::{Saved, Setup, Tag};
    // A 1.5 × 2 m carpet outline and its tag, drawn in the left copy's G-2.
    let path = scratch("one-floor").join("two copies room setup.json");
    let outline = vec![[5_000.0, 500.0], [6_500.0, 500.0], [6_500.0, 2_500.0], [5_000.0, 2_500.0], [5_000.0, 500.0]];
    let tag = Tag { number: "C-1".into(), name: String::new(), at: [5_750.0, 1_500.0] };
    Saved { setup: Setup { boundaries: vec![outline], tags: vec![tag], ..Setup::default() }, drawing: None }
        .write(&path)
        .unwrap();
    let (handle, ws) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_drawing(two_copies_plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        ws.update(cx, |ws, cx| ws.open_room_setup_from(path.clone(), window, cx));
    })
    .unwrap();
    wait_until(cx, handle, "the setup", |_, cx| ws.read(cx).room_setup(cx).is_some_and(|s| s.tags.len() == 1));
    // The rooms measured with one part of the sheet in view, in cm².
    let rooms_in = |cx: &mut TestAppContext, part: Rect| {
        cx.update_window(handle, |_, window, cx| {
            ws.update(cx, |ws, cx| ws.show_part(part, cx));
            window.render_frame(cx);
            window.press("ctrl-r", cx);
        })
        .unwrap();
        let x = part.center()[0];
        wait_until(cx, handle, "the rooms", |_, cx| {
            ws.read(cx).measured_area(cx).is_some_and(|a| a.min[0] < x && x < a.max[0])
        });
        let (_, rooms) = cx.update(|cx| ws.read(cx).measured_rooms(cx)).unwrap();
        let mut rooms: Vec<(String, i64)> = rooms.into_iter().map(|(n, a)| (n, (a * 100.0).round() as i64)).collect();
        rooms.sort();
        rooms
    };
    let right = Rect::new([19_000.0, -1_000.0], [31_000.0, 4_000.0]);
    let right_rooms = rooms_in(cx, right);
    assert_eq!(right_rooms, [("G-1".into(), 1_200), ("G-2".into(), 1_800)], "nothing of the other copy's setup");
    let left = Rect::new([-1_000.0, -1_000.0], [11_000.0, 4_000.0]);
    let left_rooms = rooms_in(cx, left);
    assert_eq!(left_rooms, [("C-1".into(), 300), ("G-1".into(), 1_200), ("G-2".into(), 1_500)]);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[gpui_kit::test]
fn a_space_the_engineer_tagged_beside_the_drawings_tag_isnt_another_copy(cx: &mut TestAppContext) {
    use etk_rooms::boq::{Saved, Setup, Tag};
    // The drawing writes S-1 beside the left copy, outside every closed
    // outline; the engineer draws the store in G-2 and tags it S-1.
    let path = scratch("own-tag").join("two copies room setup.json");
    let outline = vec![[5_000.0, 500.0], [6_500.0, 500.0], [6_500.0, 2_500.0], [5_000.0, 2_500.0], [5_000.0, 500.0]];
    let tag = Tag { number: "S-1".into(), name: String::new(), at: [5_750.0, 1_500.0] };
    Saved { setup: Setup { boundaries: vec![outline], tags: vec![tag], ..Setup::default() }, drawing: None }
        .write(&path)
        .unwrap();
    let (handle, ws) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        let drawing = two_copies_plan().with_labels(&[(1, "S-1", [12_000.0, 1_500.0], 300.0)]);
        ws.update(cx, |ws, cx| ws.open_drawing(drawing, window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        ws.update(cx, |ws, cx| ws.open_room_setup_from(path.clone(), window, cx));
    })
    .unwrap();
    wait_until(cx, handle, "the setup", |_, cx| ws.read(cx).room_setup(cx).is_some_and(|s| s.tags.len() == 1));
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.show_part(Rect::new([-1_000.0, -1_000.0], [13_000.0, 4_000.0]), cx));
        window.render_frame(cx);
        window.press("ctrl-r", cx);
    })
    .unwrap();
    wait_for(cx, handle, "the rooms", |window| label_of(window, "rooms-summary") == "3 rooms  30.00 m²");
    cx.update_window(handle, |_, window, cx| {
        let repeated = window.try_find("rooms-repeated").map(|_| label_of(window, "rooms-repeated"));
        assert_eq!(repeated, None, "S-1 is one store");
        // Nor does the workbook, here the rooms' alone (no room types yet).
        window.press("ctrl-shift-e", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(cx.did_prompt_for_new_path(), "export goes straight to the save dialog");
    let out = std::env::temp_dir().join(format!("etk-ui-own-tag-{}.xlsx", std::process::id()));
    cx.simulate_new_path_selection(|_| Some(out.clone()));
    let book = exported_xml(cx, &out);
    std::fs::remove_file(&out).unwrap();
    assert!(book.contains("S-1") && !book.contains("تنبيه"), "S-1 is one store");
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

/// Every part of the workbook exported to `out` as text, once it is written.
fn exported_xml(cx: &mut TestAppContext, out: &std::path::Path) -> String {
    let start = Instant::now();
    loop {
        cx.run_until_parked();
        if let Ok(bytes) = std::fs::read(out)
            && let Ok(mut zip) = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        {
            let mut text = String::new();
            for i in 0..zip.len() {
                std::io::Read::read_to_string(&mut zip.by_index(i).unwrap(), &mut text).unwrap();
            }
            return text;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for the export");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui_kit::test]
fn room_numbers_found_twice_are_flagged_and_asked_about_before_export(cx: &mut TestAppContext) {
    let (handle, ws) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_drawing(two_copies_plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        window.press("ctrl-r", cx);
    })
    .unwrap();
    wait_for(cx, handle, "the rooms", |window| !label_of(window, "rooms-summary").is_empty());
    cx.update_window(handle, |_, window, _| {
        // Both copies are measured, and the panel says what that means.
        assert_eq!(label_of(window, "rooms-summary"), "4 rooms  60.00 m²");
        assert_eq!(
            label_of(window, "rooms-repeated"),
            "G-1 and G-2 appear twice: another copy of this floor was in view. Zoom to one copy, then press Ctrl+R."
        );
    })
    .unwrap();

    // Export asks first; Cancel is the default.
    cx.update_window(handle, |_, window, cx| window.press("ctrl-shift-e", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert!(window.has_active_dialog(cx), "export asks first");
        window.press("enter", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| assert!(!window.has_active_dialog(cx))).unwrap();
    assert!(!cx.did_prompt_for_new_path(), "Enter on Cancel exports nothing");

    // Export anyway, from the keyboard: the save dialog opens and the sheet is written.
    cx.update_window(handle, |_, window, cx| window.press("ctrl-shift-e", cx)).unwrap();
    settle(cx, handle);
    for _ in 0..8 {
        let there = cx
            .update_window(handle, |_, window, _| window.try_find("export-anyway").and_then(|e| e.focused()))
            .unwrap();
        if there == Some(true) {
            break;
        }
        cx.update_window(handle, |_, window, cx| window.press("tab", cx)).unwrap();
        settle(cx, handle);
    }
    cx.update_window(handle, |_, window, cx| window.press("enter", cx)).unwrap();
    cx.run_until_parked();
    assert!(cx.did_prompt_for_new_path(), "Export anyway opens the save dialog");
    let out = std::env::temp_dir().join(format!("etk-ui-repeats-{}.xlsx", std::process::id()));
    cx.simulate_new_path_selection(|_| Some(out.clone()));
    let book = exported_xml(cx, &out);
    std::fs::remove_file(&out).unwrap();
    // The numbers sit between direction marks, so they read in order.
    let book = book.replace(['\u{200E}', '\u{200F}'], "");
    assert!(book.contains("تنبيه: ظهرت أرقام الغرف G-1، G-2 مرتين"), "the workbook says it first");

    // Zoomed to one copy (a double-click frames a room), the rooms are
    // measured once and nothing is flagged; export goes straight to saving.
    cx.update_window(handle, |_, window, cx| {
        window.click(("room-row", 0usize), cx);
        window.click(("room-row", 0usize), cx);
        window.render_frame(cx);
        window.press("ctrl-r", cx);
    })
    .unwrap();
    wait_for(cx, handle, "one copy", |window| {
        let rooms = label_of(window, "rooms-summary");
        !rooms.is_empty() && !rooms.starts_with("4 rooms")
    });
    cx.update_window(handle, |_, window, cx| {
        assert!(window.try_find("rooms-repeated").is_none(), "nothing is flagged");
        window.press("ctrl-shift-e", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| assert!(!window.has_active_dialog(cx))).unwrap();
    assert!(cx.did_prompt_for_new_path(), "export goes straight to the save dialog");
    cx.simulate_new_path_selection(|_| None);
}

#[gpui_kit::test]
fn a_bill_with_room_numbers_found_twice_asks_once(cx: &mut TestAppContext) {
    use etk_rooms::boq::{Finish, Measure, RoomType, Saved, Setup};
    let dir = scratch("export-repeats");
    let path = dir.join("two copies room setup.json");
    let finishes = vec![Finish { item: "4-1 Tiles".into(), measure: Measure::Floor }];
    let mut setup = Setup { types: vec![RoomType { name: "Office".into(), finishes }], ..Setup::default() };
    setup.assign.insert("G-1".into(), "Office".into());
    Saved { setup, drawing: None }.write(&path).unwrap();
    let (handle, ws) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_drawing(two_copies_plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        ws.update(cx, |ws, cx| ws.open_room_setup_from(path.clone(), window, cx));
    })
    .unwrap();
    wait_until(cx, handle, "the setup", |_, cx| ws.read(cx).room_setup(cx).is_some_and(|s| s.types.len() == 1));
    cx.update_window(handle, |_, window, cx| window.press("ctrl-r", cx)).unwrap();
    wait_for(cx, handle, "the rooms", |window| !label_of(window, "rooms-summary").is_empty());

    // One dialog: the floor, the repeats first among what to check, and
    // Cancel as the default.
    cx.update_window(handle, |_, window, cx| window.press("ctrl-shift-e", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert!(window.has_active_dialog(cx));
        assert_eq!(
            label_of(window, ("export-check", 0usize)),
            "G-1 and G-2 appear twice: another copy of this floor was in view. Rooms may be counted twice."
        );
        assert!(window.try_find("export-floor").is_some(), "a bill still asks for its floor");
        assert!(window.try_find("export-anyway").is_some() && window.try_find("export-go").is_none());
        window.press("enter", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| assert!(!window.has_active_dialog(cx))).unwrap();
    assert!(!cx.did_prompt_for_new_path(), "Enter on Cancel exports nothing");

    // Export anyway… goes on to the save dialog, with no second question.
    cx.update_window(handle, |_, window, cx| window.press("ctrl-shift-e", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| window.click("export-anyway", cx)).unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| assert!(!window.has_active_dialog(cx))).unwrap();
    assert!(cx.did_prompt_for_new_path(), "Export anyway opens the save dialog");
    cx.simulate_new_path_selection(|_| None);

    // Without an item list, the dialog leads to importing one.
    cx.update_window(handle, |_, window, cx| window.press("ctrl-shift-e", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| window.click("export-import-list", cx)).unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| assert!(!window.has_active_dialog(cx))).unwrap();
    assert!(cx.did_prompt_for_paths(), "it asks for the office's workbook");
    cx.simulate_path_prompt_response(|_| None);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[gpui_kit::test]
fn exporting_over_a_priced_bill_keeps_what_was_typed(cx: &mut TestAppContext) {
    use etk_rooms::bill::{Cell, Options, Previous, RowKey};
    use etk_rooms::boq::{Finish, Measure, RoomType, Saved, Setup};
    use etk_rooms::previous::OldBill;
    let dir = scratch("export-over");
    let (setup_file, out, backups) = (dir.join("room setup.json"), dir.join("bill.xlsx"), dir.join("backups"));
    let finishes = vec![Finish { item: "1-1 Plaster".into(), measure: Measure::Floor }];
    let mut setup = Setup { types: vec![RoomType { name: "Office".into(), finishes }], ..Setup::default() };
    setup.assign.insert("G-2".into(), "Office".into());
    Saved { setup: setup.clone(), drawing: None }.write(&setup_file).unwrap();
    let (handle, ws) = open_rooms(cx);
    cx.update(|cx| persist::keep_backups_in(cx, backups.clone()));
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_room_setup_from(setup_file.clone(), window, cx));
    })
    .unwrap();
    wait_until(cx, handle, "the setup", |_, cx| ws.read(cx).quantities(cx).len() == 1);

    // The bill as the engineer left it in Excel: 1-1 priced at 25. It was
    // exported from this drawing, with these rooms in view.
    let drawing = rooms_plan().path.file_name().unwrap().to_string_lossy().to_string();
    let area = cx.update(|cx| ws.read(cx).measured_area(cx)).unwrap();
    let area = Some([area.min[0], area.min[1], area.max[0], area.max[1]]);
    let room = etk_rooms::Room { number: "G-2".into(), area_m2: 18.0, wall_m: 18.0, ..Default::default() };
    let found = etk_rooms::Found { rooms: vec![room], ..Default::default() };
    let priced = |source: &str| {
        let mut typed = Previous::default();
        typed.prices.insert(RowKey::of("1-1", "", "م2"), Cell::Number(25.0));
        let options = Options { source, area, ..Options::default() };
        etk_rooms::xlsx::bill_to_bytes(&found, &[], &setup, &typed, &options).unwrap()
    };
    let export = |cx: &mut TestAppContext, old: &[u8]| {
        std::fs::write(&out, old).unwrap();
        cx.update_window(handle, |_, window, cx| {
            window.clear_notifications(cx);
            ws.update(cx, |ws, cx| ws.export_rooms_to(out.clone(), window, cx));
        })
        .unwrap();
        // The file is replaced, then the note about it shows.
        wait_until(cx, handle, "the export", |window, _| {
            std::fs::read(&out).is_ok_and(|bytes| bytes != old) && window.try_find("show-in-folder").is_some()
        });
        let bytes = std::fs::read(&out).unwrap();
        let bill = OldBill::read(&mut etk_rooms::xlsx_read::open(&bytes).unwrap()).unwrap().unwrap();
        let said = cx.update_window(handle, |_, window, _| label_of(window, "export-kept")).unwrap();
        (bill.typed.prices.get(&RowKey::of("1-1", "", "م2")).cloned(), said)
    };
    let copies = || {
        let mut copies: Vec<PathBuf> = std::fs::read_dir(&backups).unwrap().map(|e| e.unwrap().path()).collect();
        copies.sort();
        copies
    };

    // Exported again over it, the price is still there, the old file was
    // copied first, and the note says what was kept.
    let old = priced(&drawing);
    let (price, said) = export(cx, &old);
    assert_eq!(price, Some(Cell::Number(25.0)));
    assert_eq!(said, "Kept 1 price from the old file.");
    assert_eq!(copies().len(), 1);
    assert_eq!(std::fs::read(&copies()[0]).unwrap(), old, "the copy is the old file");
    cx.update_window(handle, |_, window, _| assert!(window.try_find("show-old-copy").is_none())).unwrap();

    // A bill of another drawing under that name gives nothing, and says so
    // with the way to its copy.
    let other = priced("D02.dwg");
    let (price, said) = export(cx, &other);
    assert_eq!(price, None);
    assert_eq!(
        said,
        "The old file was exported from another drawing (D02.dwg); nothing was kept from it. A copy is in backups."
    );
    assert!(copies().iter().any(|copy| std::fs::read(copy).unwrap() == other));
    cx.update_window(handle, |_, window, _| assert!(window.try_find("show-old-copy").is_some())).unwrap();

    // When the copy can't be made, nothing is written.
    std::fs::remove_dir_all(&backups).unwrap();
    std::fs::write(&backups, "a file where the folder should be").unwrap();
    std::fs::write(&out, &old).unwrap();
    // The note about it takes the place of the last export's.
    cx.update_window(handle, |_, window, cx| {
        assert!(window.try_find("show-in-folder").is_some());
        ws.update(cx, |ws, cx| ws.export_rooms_to(out.clone(), window, cx));
    })
    .unwrap();
    wait_until(cx, handle, "the refusal", |window, _| window.try_find("show-in-folder").is_none());
    assert_eq!(std::fs::read(&out).unwrap(), old, "the priced bill is as it was");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[gpui_kit::test]
fn a_floor_exported_before_starts_from_its_last_bill(cx: &mut TestAppContext) {
    use etk_rooms::bill::{Cell, Options, Previous, RowKey};
    use etk_rooms::boq::{Finish, Measure, RoomType, Saved, Setup};
    use etk_rooms::previous::OldBill;
    let dir = scratch("export-floor");
    let (setup_file, ground, first) =
        (dir.join("room setup.json"), dir.join("bills").join("Ground.xlsx"), dir.join("First.xlsx"));
    std::fs::create_dir_all(ground.parent().unwrap()).unwrap();
    let finishes = vec![Finish { item: "1-1 Plaster".into(), measure: Measure::Floor }];
    let mut setup = Setup { types: vec![RoomType { name: "Office".into(), finishes }], ..Setup::default() };
    setup.assign.insert("G-2".into(), "Office".into());
    Saved { setup: setup.clone(), drawing: None }.write(&setup_file).unwrap();
    let (handle, ws) = open_rooms(cx);
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_room_setup_from(setup_file.clone(), window, cx));
    })
    .unwrap();
    wait_until(cx, handle, "the setup", |_, cx| ws.read(cx).quantities(cx).len() == 1);

    // Through the dialog to the save dialog, typing `floor` when given;
    // returns the folder the save dialog opened in.
    let export = |cx: &mut TestAppContext, floor: Option<&str>, to: &Path| {
        let old = std::fs::read(to).ok();
        cx.update_window(handle, |_, window, cx| window.press("ctrl-shift-e", cx)).unwrap();
        settle(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            assert!(window.has_active_dialog(cx));
            if let Some(floor) = floor {
                window.press("ctrl-a", cx);
                window.input(floor, cx);
            }
        })
        .unwrap();
        settle(cx, handle);
        cx.update_window(handle, |_, window, cx| window.press("enter", cx)).unwrap();
        cx.run_until_parked();
        assert!(cx.did_prompt_for_new_path());
        let mut folder = PathBuf::new();
        cx.simulate_new_path_selection(|proposed| {
            folder = proposed.to_path_buf();
            Some(to.to_path_buf())
        });
        wait_until(cx, handle, "the export", |_, _| std::fs::read(to).is_ok_and(|bytes| Some(&bytes) != old.as_ref()));
        settle(cx, handle);
        folder
    };
    let read = |file: &Path| {
        let bytes = std::fs::read(file).unwrap();
        OldBill::read(&mut etk_rooms::xlsx_read::open(&bytes).unwrap()).unwrap().unwrap()
    };
    let price = RowKey::of("1-1", "", "م2");
    let floor_of = |bill: &OldBill| bill.typed.header.clone().unwrap()[3].clone();

    // The first export is proposed where every new file is: beside the
    // drawing, or in Documents when its folder is gone, as here.
    let drawing = rooms_plan().path;
    let beside = export(cx, Some("Ground"), &ground);
    assert_ne!(beside, ground.parent().unwrap());
    assert_eq!(floor_of(&read(&ground)), Cell::text("Ground"));

    // The engineer prices it in Excel.
    let source = drawing.file_name().unwrap().to_string_lossy().to_string();
    let area = cx.update(|cx| ws.read(cx).measured_area(cx)).unwrap();
    let area = Some([area.min[0], area.min[1], area.max[0], area.max[1]]);
    let room = etk_rooms::Room { number: "G-2".into(), area_m2: 18.0, wall_m: 18.0, ..Default::default() };
    let found = etk_rooms::Found { rooms: vec![room], ..Default::default() };
    let mut typed = Previous::default();
    typed.prices.insert(price.clone(), Cell::Number(25.0));
    let options = Options { source: &source, floor: "Ground", area, ..Options::default() };
    std::fs::write(&ground, etk_rooms::xlsx::bill_to_bytes(&found, &[], &setup, &typed, &options).unwrap()).unwrap();

    // Exported again, the dialog has the floor's name already, and the
    // save dialog opens where that floor's bill went.
    assert_eq!(export(cx, None, &ground), ground.parent().unwrap());
    let again = read(&ground);
    assert_eq!(floor_of(&again), Cell::text("Ground"));
    assert_eq!(again.typed.prices.get(&price), Some(&Cell::Number(25.0)));

    // Under another floor's name it is a new bill, proposed like any new
    // file. It starts with the prices already typed for this drawing, and
    // the note says where they came from.
    assert_eq!(export(cx, Some("First"), &first), beside);
    let new = read(&first);
    assert_eq!(floor_of(&new), Cell::text("First"));
    assert_eq!(new.typed.prices.get(&price), Some(&Cell::Number(25.0)));
    cx.update_window(handle, |_, window, _| {
        assert_eq!(label_of(window, "export-kept"), "Took 1 price from Ground.xlsx, this drawing's last bill.");
    })
    .unwrap();

    // Both are remembered with the drawing, the newest first.
    cx.update(|cx| {
        let state = persist::state(cx).unwrap();
        let bills = &state.memory(&drawing).unwrap().bills;
        let floors: Vec<&str> = bills.iter().map(|b| b.floor.as_str()).collect();
        assert_eq!(floors, ["First", "Ground"]);
        assert_eq!(bills[1].file, ground);
    });
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Click the element labelled `label` (a tab, a menu item) at its centre.
fn click_label(window: &mut Window, label: &str, cx: &mut App) {
    use gpui_kit::test::TestEventExt as _;
    let b = window.find_by_label(label).bounds();
    let at = b.center();
    window.pointer_move(at, None, cx);
    window.pointer_down(at, MouseButton::Left, cx);
    window.pointer_up(at, MouseButton::Left, cx);
}

/// Click the open menu's item labelled `label`.
fn click_menu_item(window: &mut Window, label: &str, cx: &mut App) {
    use gpui_kit::test::TestEventExt as _;
    let items = window.find_all_by_role(Role::MenuItem);
    let item = items.iter().find(|e| e.label() == Some(label)).unwrap_or_else(|| panic!("no menu item {label}"));
    let at = item.bounds().center();
    window.pointer_move(at, None, cx);
    window.pointer_down(at, MouseButton::Left, cx);
    window.pointer_up(at, MouseButton::Left, cx);
}

/// Click the plan at a drawing point.
fn click_plan(window: &mut Window, ws: &Entity<Workspace>, p: [f64; 2], cx: &mut App) {
    let offset = ws.read(cx).plan_offset(p, cx).expect("the canvas has a camera");
    window.click_at("drawing-canvas", offset, cx);
}

#[gpui_kit::test]
fn rooms_get_types_boundaries_and_tags_and_count_towards_items(cx: &mut TestAppContext) {
    let (handle, ws) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_drawing(rooms_plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        window.press("ctrl-r", cx);
    })
    .unwrap();
    wait_for(cx, handle, "the rooms", |window| !label_of(window, "rooms-summary").is_empty());

    // A room type with two finishes, from the keyboard where it can be.
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_action(Box::new(etk_viewer::AddRoomType), cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(label_of(window, ("room-type-row", 0usize)), "Room type 1: 0 rooms");
        // The new type's name has the cursor.
        window.press("ctrl-a", cx);
        window.input("Office", cx);
    })
    .unwrap();
    // Each step settles, as real input does between events.
    let step = |cx: &mut TestAppContext, f: &dyn Fn(&mut Window, &mut App)| {
        cx.update_window(handle, |_, window, cx| f(window, cx)).unwrap();
        settle(cx, handle);
    };
    step(cx, &|window, cx| window.click("add-finish", cx));
    step(cx, &|window, cx| window.input("3-1 Gypsum ceiling", cx));
    step(cx, &|window, cx| window.click("add-finish", cx));
    step(cx, &|window, cx| window.input("1-1 Plaster", cx));
    step(cx, &|window, cx| window.click(("finish-measure", 1usize), cx));
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(menu_items(window), ["Floor area", "Ceiling area", "Walls × height", "Wall length"]);
        click_label(window, "Walls × height", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        let setup = ws.read(cx).room_setup(cx).unwrap();
        assert_eq!(setup.types[0].name, "Office");
        let items: Vec<&str> = setup.types[0].finishes.iter().map(|f| f.item.as_str()).collect();
        assert_eq!(items, ["3-1 Gypsum ceiling", "1-1 Plaster"]);
        assert_eq!(setup.types[0].finishes[1].measure, etk_rooms::boq::Measure::Walls { height_m: 3.0 });
        // A wrong height keeps the last good one.
        window.click(("finish-height", 1usize), cx);
        window.press("ctrl-a", cx);
        window.input("tall", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        let setup = ws.read(cx).room_setup(cx).unwrap();
        assert_eq!(setup.types[0].finishes[1].measure, etk_rooms::boq::Measure::Walls { height_m: 3.0 });
        window.press("ctrl-a", cx);
        window.input("4", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        let setup = ws.read(cx).room_setup(cx).unwrap();
        assert_eq!(setup.types[0].finishes[1].measure, etk_rooms::boq::Measure::Walls { height_m: 4.0 });

        // G-2 (6 × 3 m) gets the type from the Rooms tab.
        window.click(("room-row", 0usize), cx);
        window.render_frame(cx);
        window.click("rooms-type", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(menu_items(window), ["Office", "No type"]);
        click_label(window, "Office", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(
            ws.read(cx).quantities(cx),
            [("1-1 Plaster".to_string(), 72.0), ("3-1 Gypsum ceiling".to_string(), 18.0)],
            "walls 18 m × 4 m, ceiling 6 × 3 m"
        );
        click_label(window, "Quantities", cx);
        window.render_frame(cx);
        assert_eq!(label_of(window, ("item-row", 0usize)), "1-1 Plaster: 72.00 m²");
        assert_eq!(label_of(window, "rooms-untyped"), "1 room without a type");

        // A boundary across G-2, 2 m from its left wall: two clicks snapped
        // to the walls, then Enter.
        window.press("ctrl-shift-d", cx);
        window.render_frame(cx);
        assert!(label_of(window, "tool-prompt").starts_with("Draw boundary: click the first point"));
        click_plan(window, &ws, [6_000.0, 40.0], cx);
        click_plan(window, &ws, [6_000.0, 2_960.0], cx);
        window.render_frame(cx);
        window.press("enter", cx);
        let setup = ws.read(cx).room_setup(cx).unwrap();
        // Onto the walls exactly; along them, where clicked (to a pixel).
        let b = &setup.boundaries[..];
        assert!(b.len() == 1 && b[0].len() == 2, "{b:?}");
        assert_eq!((b[0][0][1], b[0][1][1]), (0.0, 3_000.0), "snapped onto the walls: {b:?}");
        assert!(b[0].iter().all(|p| (p[0] - 6_000.0).abs() < 20.0), "{b:?}");
        assert!(window.try_find("tool-prompt").is_none(), "Enter ends the tool");
        click_label(window, "Rooms", cx);
    })
    .unwrap();
    wait_for(cx, handle, "G-2 divided", |window| label_of(window, "rooms-summary") == "2 rooms  24.00 m²");
    cx.update_window(handle, |_, window, cx| {
        // The boundary isn't plastered: G-2's walls are 4 + 3 + 4 m.
        let (item, plaster) = ws.read(cx).quantities(cx)[0].clone();
        assert_eq!(item, "1-1 Plaster");
        assert!((plaster - 44.0).abs() < 0.01, "{plaster}");
        // Name the part cut off.
        window.dispatch_action(Box::new(etk_viewer::AddRoomTag), cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert!(label_of(window, "tool-prompt").starts_with("Add room tag"));
        click_plan(window, &ws, [5_000.0, 1_500.0], cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.input("G-2a", cx);
        window.press("tab", cx);
        window.input("Store", cx);
        window.press("enter", cx);
    })
    .unwrap();
    wait_for(cx, handle, "the store named", |window| label_of(window, "rooms-summary") == "3 rooms  30.00 m²");
    cx.update_window(handle, |_, window, cx| {
        let setup = ws.read(cx).room_setup(cx).unwrap();
        assert_eq!(setup.tags.len(), 1);
        assert_eq!((setup.tags[0].number.as_str(), setup.tags[0].name.as_str()), ("G-2a", "Store"));
        // Undo takes the tag back; the room it named is a space again.
        window.press("ctrl-z", cx);
    })
    .unwrap();
    wait_for(cx, handle, "the tag undone", |window| label_of(window, "rooms-summary") == "2 rooms  24.00 m²");
    cx.update_window(handle, |_, window, cx| {
        window.press("ctrl-y", cx);
    })
    .unwrap();
    wait_for(cx, handle, "the tag redone", |window| label_of(window, "rooms-summary") == "3 rooms  30.00 m²");
    cx.update_window(handle, |_, window, cx| {
        // A click on the boundary picks it; Delete removes it.
        click_plan(window, &ws, [6_000.0, 2_000.0], cx);
        window.render_frame(cx);
        window.press("delete", cx);
        assert!(ws.read(cx).room_setup(cx).unwrap().boundaries.is_empty());
    })
    .unwrap();
    wait_for(cx, handle, "G-2 whole again", |window| label_of(window, "rooms-summary") == "2 rooms  30.00 m²");

    // The setup is remembered with the drawing.
    cx.update(|cx| {
        let path = rooms_plan().path;
        let memory = persist::state(cx).and_then(|s| s.memory(&path)).cloned().unwrap();
        assert_eq!(memory.setup.types[0].name, "Office");
        assert_eq!(memory.setup.tags.len(), 1);
    });

    // The tag left behind names the whole room now, so the type given to
    // G-2 has no room. Undo brings the boundary back, and G-2 with it.
    assert_eq!(cx.update(|cx| ws.read(cx).quantities(cx)), []);
    cx.update_window(handle, |_, window, cx| window.press("ctrl-z", cx)).unwrap();
    wait_for(cx, handle, "the boundary back", |window| label_of(window, "rooms-summary") == "3 rooms  30.00 m²");

    // With a room typed, the export is the bill of quantities.
    let out = std::env::temp_dir().join(format!("etk-ui-boq-{}.xlsx", std::process::id()));
    // It first asks for the floor and lists what to check; nothing there
    // stops the export.
    cx.update_window(handle, |_, window, cx| window.press("ctrl-shift-e", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert!(window.has_active_dialog(cx), "a bill asks for its floor first");
        let checks: Vec<String> =
            (0..8usize).map(|i| label_of(window, ("export-check", i))).filter(|l| !l.is_empty()).collect();
        assert_eq!(
            checks,
            [
                "2 rooms without a type count towards no item: G-1, G-2a.",
                "1 room tag wasn't measured.",
                "No item list: the bill lists only the measured items."
            ]
        );
        assert!(window.try_find("export-import-list").is_some(), "without a list, it offers to import one");
        assert!(window.try_find("export-anyway").is_none(), "no room number repeats");
        // The floor's field has the cursor.
        window.input("Ground", cx);
    })
    .unwrap();
    settle(cx, handle);
    assert!(!cx.did_prompt_for_new_path(), "nothing is saved before Export");
    cx.update_window(handle, |_, window, cx| window.press("enter", cx)).unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| assert!(!window.has_active_dialog(cx))).unwrap();
    assert!(cx.did_prompt_for_new_path(), "Enter in the floor's field goes on to the save dialog");
    cx.simulate_new_path_selection(|_| Some(out.clone()));
    let start = Instant::now();
    while !out.exists() {
        cx.run_until_parked();
        assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for the export");
        std::thread::sleep(Duration::from_millis(10));
    }
    // The bill reads back: each quantity the Issues tab shows is on its
    // item's row, as a formula with its result.
    let quantities = cx.update(|cx| ws.read(cx).quantities(cx));
    assert_eq!(quantities.len(), 2);
    let bytes = std::fs::read(&out).unwrap();
    let mut book = etk_rooms::xlsx_read::open(&bytes).unwrap();
    assert_eq!(book.custom_property("Etqan Toolkit bill"), Some("1"));
    let names: Vec<&str> = book.sheets().iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["جدول الكميات", "حصر الكميات", "الغرف"]);
    let cells = book.cells(0).unwrap();
    let at = |row: u32, col: u16| cells.iter().find(|c| (c.row, c.col) == (row, col));
    assert!(cells.iter().any(|c| c.value.text().contains("Ground")), "the bill names its floor");
    for (item, quantity) in quantities {
        let (number, words) = item.split_once(' ').unwrap();
        let row = cells.iter().find(|c| c.col == 1 && c.value.text() == words).map(|c| c.row);
        let row = row.unwrap_or_else(|| panic!("{item} isn't in the bill"));
        assert_eq!(at(row, 0).map(|c| c.value.text()).as_deref(), Some(number));
        let cell = at(row, 2).unwrap_or_else(|| panic!("{item} has no quantity"));
        let etk_rooms::xlsx_read::Value::Number(written) = cell.value else { panic!("{item}: {:?}", cell.value) };
        assert!((written - quantity).abs() < 0.005, "{item}: {written} for {quantity}");
        assert!(cell.formula.as_deref().is_some_and(|f| f.contains("حصر الكميات")), "{item}: {:?}", cell.formula);
    }
    std::fs::remove_file(&out).unwrap();
}

/// Right-click the plan at a drawing point.
fn right_click_plan(window: &mut Window, ws: &Entity<Workspace>, p: [f64; 2], cx: &mut App) {
    let offset = ws.read(cx).plan_offset(p, cx).expect("the canvas has a camera");
    window.click_with_options(
        "drawing-canvas",
        ClickOptions::new().with_offset(offset).with_button(MouseButton::Right),
        cx,
    );
}

#[gpui_kit::test]
fn the_plan_menu_follows_what_is_picked_and_the_tool_running(cx: &mut TestAppContext) {
    let (handle, ws) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_drawing(rooms_plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        window.press("ctrl-r", cx);
    })
    .unwrap();
    wait_for(cx, handle, "the rooms", |window| !label_of(window, "rooms-summary").is_empty());
    cx.update_window(handle, |_, window, cx| right_click_plan(window, &ws, [2_000.0, 1_000.0], cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        // Right-clicking a room picks it first, as in Explorer; its type comes first.
        assert_eq!(ws.read(cx).selected_room(cx).as_deref(), Some("G-1"));
        let items = menu_items(window);
        assert_eq!(items.first().map(String::as_str), Some("Room type"), "{items:?}");
        assert!(items.contains(&"Zoom extents".to_string()), "then the drawing's commands: {items:?}");
        window.press("escape", cx);
        window.press("ctrl-shift-d", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| right_click_plan(window, &ws, [2_000.0, 1_000.0], cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        // While drawing: AutoCAD's command menu, nothing else.
        assert_eq!(menu_items(window), ["Enter", "Close (off)", "Undo point (off)", "Cancel"]);
        window.press("escape", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert!(label_of(window, "tool-prompt").starts_with("Draw boundary"), "closing the menu keeps the tool");
        click_plan(window, &ws, [1_000.0, 1_000.0], cx);
        window.render_frame(cx);
        assert!(label_of(window, "tool-prompt").contains("next point"));
        // Backspace takes the point back; Esc stops the tool.
        window.press("backspace", cx);
        window.render_frame(cx);
        assert!(label_of(window, "tool-prompt").contains("first point"));
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("tool-prompt").is_none());
        assert!(ws.read(cx).room_setup(cx).unwrap().boundaries.is_empty(), "nothing was drawn");
        // Enter with no tool running does nothing to the setup.
        window.press("enter", cx);
        assert!(ws.read(cx).room_setup(cx).unwrap().boundaries.is_empty());
    })
    .unwrap();
}

#[gpui_kit::test]
fn undo_takes_back_layer_and_room_changes_in_the_order_made(cx: &mut TestAppContext) {
    let (handle, ws) = open(cx);
    let types = |cx: &mut TestAppContext| cx.update(|cx| ws.read(cx).room_setup(cx).unwrap().types.len());
    let name = |cx: &mut TestAppContext| {
        cx.update(|cx| ws.read(cx).room_setup(cx).unwrap().types.first().map(|t| t.name.clone()))
    };
    let layer_on = |cx: &mut TestAppContext| cx.update(|cx| ws.read(cx).is_layer_on(0, cx));
    let act = |cx: &mut TestAppContext, action: Box<dyn gpui_kit::Action>| {
        cx.update_window(handle, |_, window, cx| window.dispatch_action(action, cx)).unwrap();
        settle(cx, handle);
    };
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_drawing(rooms_plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        window.click(("layer-on", 0usize), cx);
    })
    .unwrap();
    settle(cx, handle);
    assert_eq!(layer_on(cx), Some(false));
    act(cx, Box::new(etk_viewer::AddRoomType));
    // Typing a name in two goes is one step.
    cx.update_window(handle, |_, window, cx| {
        window.press("ctrl-a", cx);
        window.input("Off", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| window.input("ice", cx)).unwrap();
    settle(cx, handle);
    assert_eq!(name(cx).as_deref(), Some("Office"));

    act(cx, Box::new(etk_viewer::Undo));
    assert_eq!(name(cx).as_deref(), Some("Room type 1"), "the typing, in one step");
    assert_eq!(layer_on(cx), Some(false));
    act(cx, Box::new(etk_viewer::Undo));
    assert_eq!(types(cx), 0, "then the new room type");
    assert_eq!(layer_on(cx), Some(false), "the layer change was made before it");
    act(cx, Box::new(etk_viewer::Undo));
    assert_eq!(layer_on(cx), Some(true), "then the layer");

    act(cx, Box::new(etk_viewer::Redo));
    assert_eq!((layer_on(cx), types(cx)), (Some(false), 0), "redo starts with the layer");
    act(cx, Box::new(etk_viewer::Redo));
    assert_eq!(types(cx), 1);
    act(cx, Box::new(etk_viewer::Redo));
    assert_eq!(name(cx).as_deref(), Some("Office"));

    // A new change after an undo drops what could be redone.
    act(cx, Box::new(etk_viewer::Undo));
    act(cx, Box::new(etk_viewer::AddRoomType));
    assert_eq!(types(cx), 2);
    act(cx, Box::new(etk_viewer::Redo));
    assert_eq!(types(cx), 2, "nothing to redo");
    assert_eq!(name(cx).as_deref(), Some("Room type 1"));

    // Of either kind: a layer change undone, then a room change, and the
    // layer change can't come back.
    cx.update_window(handle, |_, window, cx| click_label(window, "Layers", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| window.click(("layer-on", 0usize), cx)).unwrap();
    settle(cx, handle);
    assert_eq!(layer_on(cx), Some(true));
    act(cx, Box::new(etk_viewer::Undo));
    assert_eq!(layer_on(cx), Some(false));
    act(cx, Box::new(etk_viewer::AddRoomType));
    act(cx, Box::new(etk_viewer::Undo));
    assert_eq!(types(cx), 2, "the room type undone");
    act(cx, Box::new(etk_viewer::Redo));
    assert_eq!(types(cx), 3, "redo puts it back");
    act(cx, Box::new(etk_viewer::Redo));
    assert_eq!(layer_on(cx), Some(false), "the layer change stays undone");
    assert_eq!(types(cx), 3);

    // And the other way: a room change undone, then a layer change.
    act(cx, Box::new(etk_viewer::Undo));
    assert_eq!(types(cx), 2);
    cx.update_window(handle, |_, window, cx| click_label(window, "Layers", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| window.click(("layer-on", 0usize), cx)).unwrap();
    settle(cx, handle);
    assert_eq!(layer_on(cx), Some(true));
    act(cx, Box::new(etk_viewer::Redo));
    assert_eq!(types(cx), 2, "the room type stays undone");
}

#[gpui_kit::test]
fn room_types_keep_their_rooms_through_renames_and_drop_them_when_deleted(cx: &mut TestAppContext) {
    let (handle, ws) = open(cx);
    let setup = |cx: &mut TestAppContext| cx.update(|cx| ws.read(cx).room_setup(cx).unwrap());
    let step = |cx: &mut TestAppContext, f: &dyn Fn(&mut Window, &mut App)| {
        cx.update_window(handle, |_, window, cx| f(window, cx)).unwrap();
        settle(cx, handle);
    };
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_drawing(rooms_plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        window.press("ctrl-r", cx);
    })
    .unwrap();
    wait_for(cx, handle, "the rooms", |window| !label_of(window, "rooms-summary").is_empty());
    step(cx, &|window, cx| window.dispatch_action(Box::new(etk_viewer::AddRoomType), cx));
    step(cx, &|window, cx| {
        window.press("ctrl-a", cx);
        window.input("Office", cx);
    });
    step(cx, &|window, cx| window.dispatch_action(Box::new(etk_viewer::AddRoomType), cx));
    // Another type's name is refused; the type keeps its own.
    step(cx, &|window, cx| {
        window.press("ctrl-a", cx);
        window.input("Office", cx);
    });
    let names = |cx: &mut TestAppContext| setup(cx).types.iter().map(|t| t.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(cx), ["Office", "Room type 2"]);
    step(cx, &|window, cx| {
        window.press("ctrl-a", cx);
        window.input("Store", cx);
    });
    assert_eq!(names(cx), ["Office", "Store"]);

    // G-2 becomes a store, then the type is renamed: G-2 follows.
    step(cx, &|window, cx| window.click(("room-row", 0usize), cx));
    step(cx, &|window, cx| window.click("rooms-type", cx));
    step(cx, &|window, cx| click_menu_item(window, "Store", cx));
    assert_eq!(setup(cx).assign.get("G-2").map(String::as_str), Some("Store"));
    step(cx, &|window, cx| window.click("type-name", cx));
    step(cx, &|window, cx| {
        window.press("ctrl-a", cx);
        window.input("Storage", cx);
    });
    assert_eq!(setup(cx).assign.get("G-2").map(String::as_str), Some("Storage"));

    // A wall finish keeps its height when "Walls × height" is chosen again.
    step(cx, &|window, cx| window.click("add-finish", cx));
    step(cx, &|window, cx| window.input("1-1 Plaster", cx));
    for _ in 0..2 {
        step(cx, &|window, cx| window.click(("finish-measure", 0usize), cx));
        step(cx, &|window, cx| click_menu_item(window, "Walls × height", cx));
        step(cx, &|window, cx| {
            window.click(("finish-height", 0usize), cx);
            window.press("ctrl-a", cx);
            window.input("2.5", cx);
        });
    }
    step(cx, &|window, cx| window.click(("finish-measure", 0usize), cx));
    step(cx, &|window, cx| click_menu_item(window, "Walls × height", cx));
    assert_eq!(setup(cx).types[1].finishes[0].measure, etk_rooms::boq::Measure::Walls { height_m: 2.5 });

    // Deleting the type leaves G-2 without one.
    step(cx, &|window, cx| window.click("delete-room-type", cx));
    assert_eq!(names(cx), ["Office"]);
    assert!(setup(cx).assign.is_empty(), "{:?}", setup(cx).assign);
}

#[gpui_kit::test]
fn typing_after_another_change_is_a_step_of_its_own(cx: &mut TestAppContext) {
    let (handle, ws) = open(cx);
    let name = |cx: &mut TestAppContext| cx.update(|cx| ws.read(cx).room_setup(cx).unwrap().types[0].name.clone());
    let layer_on = |cx: &mut TestAppContext| cx.update(|cx| ws.read(cx).is_layer_on(0, cx));
    let step = |cx: &mut TestAppContext, f: &dyn Fn(&mut Window, &mut App)| {
        cx.update_window(handle, |_, window, cx| f(window, cx)).unwrap();
        settle(cx, handle);
    };
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_drawing(rooms_plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        window.click(("layer", 0usize), cx);
    })
    .unwrap();
    settle(cx, handle);
    step(cx, &|window, cx| window.dispatch_action(Box::new(etk_viewer::AddRoomType), cx));
    step(cx, &|window, cx| {
        window.press("ctrl-a", cx);
        window.input("Off", cx);
    });
    // A layer change while the name keeps the cursor, then more typing.
    step(cx, &|window, cx| window.dispatch_action(Box::new(etk_viewer::ToggleSelectedLayer), cx));
    assert_eq!(layer_on(cx), Some(false));
    step(cx, &|window, cx| window.input("ice", cx));
    assert_eq!(name(cx), "Office");

    step(cx, &|window, cx| window.dispatch_action(Box::new(etk_viewer::Undo), cx));
    assert_eq!((name(cx).as_str(), layer_on(cx)), ("Off", Some(false)), "the typing after the layer change");
    step(cx, &|window, cx| window.dispatch_action(Box::new(etk_viewer::Undo), cx));
    assert_eq!((name(cx).as_str(), layer_on(cx)), ("Off", Some(true)), "then the layer");
    step(cx, &|window, cx| window.dispatch_action(Box::new(etk_viewer::Undo), cx));
    assert_eq!(name(cx), "Room type 1", "then the typing before it");
}

/// The rooms plan, with its rooms detected.
fn open_rooms(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Workspace>) {
    open_rooms_in(cx, size(px(1000.), px(700.)))
}

/// `open_rooms` in a window of this size.
fn open_rooms_in(
    cx: &mut TestAppContext,
    window_size: gpui_kit::Size<gpui_kit::Pixels>,
) -> (AnyWindowHandle, Entity<Workspace>) {
    let (handle, ws) = open_in(cx, Vec::new(), window_size);
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_drawing(rooms_plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        window.press("ctrl-r", cx);
    })
    .unwrap();
    wait_for(cx, handle, "the rooms", |window| !label_of(window, "rooms-summary").is_empty());
    (handle, ws)
}

/// A folder of its own for one test's files.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("etk-ui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[gpui_kit::test]
fn room_setups_save_to_a_file_and_open_back(cx: &mut TestAppContext) {
    let (handle, ws) = open_rooms(cx);
    let types = |cx: &mut TestAppContext| cx.update(|cx| ws.read(cx).room_setup(cx).unwrap().types.len());
    let notes =
        |cx: &mut TestAppContext| cx.update_window(handle, |_, window, cx| window.notifications(cx).len()).unwrap();

    // Nothing set up: nothing to save, and no dialog asks where.
    cx.update_window(handle, |_, window, cx| window.dispatch_action(Box::new(etk_viewer::SaveRoomSetup), cx)).unwrap();
    settle(cx, handle);
    assert_eq!(notes(cx), 1, "it says there is nothing to save");

    cx.update_window(handle, |_, window, cx| window.dispatch_action(Box::new(etk_viewer::AddRoomType), cx)).unwrap();
    settle(cx, handle);
    let path = scratch("save").join("rooms room setup.json");
    cx.update_window(handle, |_, window, cx| ws.update(cx, |ws, cx| ws.save_room_setup_to(path.clone(), window, cx)))
        .unwrap();
    wait_for(cx, handle, "the file", |_| path.exists());
    let saved = etk_rooms::boq::Saved::read(&path).unwrap();
    assert_eq!(saved.drawing.as_deref(), Some("rooms.dwg"), "the file names its drawing");
    assert_eq!(saved.setup.types.len(), 1);

    // A second type, then the file again: one type, and Ctrl+Z puts the
    // second back.
    cx.update_window(handle, |_, window, cx| window.dispatch_action(Box::new(etk_viewer::AddRoomType), cx)).unwrap();
    settle(cx, handle);
    assert_eq!(types(cx), 2);
    cx.update_window(handle, |_, window, cx| ws.update(cx, |ws, cx| ws.open_room_setup_from(path.clone(), window, cx)))
        .unwrap();
    wait_until(cx, handle, "the setup", |_, cx| ws.read(cx).room_setup(cx).unwrap().types.len() == 1);
    cx.update_window(handle, |_, window, cx| {
        assert!(!window.has_active_dialog(cx), "a setup made on this drawing opens without asking");
        window.dispatch_action(Box::new(etk_viewer::Undo), cx);
    })
    .unwrap();
    settle(cx, handle);
    assert_eq!(types(cx), 2);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

/// A workbook laid out as the office's bill: the headings, then `rows` of
/// number, description and unit.
fn bill_workbook(path: &std::path::Path, rows: &[[&str; 3]]) {
    let mut book = rust_xlsxwriter::Workbook::new();
    let sheet = book.add_worksheet();
    let headings = ["البند", "وصف البند", "الكمية", "الوحدة", "سعر الوحدة", "الإجمالي"];
    for (col, heading) in headings.into_iter().enumerate() {
        sheet.write_string(0, col as u16, heading).unwrap();
    }
    for (i, [number, text, unit]) in rows.iter().enumerate() {
        for (col, cell) in [(0, number), (1, text), (3, unit)] {
            sheet.write_string(1 + i as u32, col, *cell).unwrap();
        }
    }
    book.save(path).unwrap();
}

#[gpui_kit::test]
fn importing_an_item_list_is_one_undo_step(cx: &mut TestAppContext) {
    use etk_viewer::{ImportItemList, RemoveItemList};
    let rooms = Menu::new("Rooms").items([
        MenuItem::action("Import item list…", ImportItemList),
        MenuItem::action("Remove item list", RemoveItemList),
    ]);
    let (handle, ws) = open_with_menus(cx, vec![rooms.owned()]);
    let dir = scratch("item-list");
    let (tidy, messy) = (dir.join("D01 bill.xlsx"), dir.join("D02 bill.xlsx"));
    bill_workbook(&tidy, &[["4", "أعمال الأرضيات", ""], ["4-1", "بلاط تيرازو", "م2"], ["4-2", "وزرة رخام", "م.ط"]]);
    // An item that lost its number, and a section numbered twice.
    bill_workbook(
        &messy,
        &[
            ["4", "أعمال الأرضيات", ""],
            ["4-1", "بلاط تيرازو", "م2"],
            ["", "وزرة رخام", "م.ط"],
            ["4", "أعمال الدهانات", ""],
        ],
    );
    let list = |cx: &mut TestAppContext| {
        cx.update(|cx| ws.read(cx).room_setup(cx).and_then(|s| s.item_list.as_ref().map(|l| l.source.clone())))
    };
    let notes =
        |cx: &mut TestAppContext| cx.update_window(handle, |_, window, cx| window.notifications(cx).len()).unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.activate_window();
        ws.update(cx, |ws, cx| ws.open_drawing(rooms_plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        // The Room types tab, where the item list is named.
        window.dispatch_action(Box::new(etk_viewer::AddRoomType), cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(label_of(window, "item-list"), "No item list");
        // Nothing to remove yet: the command says so, and it is no undo step.
        window.dispatch_action(Box::new(RemoveItemList), cx);
    })
    .unwrap();
    settle(cx, handle);
    assert_eq!(notes(cx), 1, "it says there is nothing to remove");
    cx.update_window(handle, |_, window, cx| {
        window.clear_notifications(cx);
        window.dispatch_action(Box::new(etk_viewer::Undo), cx);
    })
    .unwrap();
    settle(cx, handle);
    assert_eq!(cx.update(|cx| ws.read(cx).room_setup(cx).unwrap().types.len()), 0, "undo took the type, not a removal");
    cx.update_window(handle, |_, window, cx| window.dispatch_action(Box::new(etk_viewer::Redo), cx)).unwrap();
    settle(cx, handle);

    // Rooms > Import item list…, from the menu bar: it asks for the workbook.
    for _ in 0..4 {
        let at_menus =
            cx.update_window(handle, |_, window, cx| region(&ws, window, cx)).unwrap() == Some(Region::MenuBar);
        if at_menus {
            break;
        }
        cx.update_window(handle, |_, window, cx| window.press("f6", cx)).unwrap();
        settle(cx, handle);
    }
    cx.update_window(handle, |_, window, cx| window.press("enter", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| click_menu_item(window, "Import item list…", cx)).unwrap();
    cx.run_until_parked();
    assert!(cx.did_prompt_for_paths(), "the command asks for the workbook");
    cx.simulate_path_prompt_response(|options| {
        assert!(options.files && !options.directories && !options.multiple, "it asks for one file");
        Some(vec![tidy.clone()])
    });
    wait_until(cx, handle, "the item list", |_, cx| ws.read(cx).room_setup(cx).is_some_and(|s| s.item_list.is_some()));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(label_of(window, "item-list"), "Item list: D01 bill.xlsx");
        assert_eq!(window.notifications(cx).len(), 1, "a note says what came in");
        assert!(window.try_find("show-item-list-issues").is_none(), "a clean list has no issues to show");
        // One step back takes the list off, and the type added before it
        // stays; one forward puts it back.
        window.dispatch_action(Box::new(etk_viewer::Undo), cx);
    })
    .unwrap();
    settle(cx, handle);
    assert_eq!(list(cx), None);
    assert_eq!(cx.update(|cx| ws.read(cx).room_setup(cx).unwrap().types.len()), 1);
    cx.update_window(handle, |_, window, cx| window.dispatch_action(Box::new(etk_viewer::Redo), cx)).unwrap();
    settle(cx, handle);
    assert_eq!(list(cx).as_deref(), Some("D01 bill.xlsx"));

    // Another copy replaces it. Its issues are rows of the Issues tab, and
    // the note leads there.
    let before = cx.update_window(handle, |_, window, cx| {
        window.clear_notifications(cx);
        label_of(window, ("issue", 0usize))
    });
    assert_eq!(before.unwrap(), "", "the drawing has no issues of its own");
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.import_item_list_from(messy.clone(), window, cx))
    })
    .unwrap();
    wait_until(cx, handle, "the other list", |_, cx| {
        ws.read(cx).room_setup(cx).is_some_and(|s| s.item_list.as_ref().is_some_and(|l| l.source == "D02 bill.xlsx"))
    });
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(label_of(window, "item-list"), "Item list: D02 bill.xlsx");
        window.click("show-item-list-issues", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            label_of(window, ("issue", 0usize)),
            "Item list: Section 4 appears twice (rows 2 and 5).: In D02 bill.xlsx"
        );
        assert_eq!(
            label_of(window, ("issue", 1usize)),
            "Item list: Row 4: an item without a number; finishes can't use it.: In D02 bill.xlsx"
        );
        assert!(window.try_find_by_label("Issues (2)").is_some(), "the tab counts them");
        window.clear_notifications(cx);
    })
    .unwrap();

    // A file that isn't a workbook says why, and the list stays.
    let notes_file = dir.join("notes.xlsx");
    std::fs::write(&notes_file, "not a workbook").unwrap();
    cx.update_window(handle, |_, window, cx| ws.update(cx, |ws, cx| ws.import_item_list_from(notes_file, window, cx)))
        .unwrap();
    wait_until(cx, handle, "the refusal", |window, cx| window.notifications(cx).len() == 1);
    assert_eq!(list(cx).as_deref(), Some("D02 bill.xlsx"));

    // The line's own menu removes the list, as one step.
    cx.update_window(handle, |_, window, cx| {
        window.clear_notifications(cx);
        window.click("item-list-options", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| click_menu_item(window, "Remove item list", cx)).unwrap();
    settle(cx, handle);
    assert_eq!(list(cx), None);
    assert_eq!(notes(cx), 1, "it says the list was removed");
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(label_of(window, "item-list"), "No item list");
        assert!(window.try_find_by_label("Issues (0)").is_some());
        window.dispatch_action(Box::new(etk_viewer::Undo), cx);
    })
    .unwrap();
    settle(cx, handle);
    assert_eq!(list(cx).as_deref(), Some("D02 bill.xlsx"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[gpui_kit::test]
fn a_finish_takes_its_item_from_the_item_list(cx: &mut TestAppContext) {
    use etk_rooms::boq::Measure;
    let (handle, ws) = open_rooms(cx);
    let dir = scratch("item-picker");
    let bill = dir.join("D01 bill.xlsx");
    bill_workbook(
        &bill,
        &[
            ["4", "أعمال الأرضيات", ""],
            ["4-1", "بلاط تيرازو", "م2"],
            ["4-2", "وزرة رخام", "م.ط"],
            ["6", "أعمال الدهانات", ""],
            ["6-1", "دهان بلاستيك للجدران", "م2"],
            ["7", "أعمال الأبواب", ""],
            ["7-1", "باب خشب", "عدد"],
        ],
    );
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.import_item_list_from(bill.clone(), window, cx))
    })
    .unwrap();
    wait_until(cx, handle, "the item list", |_, cx| ws.read(cx).room_setup(cx).is_some_and(|s| s.item_list.is_some()));
    let step = |cx: &mut TestAppContext, f: &dyn Fn(&mut Window, &mut App)| {
        cx.update_window(handle, |_, window, cx| f(window, cx)).unwrap();
        settle(cx, handle);
    };
    let finish = |cx: &mut TestAppContext, f: usize| {
        cx.update(|cx| {
            let setup = ws.read(cx).room_setup(cx).unwrap();
            let finish = &setup.types[0].finishes[f];
            (finish.item.clone(), finish.measure)
        })
    };
    step(cx, &|window, cx| {
        window.clear_notifications(cx);
        window.dispatch_action(Box::new(etk_viewer::AddRoomType), cx);
    });

    // A number typed in a finish's field offers the list's items: Down and
    // Enter take the first. It comes with the way such an item is measured.
    step(cx, &|window, cx| window.click("add-finish", cx));
    step(cx, &|window, cx| window.input("6", cx));
    cx.update_window(handle, |_, window, _| {
        assert!(window.try_find_by_label("6-1 دهان بلاستيك للجدران, م2").is_some(), "typing offers the section's item");
        assert!(window.try_find_by_label("4-1 بلاط تيرازو, م2").is_none(), "and no other");
    })
    .unwrap();
    step(cx, &|window, cx| window.press("down", cx));
    step(cx, &|window, cx| window.press("enter", cx));
    assert_eq!(finish(cx, 0), ("6-1 دهان بلاستيك للجدران".to_string(), Measure::Walls { height_m: 3.0 }));
    // One step back: what was typed, measured as it was.
    step(cx, &|window, cx| window.dispatch_action(Box::new(etk_viewer::Undo), cx));
    assert_eq!(finish(cx, 0), ("6".to_string(), Measure::Floor));
    step(cx, &|window, cx| window.dispatch_action(Box::new(etk_viewer::Redo), cx));
    assert_eq!(finish(cx, 0).0, "6-1 دهان بلاستيك للجدران");

    // Words find an item too. A length item is measured along the walls,
    // and the other ways are off, under a line that says why.
    step(cx, &|window, cx| window.click("add-finish", cx));
    step(cx, &|window, cx| window.input("وزرة", cx));
    step(cx, &|window, cx| window.press("down", cx));
    step(cx, &|window, cx| window.press("enter", cx));
    assert_eq!(finish(cx, 1), ("4-2 وزرة رخام".to_string(), Measure::WallLength));
    step(cx, &|window, cx| window.click(("finish-measure", 1usize), cx));
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(
            menu_items(window),
            [
                "Item 4-2 is in م.ط (off)",
                "Floor area (off)",
                "Ceiling area (off)",
                "Walls × height (off)",
                "Wall length"
            ]
        );
        // A way that is off does nothing.
        click_menu_item(window, "Floor area", cx);
    })
    .unwrap();
    settle(cx, handle);
    assert_eq!(finish(cx, 1).1, Measure::WallLength);
    step(cx, &|window, cx| window.press("escape", cx));

    // What the list doesn't have, or the app can't measure, is typed as
    // before, and the line under the field says where it goes.
    step(cx, &|window, cx| window.click("add-finish", cx));
    step(cx, &|window, cx| window.input("4-9 رخام", cx));
    step(cx, &|window, cx| window.click("add-finish", cx));
    step(cx, &|window, cx| window.input("7-1", cx));
    step(cx, &|window, cx| window.press("down", cx));
    step(cx, &|window, cx| window.press("enter", cx));
    assert_eq!(finish(cx, 3).0, "7-1", "an item the app can't measure is not offered");
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(label_of(window, ("finish-notes", 0usize)), "");
        assert_eq!(
            label_of(window, ("finish-notes", 2usize)),
            "4-9 is not in the item list. It goes at the end of section 4."
        );
        assert_eq!(
            label_of(window, ("finish-notes", 3usize)),
            "Item 7-1 is counted (عدد): the app can't measure it. Type its quantity in the Excel bill and remove this finish."
        );
        // A room of the type: the Quantities tab counts the list's items
        // the rooms measure, and the rows to check.
        window.click(("room-row", 0usize), cx);
        window.render_frame(cx);
        window.click("rooms-type", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| click_label(window, "Room type 1", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        click_label(window, "Quantities", cx);
        window.render_frame(cx);
        assert_eq!(label_of(window, "items-summary"), "2 of 4 items measured");
        assert_eq!(label_of(window, "items-to-check"), "2 items to check");
        // An item of the list reads as the list has it.
        assert!(label_of(window, ("item-row", 0usize)).starts_with("4-2 وزرة رخام: 18.00"));
        assert!(
            label_of(window, ("item-row", 2usize))
                .ends_with("4-9 is not in the item list. It goes at the end of section 4."),
            "{}",
            label_of(window, ("item-row", 2usize))
        );
    })
    .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// `wait_for`, with the app at hand to read entities.
fn wait_until(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    what: &str,
    done: impl Fn(&mut Window, &mut App) -> bool,
) {
    let start = Instant::now();
    loop {
        cx.run_until_parked();
        let ok = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                done(window, cx)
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
fn a_setup_from_another_drawing_asks_what_to_take(cx: &mut TestAppContext) {
    use etk_rooms::boq::{Finish, Measure, RoomType, Saved, Setup};
    let (handle, ws) = open_rooms(cx);
    let setup = |cx: &mut TestAppContext| cx.update(|cx| ws.read(cx).room_setup(cx).unwrap());
    let finish = |item: &str| Finish { item: item.into(), measure: Measure::Floor };
    let kind = |name: &str, item: &str| RoomType { name: name.into(), finishes: vec![finish(item)] };

    // This drawing has a Store type, from a file made on it; the file made
    // on D02 has its own Store finish, a WC type and a line across a room.
    let dir = scratch("other");
    let mine = Setup { types: vec![kind("Store", "4-2 Tiles")], ..Setup::default() };
    let path = dir.join("rooms room setup.json");
    Saved { setup: mine.clone(), drawing: Some("rooms.dwg".into()) }.write(&path).unwrap();
    cx.update_window(handle, |_, window, cx| ws.update(cx, |ws, cx| ws.open_room_setup_from(path, window, cx)))
        .unwrap();
    wait_until(cx, handle, "this drawing's setup", |_, cx| ws.read(cx).room_setup(cx).unwrap() == mine);
    let mut other =
        Setup { types: vec![kind("WC", "3-2 Wet ceilings"), kind("Store", "4-1 Terrazzo")], ..Setup::default() };
    other.boundaries.push(vec![[2_000.0, 0.0], [2_000.0, 3_000.0]]);
    other.assign.insert("G-2".into(), "WC".into());
    let path = dir.join("D02 room setup.json");
    Saved { setup: other.clone(), drawing: Some("D02.dwg".into()) }.write(&path).unwrap();
    let open_file = |cx: &mut TestAppContext| {
        cx.update_window(handle, |_, window, cx| {
            ws.update(cx, |ws, cx| ws.open_room_setup_from(path.clone(), window, cx))
        })
        .unwrap();
        wait_until(cx, handle, "the question", |window, cx| window.has_active_dialog(cx));
    };
    let before = setup(cx);

    // Esc: nothing changes.
    open_file(cx);
    cx.update_window(handle, |_, window, cx| window.press("escape", cx)).unwrap();
    settle(cx, handle);
    assert_eq!(setup(cx), before);

    // Enter takes the room types only: Store gets the file's finish and
    // keeps its place; WC is added; the line and the assignment stay behind.
    open_file(cx);
    cx.update_window(handle, |_, window, cx| window.press("enter", cx)).unwrap();
    settle(cx, handle);
    let took = setup(cx);
    assert_eq!(took.types, [kind("Store", "4-1 Terrazzo"), kind("WC", "3-2 Wet ceilings")]);
    assert!(took.boundaries.is_empty() && took.assign.is_empty(), "{took:?}");
    cx.update_window(handle, |_, window, cx| {
        assert!(!window.has_active_dialog(cx));
        window.dispatch_action(Box::new(etk_viewer::Undo), cx);
    })
    .unwrap();
    settle(cx, handle);
    assert_eq!(setup(cx), before, "one Ctrl+Z step");

    // Everything, from the keyboard: the file's setup as it is.
    open_file(cx);
    cx.update_window(handle, |_, window, cx| window.press("shift-tab", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(window.try_find("setup-everything").and_then(|e| e.focused()), Some(true));
        window.press("enter", cx);
    })
    .unwrap();
    settle(cx, handle);
    assert_eq!(setup(cx), other);

    // Cancel, from the keyboard: nothing changes, though the file's types
    // differ from the drawing's again.
    cx.update_window(handle, |_, window, cx| window.dispatch_action(Box::new(etk_viewer::Undo), cx)).unwrap();
    settle(cx, handle);
    assert_eq!(setup(cx), before);
    open_file(cx);
    for _ in 0..2 {
        cx.update_window(handle, |_, window, cx| window.press("shift-tab", cx)).unwrap();
        settle(cx, handle);
    }
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(window.try_find("setup-cancel").and_then(|e| e.focused()), Some(true));
        window.press("enter", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| assert!(!window.has_active_dialog(cx))).unwrap();
    assert_eq!(setup(cx), before);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[gpui_kit::test]
fn files_that_are_not_room_setups_change_nothing(cx: &mut TestAppContext) {
    let (handle, ws) = open_rooms(cx);
    cx.update_window(handle, |_, window, cx| window.dispatch_action(Box::new(etk_viewer::AddRoomType), cx)).unwrap();
    settle(cx, handle);
    let before = cx.update(|cx| ws.read(cx).room_setup(cx).unwrap());
    let dir = scratch("not-setups");
    for (name, text) in [("settings.json", "{}"), ("notes.json", "not json")] {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        cx.update_window(handle, |_, window, cx| {
            window.clear_notifications(cx);
            ws.update(cx, |ws, cx| ws.open_room_setup_from(path, window, cx))
        })
        .unwrap();
        wait_until(cx, handle, "the notice", |window, cx| window.notifications(cx).len() == 1);
        assert_eq!(cx.update(|cx| ws.read(cx).room_setup(cx).unwrap()), before, "{name}");
        cx.update_window(handle, |_, window, cx| assert!(!window.has_active_dialog(cx))).unwrap();
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[gpui_kit::test]
fn dialog_buttons_do_their_own_thing_on_enter(cx: &mut TestAppContext) {
    let (handle, ws) = open_rooms(cx);
    let tags = |cx: &mut TestAppContext| cx.update(|cx| ws.read(cx).room_setup(cx).unwrap().tags.len());
    let tab_to = |cx: &mut TestAppContext, id: &'static str| {
        for _ in 0..8 {
            let there = cx.update_window(handle, |_, window, _| window.try_find(id).and_then(|e| e.focused())).unwrap();
            if there == Some(true) {
                return;
            }
            cx.update_window(handle, |_, window, cx| window.press("tab", cx)).unwrap();
            settle(cx, handle);
        }
        panic!("Tab never reached {id}");
    };
    let ask_for_tag = |cx: &mut TestAppContext| {
        cx.update_window(handle, |_, window, cx| window.dispatch_action(Box::new(etk_viewer::AddRoomTag), cx)).unwrap();
        settle(cx, handle);
        cx.update_window(handle, |_, window, cx| click_plan(window, &ws, [5_000.0, 1_500.0], cx)).unwrap();
        settle(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.input("G-2a", cx);
        })
        .unwrap();
    };

    // Cancel, focused: Enter adds nothing.
    ask_for_tag(cx);
    tab_to(cx, "tag-cancel");
    cx.update_window(handle, |_, window, cx| window.press("enter", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| assert!(!window.has_active_dialog(cx))).unwrap();
    assert_eq!(tags(cx), 0);

    // Add tag, focused: Enter adds the tag.
    ask_for_tag(cx);
    tab_to(cx, "tag-add");
    cx.update_window(handle, |_, window, cx| window.press("enter", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| assert!(!window.has_active_dialog(cx))).unwrap();
    assert_eq!(tags(cx), 1);

    // About: Enter on Copy version info copies and stays open.
    cx.update_window(handle, |_, window, cx| window.dispatch_action(Box::new(etk_viewer::ShowAbout), cx)).unwrap();
    settle(cx, handle);
    tab_to(cx, "copy-version");
    cx.update_window(handle, |_, window, cx| window.press("enter", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert!(window.has_active_dialog(cx));
        assert_eq!(label_of(window, "copy-version"), "Copied");
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_setup_read_for_one_drawing_never_lands_on_the_next(cx: &mut TestAppContext) {
    use etk_rooms::boq::{RoomType, Saved, Setup};
    let (handle, ws) = open_rooms(cx);
    let path = scratch("switched").join("rooms room setup.json");
    let setup = Setup { types: vec![RoomType { name: "Store".into(), finishes: Vec::new() }], ..Setup::default() };
    Saved { setup, drawing: None }.write(&path).unwrap();
    // The file is read off the UI thread; another drawing opens meanwhile.
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_room_setup_from(path.clone(), window, cx);
            ws.open_drawing(plan(), window, cx);
        })
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(ws.read(cx).room_setup(cx).unwrap(), Setup::default());
        assert!(window.notifications(cx).is_empty());
    })
    .unwrap();
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[gpui_kit::test]
fn clicking_rooms_gives_them_the_selected_type(cx: &mut TestAppContext) {
    let (handle, ws) = open_rooms(cx);
    let assigned = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let setup = ws.read(cx).room_setup(cx).unwrap();
            setup.assign.into_iter().collect::<Vec<_>>()
        })
    };
    let prompt =
        |cx: &mut TestAppContext| cx.update_window(handle, |_, window, _| label_of(window, "tool-prompt")).unwrap();
    let click_room = |cx: &mut TestAppContext, p: [f64; 2], shift: bool| {
        cx.update_window(handle, |_, window, cx| {
            let offset = ws.read(cx).plan_offset(p, cx).expect("the canvas has a camera");
            let modifiers = if shift { gpui_kit::Modifiers::shift() } else { gpui_kit::Modifiers::default() };
            window.click_with_options(
                "drawing-canvas",
                ClickOptions::new().with_offset(offset).with_modifiers(modifiers),
                cx,
            );
        })
        .unwrap();
        settle(cx, handle);
    };
    let (g1, g2) = ([2_000.0, 1_500.0], [7_000.0, 1_500.0]);
    let rt2 = |n: &str| (n.to_string(), "Room type 2".to_string());

    // Two types; the new one is selected, and its editor starts the tool.
    for _ in 0..2 {
        cx.update_window(handle, |_, window, cx| window.dispatch_action(Box::new(etk_viewer::AddRoomType), cx))
            .unwrap();
        settle(cx, handle);
    }
    cx.update_window(handle, |_, window, cx| window.click("give-rooms-type", cx)).unwrap();
    settle(cx, handle);
    assert!(prompt(cx).starts_with("Give rooms the type Room type 2: click rooms."), "{}", prompt(cx));

    click_room(cx, g1, false);
    click_room(cx, g2, false);
    assert_eq!(assigned(cx), [rt2("G-1"), rt2("G-2")]);
    assert!(prompt(cx).starts_with("G-2 is Room type 2."), "{}", prompt(cx));

    // Shift+click takes the type off, as Shift removes in AutoCAD.
    click_room(cx, g2, true);
    assert_eq!(assigned(cx), [rt2("G-1")]);
    assert!(prompt(cx).starts_with("G-2 has no type now."), "{}", prompt(cx));
    click_room(cx, g2, true);
    assert!(prompt(cx).starts_with("G-2 isn't Room type 2"), "{}", prompt(cx));

    // Enter ends it; the whole run is one Ctrl+Z step.
    cx.update_window(handle, |_, window, cx| window.press("enter", cx)).unwrap();
    settle(cx, handle);
    assert_eq!(prompt(cx), "");
    cx.update_window(handle, |_, window, cx| window.press("ctrl-z", cx)).unwrap();
    settle(cx, handle);
    assert_eq!(assigned(cx), []);
    cx.update(|cx| assert_eq!(ws.read(cx).room_setup(cx).unwrap().types.len(), 2, "the types stay"));

    // From the Rooms menu with the first type selected; right-click ends it.
    cx.update_window(handle, |_, window, cx| {
        window.click(("room-type", 0usize), cx);
        window.dispatch_action(Box::new(etk_viewer::GiveRoomsType), cx);
    })
    .unwrap();
    settle(cx, handle);
    assert!(prompt(cx).starts_with("Give rooms the type Room type 1:"), "{}", prompt(cx));
    click_room(cx, g2, false);
    cx.update_window(handle, |_, window, cx| right_click_plan(window, &ws, g1, cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| click_menu_item(window, "Enter", cx)).unwrap();
    settle(cx, handle);
    assert_eq!(prompt(cx), "");
    assert_eq!(assigned(cx), [("G-2".to_string(), "Room type 1".to_string())]);

    // A type deleted while the tool runs: the next click gives nothing and
    // ends the tool.
    cx.update_window(handle, |_, window, cx| window.click("give-rooms-type", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| window.click("delete-room-type", cx)).unwrap();
    settle(cx, handle);
    click_room(cx, g1, false);
    assert_eq!(prompt(cx), "");
    assert_eq!(assigned(cx), [], "the deleted type's rooms lose it, and G-1 gets nothing");
}

#[gpui_kit::test]
fn the_plan_menu_runs_the_tool_and_delete_commands(cx: &mut TestAppContext) {
    let (handle, ws) = open_rooms(cx);
    let setup = |cx: &mut TestAppContext| cx.update(|cx| ws.read(cx).room_setup(cx).unwrap());
    let menu = |cx: &mut TestAppContext, at: [f64; 2], item: &'static str| {
        cx.update_window(handle, |_, window, cx| right_click_plan(window, &ws, at, cx)).unwrap();
        settle(cx, handle);
        cx.update_window(handle, |_, window, cx| click_menu_item(window, item, cx)).unwrap();
        settle(cx, handle);
    };
    let place = |cx: &mut TestAppContext, p: [f64; 2]| {
        cx.update_window(handle, |_, window, cx| click_plan(window, &ws, p, cx)).unwrap();
        settle(cx, handle);
    };
    let draw = |cx: &mut TestAppContext| {
        cx.update_window(handle, |_, window, cx| window.press("ctrl-shift-d", cx)).unwrap();
        settle(cx, handle);
    };

    // Enter ends a line across G-2.
    draw(cx);
    place(cx, [6_000.0, 0.0]);
    place(cx, [6_000.0, 3_000.0]);
    menu(cx, [8_000.0, 1_000.0], "Enter");
    let line = setup(cx).boundaries;
    assert_eq!(line.len(), 1);
    let near = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).abs() < 1.0 && (p[1] - q[1]).abs() < 1.0;
    assert!(line[0].len() == 2 && near(line[0][0], [6_000.0, 0.0]) && near(line[0][1], [6_000.0, 3_000.0]), "{line:?}");

    // Undo point, then Close makes an outline; Cancel drops one.
    draw(cx);
    for p in [[500.0, 500.0], [1_500.0, 500.0], [1_500.0, 1_500.0], [3_000.0, 2_500.0]] {
        place(cx, p);
    }
    menu(cx, [3_500.0, 2_000.0], "Undo point");
    menu(cx, [3_500.0, 2_000.0], "Close");
    assert_eq!(setup(cx).boundaries.len(), 2);
    assert_eq!(setup(cx).boundaries[1].len(), 4, "three points, closed: {:?}", setup(cx).boundaries[1]);
    draw(cx);
    place(cx, [500.0, 2_500.0]);
    menu(cx, [3_500.0, 2_000.0], "Cancel");
    cx.update_window(handle, |_, window, _| assert!(window.try_find("tool-prompt").is_none())).unwrap();
    assert_eq!(setup(cx).boundaries.len(), 2);

    // Delete boundary on the line picked under the pointer.
    menu(cx, [6_000.0, 1_500.0], "Delete boundary");
    assert_eq!(setup(cx).boundaries.len(), 1);
}

#[gpui_kit::test]
fn giving_types_handles_edges_names_and_other_tools(cx: &mut TestAppContext) {
    let (handle, ws) = open(cx);
    // Three rooms, 4, 3 and 3 m by 3 m; the last two are tagged with the
    // same name and no number.
    let mut plan = Drawing::from_polylines(
        &[("A-WALL", [255, 255, 255]), ("A-AREA-IDEN", [255, 255, 255])],
        &[
            (0, vec![[0.0, 0.0], [10_000.0, 0.0], [10_000.0, 3_000.0], [0.0, 3_000.0], [0.0, 0.0]]),
            (0, vec![[4_000.0, 0.0], [4_000.0, 3_000.0]]),
            (0, vec![[7_000.0, 0.0], [7_000.0, 3_000.0]]),
        ],
    )
    .with_labels(&[
        (1, "G-1", [2_000.0, 1_500.0], 300.0),
        (1, "مستودع", [5_500.0, 1_500.0], 300.0),
        (1, "مستودع", [8_500.0, 1_500.0], 300.0),
    ]);
    plan.path = std::env::temp_dir().join("etk-ui-test-moved-away").join("named.dwg");
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_drawing(plan, window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        window.press("ctrl-r", cx);
    })
    .unwrap();
    wait_for(cx, handle, "the rooms", |window| !label_of(window, "rooms-summary").is_empty());
    let assigned = |cx: &mut TestAppContext| cx.update(|cx| ws.read(cx).room_setup(cx).unwrap().assign.len());
    let by_name = |cx: &mut TestAppContext| {
        cx.update(|cx| ws.read(cx).room_setup(cx).unwrap().assign_by_name.into_iter().collect::<Vec<_>>())
    };
    let prompt =
        |cx: &mut TestAppContext| cx.update_window(handle, |_, window, _| label_of(window, "tool-prompt")).unwrap();

    // Enter while Add room tag waits for its click leaves it waiting.
    cx.update_window(handle, |_, window, cx| window.dispatch_action(Box::new(etk_viewer::AddRoomTag), cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| window.press("enter", cx)).unwrap();
    settle(cx, handle);
    assert!(prompt(cx).starts_with("Add room tag"), "{}", prompt(cx));
    cx.update_window(handle, |_, window, cx| window.press("escape", cx)).unwrap();
    settle(cx, handle);

    // From the Rooms menu while Layers shows: Room types comes forward with
    // the first type selected.
    cx.update_window(handle, |_, window, cx| window.dispatch_action(Box::new(etk_viewer::AddRoomType), cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| click_label(window, "Layers", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert!(window.try_find("room-type-editor").is_none());
        window.dispatch_action(Box::new(etk_viewer::GiveRoomsType), cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, _| assert!(window.try_find("room-type-editor").is_some())).unwrap();

    // A room with a name and no number gives its type to every room of that
    // name, and says how many.
    cx.update_window(handle, |_, window, cx| click_plan(window, &ws, [5_500.0, 1_500.0], cx)).unwrap();
    settle(cx, handle);
    assert_eq!(assigned(cx), 0);
    assert_eq!(by_name(cx), vec![("مستودع".to_string(), "Room type 1".to_string())]);
    assert!(prompt(cx).starts_with("2 rooms named مستودع are Room type 1."), "{}", prompt(cx));
    // Shift+click on the other one takes it off both.
    cx.update_window(handle, |_, window, cx| {
        let offset = ws.read(cx).plan_offset([8_500.0, 1_500.0], cx).expect("the canvas has a camera");
        let shift = ClickOptions::new().with_offset(offset).with_modifiers(gpui_kit::Modifiers::shift());
        window.click_with_options("drawing-canvas", shift, cx);
    })
    .unwrap();
    settle(cx, handle);
    assert_eq!(by_name(cx), vec![]);
    assert!(prompt(cx).starts_with("2 rooms named مستودع have no type now."), "{}", prompt(cx));

    // A click just inside a wall gives the room there its type: the tool
    // picks rooms, so nothing snaps the click onto the wall.
    cx.update_window(handle, |_, window, cx| click_plan(window, &ws, [3_960.0, 1_500.0], cx)).unwrap();
    settle(cx, handle);
    assert_eq!(assigned(cx), 1, "{}", prompt(cx));

    // The Rooms header gives one the type, and its menu says it reaches both.
    cx.update_window(handle, |_, window, cx| window.press("escape", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(label_of(window, ("room-row", 1usize)), "مستودع: 9.00 m²");
        window.click(("room-row", 1usize), cx);
        window.render_frame(cx);
        window.click("rooms-type", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(menu_items(window), ["\u{200E}Applies to 2 rooms named مستودع (off)", "Room type 1", "No type"]);
        click_label(window, "Room type 1", cx);
    })
    .unwrap();
    settle(cx, handle);
    assert_eq!(by_name(cx), vec![("مستودع".to_string(), "Room type 1".to_string())]);
}

/// The left dock's width and the bottom dock's height: the space left of and
/// under the drawing (above the 24 px status bar).
fn docks(window: &mut Window) -> (f32, f32) {
    let canvas = window.find("drawing-canvas").bounds();
    (f32::from(canvas.origin.x), f32::from(window.viewport_size().height - canvas.bottom()) - 24.0)
}

#[gpui_kit::test]
fn docks_come_back_at_their_own_size(cx: &mut TestAppContext) {
    let (handle, _) = open(cx);
    let step = |cx: &mut TestAppContext, f: &dyn Fn(&mut Window, &mut App)| {
        cx.update_window(handle, |_, window, cx| f(window, cx)).unwrap();
        settle(cx, handle);
    };
    let docks = |cx: &mut TestAppContext| cx.update_window(handle, |_, window, _| docks(window)).unwrap();
    // Layers open, and the Rooms panel below the drawing at its own height
    // (16 rem), not its smallest.
    assert_eq!(docks(cx), (320.0, 256.0));

    // Dragged taller, it keeps that height through hiding and showing.
    cx.update_window(handle, |_, window, cx| {
        let handle = window
            .find_all(("resizable-handle", 0usize))
            .into_iter()
            .map(|e| e.bounds())
            .find(|b| b.size.width > b.size.height)
            .expect("the bottom dock's handle");
        let from = handle.center();
        window.drag(from, from - gpui_kit::point(px(0.), px(64.)), cx);
    })
    .unwrap();
    settle(cx, handle);
    let dragged = docks(cx);
    assert!(dragged.0 == 320.0 && (dragged.1 - 320.0).abs() <= 1.0, "{dragged:?}");
    step(cx, &|window, cx| window.press("ctrl-j", cx));
    assert_eq!(docks(cx).1, 0.0);
    step(cx, &|window, cx| window.press("ctrl-j", cx));
    assert_eq!(docks(cx), dragged);

    // So does the left dock.
    cx.update_window(handle, |_, window, cx| {
        let handle = window
            .find_all(("resizable-handle", 0usize))
            .into_iter()
            .map(|e| e.bounds())
            .find(|b| b.size.height > b.size.width)
            .expect("the left dock's handle");
        let from = handle.center();
        window.drag(from, from + gpui_kit::point(px(64.), px(0.)), cx);
    })
    .unwrap();
    settle(cx, handle);
    let dragged = docks(cx);
    assert!((dragged.0 - 384.0).abs() <= 1.0, "{dragged:?}");
    step(cx, &|window, cx| window.press("ctrl-shift-l", cx));
    assert_eq!(docks(cx).0, 0.0);
    step(cx, &|window, cx| window.press("ctrl-shift-l", cx));
    assert_eq!(docks(cx), dragged);
}

#[gpui_kit::test]
fn docks_hidden_at_start_open_at_their_remembered_size(cx: &mut TestAppContext) {
    let (handle, _) = open_remembering(cx, Vec::new(), size(px(1000.), px(700.)), |s| {
        s.layout.layers_open = false;
        s.layout.left_width = Some(400.0);
        s.layout.issues_open = true;
        s.layout.bottom_height = Some(300.0);
    });
    let step = |cx: &mut TestAppContext, f: &dyn Fn(&mut Window, &mut App)| {
        cx.update_window(handle, |_, window, cx| f(window, cx)).unwrap();
        settle(cx, handle);
    };
    let docks = |cx: &mut TestAppContext| cx.update_window(handle, |_, window, _| docks(window)).unwrap();
    assert_eq!(docks(cx), (0.0, 300.0));
    step(cx, &|window, cx| window.press("ctrl-shift-l", cx));
    assert_eq!(docks(cx), (400.0, 300.0));
}

#[gpui_kit::test]
fn the_rooms_header_fits_the_smallest_window(cx: &mut TestAppContext) {
    // The app's smallest window: the header's buttons go to a second line
    // rather than over the count, the unit or each other.
    header_fits(open_rooms_in(cx, size(px(960.), px(600.))).0, cx);
}

#[gpui_kit::test]
fn the_rooms_header_fits_beside_the_widest_left_dock(cx: &mut TestAppContext) {
    // The left dock as wide as the smallest window lets it be (half of it)
    // leaves the bottom dock 480 px.
    let (handle, ws) =
        open_remembering(cx, Vec::new(), size(px(960.), px(600.)), |s| s.layout.left_width = Some(544.0));
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_drawing(rooms_plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        window.press("ctrl-r", cx);
    })
    .unwrap();
    wait_for(cx, handle, "the rooms", |window| !label_of(window, "rooms-summary").is_empty());
    assert_eq!(cx.update_window(handle, |_, window, _| docks(window).0).unwrap(), 480.0);
    header_fits(handle, cx);
}

/// Three 4 × 3 m rooms in metres, named on a layer not named for tags, a
/// plan title beside them, and one room name on a note layer.
fn names_plan() -> Drawing {
    let mut drawing = Drawing::from_polylines(
        &[("A-WALL", [255, 255, 255]), ("A-TEXT", [255, 255, 255]), ("NOTES", [255, 255, 255])],
        &[
            (0, vec![[0.0, 0.0], [12.0, 0.0], [12.0, 3.0], [0.0, 3.0], [0.0, 0.0]]),
            (0, vec![[4.0, 0.0], [4.0, 3.0]]),
            (0, vec![[8.0, 0.0], [8.0, 3.0]]),
        ],
    )
    .with_labels(&[
        (1, "KITCHEN", [2.0, 1.5], 0.3),
        (1, "BED ROOM", [6.0, 1.5], 0.3),
        (1, "Bath", [10.0, 1.5], 0.3),
        (1, "GROUND FLOOR PLAN", [6.0, -2.0], 0.3),
        (2, "Store", [10.0, 2.5], 0.3),
    ]);
    drawing.path = std::env::temp_dir().join("etk-ui-test-moved-away").join("names.dwg");
    drawing
}

/// The open menu's checked items.
fn checked_items(window: &Window) -> Vec<String> {
    window
        .find_all_by_role(Role::MenuItem)
        .iter()
        .filter(|e| e.checked() == Some(true))
        .map(|e| e.label().unwrap_or_default().to_string())
        .collect()
}

/// Hatching drawn as lines on a wall layer stops detection (ADR-0005): the
/// Rooms tab says so, lists no tag as unmeasured for want of a closed
/// outline, and F6 still leaves the plan. Once an outline closes a room, the
/// tag left over says why it wasn't measured.
#[gpui_kit::test]
fn hatching_drawn_as_lines_stops_detection_and_says_so(cx: &mut TestAppContext) {
    use etk_rooms::boq::{Saved, Setup};
    // Two 10 × 10 m rooms; the left one has 12,100 one-millimetre strokes in
    // one square metre.
    let mut strokes = vec![
        (0, vec![[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 10.0], [0.0, 0.0]]),
        (0, vec![[10.0, 0.0], [10.0, 10.0]]),
    ];
    for i in 0..110 {
        for j in 0..110 {
            let (x, y) = (1.0 + 0.009 * f64::from(i), 1.0 + 0.009 * f64::from(j));
            strokes.push((1, vec![[x, y], [x + 0.001, y]]));
        }
    }
    let white = [255, 255, 255];
    let mut drawing =
        Drawing::from_polylines(&[("A-WALL", white), ("A-WINDOW", white), ("A-AREA-IDEN", white)], &strokes)
            .with_labels(&[(2, "G-1", [5.0, 5.0], 0.3), (2, "G-2", [15.0, 5.0], 0.3)]);
    // In metres: packed like hatching in the right unit.
    drawing.units = 6;
    drawing.path = std::env::temp_dir().join("etk-ui-test-moved-away").join("hatch.dwg");
    let (handle, ws) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        // Focus events need an active window, as the app's is.
        window.activate_window();
        ws.update(cx, |ws, cx| ws.open_drawing(drawing, window, cx));
        window.render_frame(cx);
        // It opens on the hatched patch, taken for the main content: zoom out
        // to both rooms.
        window.dispatch_action(Box::new(etk_viewer::ZoomExtents), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.press("ctrl-r", cx);
    })
    .unwrap();
    wait_for(cx, handle, "the note", |window| label_of(window, "rooms-note").contains("hatching"));
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(
            label_of(window, "rooms-note"),
            "Wall lines in view are packed like hatching, so no rooms could be found."
        );
        assert!(window.try_find("rooms-open-tags").is_none(), "its tags aren't listed as unmeasured");
        // No table to focus: F6 goes to the panel's buttons.
        ws.update(cx, |ws, cx| ws.focus_region(Region::Drawing, window, cx));
        window.render_frame(cx);
        window.press("f6", cx);
        window.render_frame(cx);
        window.render_frame(cx);
        assert_eq!(region(&ws, window, cx), Some(Region::BottomPanel));
    })
    .unwrap();

    // The right-hand room outlined: it is measured, and G-1 is listed as
    // not measured because of the hatching, not for an opening.
    let mut setup = Setup::default();
    setup.boundaries.push(vec![[10.0, 0.0], [20.0, 0.0], [20.0, 10.0], [10.0, 10.0], [10.0, 0.0]]);
    let path = scratch("hatch").join("hatch room setup.json");
    Saved { setup, drawing: Some("hatch.dwg".into()) }.write(&path).unwrap();
    cx.update_window(handle, |_, window, cx| ws.update(cx, |ws, cx| ws.open_room_setup_from(path, window, cx)))
        .unwrap();
    wait_for(cx, handle, "the outlined room", |window| label_of(window, "rooms-summary") == "1 room  100.00 m²");
    cx.update_window(handle, |_, window, _| {
        assert!(window.try_find("rooms-note").is_none(), "the table is back");
        assert_eq!(
            label_of(window, "rooms-open-tags"),
            "1 tag not measured. Wall lines in view are packed like hatching: only rooms you outlined (Draw boundary) were measured"
        );
    })
    .unwrap();
}

/// A unit far too small makes the plan in view smaller than a room: the
/// Rooms tab says so and points to the drawing unit, whether the walls crowd
/// like hatching or not, and shows nothing measured in that unit, outlined
/// rooms included (ADR-0005).
#[gpui_kit::test]
fn a_unit_far_too_small_is_not_called_hatching(cx: &mut TestAppContext) {
    use etk_rooms::boq::{Finish, Measure, RoomType, Saved, Setup, Tag};
    let note = "With 1 unit = 1 mm, the plan in view is less than 1 m across, too small to hold rooms.";
    // Drawn in metres, in drawings whose unit says millimetres, with no room
    // names to guess the unit from: two 10 × 10 m rooms, then 12,000
    // one-metre walls over 100 × 60 m, which crowd one 1,000-unit cell.
    let two_rooms = vec![
        (0, vec![[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 10.0], [0.0, 0.0]]),
        (0, vec![[10.0, 0.0], [10.0, 10.0]]),
    ];
    let crowded: Vec<_> = (0..12_000u32)
        .map(|k| {
            let (x, y) = (f64::from(k % 100), 0.5 * f64::from(k / 100));
            (0, vec![[x, y], [x + 1.0, y]])
        })
        .collect();
    let (handle, ws) = open(cx);
    for (name, strokes) in [("tiny-crowded", crowded), ("tiny-rooms", two_rooms)] {
        let mut drawing = Drawing::from_polylines(&[("A-WALL", [255, 255, 255])], &strokes);
        drawing.path = std::env::temp_dir().join("etk-ui-test-moved-away").join(format!("{name}.dwg"));
        cx.update_window(handle, |_, window, cx| {
            ws.update(cx, |ws, cx| ws.open_drawing(drawing, window, cx));
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("rooms-note").is_none(), "{name}: not detected yet");
            window.press("ctrl-r", cx);
        })
        .unwrap();
        wait_for(cx, handle, "the note", |window| label_of(window, "rooms-note").starts_with("With"));
        cx.update_window(handle, |_, window, _| assert_eq!(label_of(window, "rooms-note"), note, "{name}")).unwrap();
    }

    // The left room outlined, tagged and typed would measure 0.0001 m² in
    // millimetres: it is dropped, so nothing is listed, counted, taken off
    // or exported.
    let mut setup = Setup::default();
    setup.boundaries.push(vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 0.0]]);
    setup.tags.push(Tag { number: "G-1".into(), name: String::new(), at: [5.0, 5.0] });
    setup.tags.push(Tag { number: "G-2".into(), name: String::new(), at: [25.0, 5.0] });
    let tiles = Finish { item: "4-2 Tiles".into(), measure: Measure::Floor };
    setup.types.push(RoomType { name: "Store".into(), finishes: vec![tiles] });
    setup.assign.insert("G-1".into(), "Store".into());
    let path = scratch("tiny").join("tiny-rooms room setup.json");
    Saved { setup, drawing: Some("tiny-rooms.dwg".into()) }.write(&path).unwrap();
    cx.update_window(handle, |_, window, cx| ws.update(cx, |ws, cx| ws.open_room_setup_from(path, window, cx)))
        .unwrap();
    wait_until(cx, handle, "the outline measured", |_, cx| {
        ws.read(cx).room_setup(cx).is_some_and(|s| s.boundaries.len() == 1) && !ws.read(cx).detecting_rooms(cx)
    });
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(ws.read(cx).measured_rooms(cx), Some((0.001, Vec::new())));
        assert_eq!(label_of(window, "rooms-note"), note);
        assert!(window.try_find("rooms-summary").is_none(), "no 0.00 m² room");
        assert!(window.try_find("rooms-open-tags").is_none());
        assert_eq!(window.try_find("rooms-export").and_then(|e| e.disabled()), Some(true));
        assert!(ws.read(cx).quantities(cx).is_empty());
        click_label(window, "Quantities", cx);
        window.render_frame(cx);
        assert_eq!(label_of(window, "quantities-note"), "The plan in view is too small to hold rooms in this unit.");
    })
    .unwrap();
    // An export asked for before the unit changed writes nothing.
    let book = scratch("tiny-export").join("rooms.xlsx");
    let before = cx
        .update_window(handle, |_, window, cx| {
            ws.update(cx, |ws, cx| ws.export_rooms_to(book.clone(), window, cx));
            window.notifications(cx).len()
        })
        .unwrap();
    wait_until(cx, handle, "the export's notice", |window, cx| window.notifications(cx).len() > before);
    assert!(!book.exists());
}

/// Rooms > Room names doesn't change while the menu bar has focus: the app
/// rebuilds its menus on a change, which closes the open one. It catches up
/// as focus leaves.
#[gpui_kit::test]
fn the_room_names_menu_waits_while_the_menu_bar_has_focus(cx: &mut TestAppContext) {
    let (handle, ws) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        // Focus events need an active window, as the app's is.
        window.activate_window();
        ws.update(cx, |ws, cx| ws.open_drawing(names_plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        window.press("ctrl-r", cx);
        for _ in 0..4 {
            if region(&ws, window, cx) != Some(Region::MenuBar) {
                window.press("f6", cx);
            }
        }
        assert_eq!(region(&ws, window, cx), Some(Region::MenuBar));
    })
    .unwrap();
    wait_for(cx, handle, "the rooms", |window| label_of(window, "rooms-summary") == "3 rooms  36.00 m²");
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(region(&ws, window, cx), Some(Region::MenuBar));
        let menu = cx.global::<etk_viewer::RoomNamesMenu>();
        assert_eq!((menu.layers.as_ref(), menu.finding), (None, false), "not while the menu bar has focus");
        window.press("f6", cx);
        window.render_frame(cx);
        assert_ne!(region(&ws, window, cx), Some(Region::MenuBar));
        let menu = cx.global::<etk_viewer::RoomNamesMenu>();
        let layers: Vec<&str> = menu.layers.iter().flatten().map(|(l, _)| l.as_str()).collect();
        assert_eq!(layers, ["A-TEXT", "NOTES"], "as focus leaves");
    })
    .unwrap();
}

#[gpui_kit::test]
fn room_names_come_from_the_layer_found_or_chosen(cx: &mut TestAppContext) {
    let (handle, ws) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_drawing(names_plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        window.press("ctrl-r", cx);
    })
    .unwrap();
    // Found: the layer with the most room names inside rooms; the plan's
    // title beside them isn't listed as a room. Then the layers to choose from.
    wait_until(cx, handle, "the rooms and the layers with names", |window, cx| {
        !label_of(window, "rooms-summary").is_empty()
            && cx.try_global::<etk_viewer::RoomNamesMenu>().is_some_and(|m| m.layers.is_some())
    });
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(label_of(window, "rooms-summary"), "3 rooms  36.00 m²");
        assert_eq!(label_of(window, "rooms-names"), "Names: A-TEXT (guessed)");
        assert!(window.try_find(("room-row", 3usize)).is_none(), "no row for the title");
        window.click("rooms-names", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(menu_items(window), ["Find automatically", "A-TEXT (3 room names)", "NOTES (1 room name)"]);
        assert_eq!(checked_items(window), ["Find automatically"]);
        click_label(window, "NOTES (1 room name)", cx);
    })
    .unwrap();
    // A choice is kept in the room setup, and the rooms are found again.
    wait_for(cx, handle, "the rooms named on NOTES", |window| label_of(window, "rooms-summary") == "1 room  12.00 m²");
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(label_of(window, "rooms-names"), "Names: NOTES");
        assert_eq!(label_of(window, ("room-row", 0usize)), "Store: 12.00 m²");
        assert_eq!(ws.read(cx).room_setup(cx).unwrap().names_layer.as_deref(), Some("NOTES"));
        // The title bar's Rooms > Room names shows the same choice.
        let menu = cx.global::<etk_viewer::RoomNamesMenu>();
        assert_eq!(menu.chosen.as_deref(), Some("NOTES"));
        // One Ctrl+Z step puts the guess back.
        window.press("ctrl-z", cx);
    })
    .unwrap();
    wait_for(cx, handle, "the guessed names again", |window| label_of(window, "rooms-summary") == "3 rooms  36.00 m²");
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(label_of(window, "rooms-names"), "Names: A-TEXT (guessed)");
        assert_eq!(ws.read(cx).room_setup(cx).unwrap().names_layer, None);
        // Any layer: right-click its row in Layers.
        window.right_click(("layer", 1usize), cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| click_label(window, "Read room names from layer", cx)).unwrap();
    wait_for(cx, handle, "the names chosen in Layers", |window| label_of(window, "rooms-names") == "Names: A-TEXT");
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(label_of(window, "rooms-summary"), "3 rooms  36.00 m²");
        // A layer that isn't in the drawing (a setup from another one) finds nothing, and says so.
        window.dispatch_action(Box::new(etk_viewer::ReadRoomNames { layer: Some("GONE".into()) }), cx);
    })
    .unwrap();
    wait_for(cx, handle, "no names", |window| label_of(window, "rooms-names") == "Names: none found");
    // Without names the unit can't be guessed either: the plan, drawn in
    // metres, is measured in its header's millimetres. The layers with room
    // names are still offered.
    wait_until(cx, handle, "the layers with names", |_, cx| {
        cx.try_global::<etk_viewer::RoomNamesMenu>().is_some_and(|m| m.layers.is_some())
    });
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(
            label_of(window, "rooms-note"),
            "With 1 unit = 1 mm, the plan in view is less than 1 m across, too small to hold rooms."
        );
        window.click("rooms-names", cx);
    })
    .unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(
            menu_items(window),
            ["Find automatically", "A-TEXT (3 room names)", "NOTES (1 room name)", "GONE"],
            "the choice in use shows too"
        );
        assert_eq!(checked_items(window), ["GONE"]);
        click_label(window, "Find automatically", cx);
    })
    .unwrap();
    wait_for(cx, handle, "found again", |window| label_of(window, "rooms-names") == "Names: A-TEXT (guessed)");
}

/// No item in the Rooms header overlaps another or leaves the dock, and the
/// table still shows a room under it.
fn header_fits(handle: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.update_window(handle, |_, window, _| {
        let dock = window.find("drawing-canvas").bounds();
        let ids = [
            "rooms-summary",
            "rooms-open-tags",
            "rooms-unit",
            "rooms-names",
            "rooms-type",
            "rooms-draw-boundary",
            "rooms-add-tag",
            "rooms-detect",
            "rooms-export",
        ];
        let items: Vec<_> = ids.iter().map(|id| (*id, window.find(*id).bounds())).collect();
        for (i, (a, ab)) in items.iter().enumerate() {
            assert!(ab.left() >= dock.left() && ab.right() <= dock.right(), "{a} leaves the dock: {ab:?}");
            for (b, bb) in &items[i + 1..] {
                assert!(!ab.intersects(bb), "{a} {ab:?} overlaps {b} {bb:?}");
            }
        }
        // The table still shows rooms under the header.
        assert_eq!(label_of(window, ("room-row", 0usize)), "G-2: 18.00 m²");
    })
    .unwrap();
}

/// Two rooms either side of a wall 0.2 m thick, with an opening 1 m wide in
/// it and no door drawn.
fn archway_plan() -> Drawing {
    let mut drawing = Drawing::from_polylines(
        &[("A-WALL", [255, 255, 255]), ("A-AREA-IDEN", [255, 255, 255])],
        &[
            (0, vec![[0.0, 0.0], [10_000.0, 0.0], [10_000.0, 3_000.0], [0.0, 3_000.0], [0.0, 0.0]]),
            (0, vec![[5_000.0, 0.0], [5_000.0, 1_000.0], [5_200.0, 1_000.0], [5_200.0, 0.0]]),
            (0, vec![[5_000.0, 3_000.0], [5_000.0, 2_000.0], [5_200.0, 2_000.0], [5_200.0, 3_000.0]]),
        ],
    )
    .with_labels(&[(1, "G-1", [2_500.0, 1_500.0], 300.0), (1, "G-2", [7_500.0, 1_500.0], 300.0)]);
    drawing.path = std::env::temp_dir().join("etk-ui-test-moved-away").join("archway.dwg");
    drawing
}

#[gpui_kit::test]
fn two_room_numbers_in_one_space_are_an_opening_to_check(cx: &mut TestAppContext) {
    let rooms = Menu::new("Rooms").items([MenuItem::action("Next opening to check", etk_viewer::NextRoomCheck)]);
    let (handle, ws) = open_with_menus(cx, vec![rooms.owned()]);
    // One room, no wall between its two numbers.
    let mut drawing = Drawing::from_polylines(
        &[("A-WALL", [255, 255, 255]), ("A-AREA-IDEN", [255, 255, 255])],
        &[(0, vec![[0.0, 0.0], [10_000.0, 0.0], [10_000.0, 3_000.0], [0.0, 3_000.0], [0.0, 0.0]])],
    )
    .with_labels(&[(1, "G-1", [2_500.0, 1_500.0], 300.0), (1, "G-2", [7_500.0, 1_500.0], 300.0)]);
    drawing.path = std::env::temp_dir().join("etk-ui-test-moved-away").join("shared.dwg");
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_drawing(drawing, window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        window.press("ctrl-r", cx);
    })
    .unwrap();
    wait_for(cx, handle, "the rooms", |window| !label_of(window, "rooms-summary").is_empty());
    cx.update_window(handle, |_, window, _| {
        assert_eq!(label_of(window, "rooms-summary"), "1 room  30.00 m²");
        assert_eq!(label_of(window, "rooms-checks"), "1 opening to check");
    })
    .unwrap();
    // The count goes to it and says why it is listed.
    cx.update_window(handle, |_, window, cx| window.click("rooms-checks", cx)).unwrap();
    settle(cx, handle);
    cx.update_window(handle, |_, window, _| {
        assert_eq!(label_of(window, "rooms-checks"), "Opening 1 of 1: two room numbers in one space");
    })
    .unwrap();
}

#[gpui_kit::test]
fn openings_to_check_are_counted_and_gone_to(cx: &mut TestAppContext) {
    let rooms = Menu::new("Rooms").items([MenuItem::action("Next opening to check", etk_viewer::NextRoomCheck)]);
    let (handle, ws) = open_with_menus(cx, vec![rooms.owned()]);
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_drawing(archway_plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        window.press("ctrl-r", cx);
    })
    .unwrap();
    wait_for(cx, handle, "the rooms", |window| !label_of(window, "rooms-summary").is_empty());
    let whole = cx
        .update_window(handle, |_, window, _| {
            // The opening is closed at both faces of its wall, and counted once.
            assert_eq!(label_of(window, "rooms-summary"), "2 rooms  29.40 m²");
            assert_eq!(label_of(window, "rooms-checks"), "1 opening to check");
            zoom(window)
        })
        .unwrap();
    // The count goes to it: the plan closes in on the opening, and the count
    // says which one is shown and why it is listed.
    cx.update_window(handle, |_, window, cx| window.click("rooms-checks", cx)).unwrap();
    settle(cx, handle);
    let close = cx
        .update_window(handle, |_, window, _| {
            assert_eq!(label_of(window, "rooms-checks"), "Opening 1 of 1: closed with no door drawn");
            zoom(window)
        })
        .unwrap();
    assert_ne!(close, whole);

    // Zoomed away, Rooms > Next opening to check comes back to it, and so does F8.
    for by_menu in [true, false] {
        cx.update_window(handle, |_, window, cx| window.dispatch_action(Box::new(etk_viewer::ZoomExtents), cx))
            .unwrap();
        settle(cx, handle);
        assert_ne!(cx.update_window(handle, |_, window, _| zoom(window)).unwrap(), close);
        if by_menu {
            for _ in 0..4 {
                let at_menus =
                    cx.update_window(handle, |_, window, cx| region(&ws, window, cx)).unwrap() == Some(Region::MenuBar);
                if at_menus {
                    break;
                }
                cx.update_window(handle, |_, window, cx| window.press("f6", cx)).unwrap();
                settle(cx, handle);
            }
            cx.update_window(handle, |_, window, cx| window.press("enter", cx)).unwrap();
            settle(cx, handle);
            cx.update_window(handle, |_, window, cx| click_menu_item(window, "Next opening to check", cx)).unwrap();
        } else {
            cx.update_window(handle, |_, window, cx| window.press("f8", cx)).unwrap();
        }
        settle(cx, handle);
        assert_eq!(cx.update_window(handle, |_, window, _| zoom(window)).unwrap(), close, "by menu: {by_menu}");
    }

    // A plan with a wall and no opening lists nothing.
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_drawing(rooms_plan(), window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        window.press("ctrl-r", cx);
    })
    .unwrap();
    wait_for(cx, handle, "the rooms", |window| !label_of(window, "rooms-summary").is_empty());
    cx.update_window(handle, |_, window, _| assert!(window.try_find("rooms-checks").is_none())).unwrap();
}
