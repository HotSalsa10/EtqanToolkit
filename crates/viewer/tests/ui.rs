//! The viewer in a headless window, driven through real input events.

use etk_drawing::Drawing;
use etk_viewer::Workspace;
use gpui_kit::component::{GlobalState, WindowExt as _, menu::AppMenuBar};
use gpui_kit::test::{ClickOptions, TestWindowExt};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Menu, MenuItem, MouseButton, ScrollDelta, TestAppContext, Window,
    WindowBounds, WindowOptions, point, px, size,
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
    Drawing::from_polylines(&[("Walls", [255, 0, 0]), ("Furniture", [0, 200, 0])], &lines)
}

fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Workspace>) {
    // Tiles render on rayon's threads, so finished tiles wake the UI from
    // outside the test scheduler. The checks below do not depend on that timing.
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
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
