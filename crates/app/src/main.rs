//! Etqan Toolkit: the window, theme and menus around the drawing viewer.

// No console window behind the app on Windows (kept in debug builds for logs).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

// mimalloc returns memory to the system after a drawing opens: loading the
// largest office drawing peaks at ~2.4 GB, of which only the compact model stays.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod assets;
mod menus;
mod theme;

use etk_viewer::persist::{self, WindowMode};
use etk_viewer::{APP_NAME, Workspace};
use gpui_kit::component::{TitleBar, menu::AppMenuBar};
use gpui_kit::{App, AppContext as _, Bounds, WindowBounds, WindowOptions, point, px, size};

fn main() {
    // A drawing passed on the command line opens at start-up.
    let path = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    gpui_kit::application().with_assets(assets::AppAssets).run(move |cx: &mut App| {
        gpui_kit::init(cx);
        // Before the theme and menus, which use what was remembered.
        persist::init(cx);
        theme::init(cx);
        // Keys first: menus read the keymap when they are built.
        etk_viewer::init(cx);
        menus::bind_keys(cx);
        let menu_bar = AppMenuBar::new(cx);
        menus::install(&menu_bar, cx);

        let options = WindowOptions {
            window_bounds: Some(window_bounds(cx)),
            window_min_size: Some(size(px(960.), px(600.))),
            app_id: Some("etqan-toolkit".into()),
            ..TitleBar::window_options()
        };
        let opened = gpui_kit::open_window(options, cx, move |window, cx| {
            window.set_window_title(APP_NAME);
            cx.new(|cx| Workspace::new(menu_bar, window, cx))
        });
        // The window opens on the executor (gpui-kit 0.13).
        cx.spawn(async move |cx| match opened.await {
            Ok((handle, workspace)) => {
                // A drawing passed in wins; otherwise the last session comes back.
                let _ = handle.update(cx, |_, window, cx| {
                    workspace.update(cx, |ws, cx| match path {
                        Some(path) => ws.open_path(path, window, cx),
                        None => ws.restore_session(window, cx),
                    })
                });
            }
            Err(e) => {
                eprintln!("{APP_NAME} could not open its window: {e:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
}

/// Where the window opens (DESIGN §5.3): as it was left, if that still fits
/// on a connected display; on first run maximised, restoring to about 75% of
/// the work area. Wayland ignores the position.
fn window_bounds(cx: &App) -> WindowBounds {
    let work = cx.primary_display().map(|d| d.visible_bounds());
    let fallback = || {
        let (w, h) = work.map(|b| (b.size.width * 0.75, b.size.height * 0.75)).unwrap_or((px(1280.), px(800.)));
        WindowBounds::Maximized(Bounds::centered(None, size(w.max(px(960.)), h.max(px(600.))), cx))
    };
    let Some(saved) = persist::state(cx).and_then(|s| s.window) else { return fallback() };
    if !(saved.width >= 960. && saved.height >= 600. && saved.x.is_finite() && saved.y.is_finite()) {
        return fallback();
    }
    let mut bounds = Bounds::new(point(px(saved.x), px(saved.y)), size(px(saved.width), px(saved.height)));
    if let Some(work) = work {
        // Never larger than the screen it opens on (a smaller monitor now).
        bounds.size.width = bounds.size.width.min(work.size.width);
        bounds.size.height = bounds.size.height.min(work.size.height);
        // A maximised window restores to a real window, not one the size of the screen.
        let near_full = bounds.size.width > work.size.width * 0.9 && bounds.size.height > work.size.height * 0.9;
        if saved.mode != WindowMode::Windowed && near_full {
            bounds = Bounds::centered(None, size(work.size.width * 0.75, work.size.height * 0.75), cx);
        }
    }
    let on_screen = cx.displays().iter().any(|d| d.bounds().intersects(&bounds));
    if !on_screen {
        // The display it was on is gone: same size, centred on the main one.
        bounds = Bounds::centered(None, bounds.size, cx);
    }
    match saved.mode {
        WindowMode::Windowed => WindowBounds::Windowed(bounds),
        WindowMode::Maximized => WindowBounds::Maximized(bounds),
        WindowMode::Fullscreen => WindowBounds::Fullscreen(bounds),
    }
}
