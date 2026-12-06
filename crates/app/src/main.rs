//! Etqan Toolkit: the window, theme and menus around the drawing viewer.

// mimalloc returns memory to the system after a drawing opens: loading the
// largest office drawing peaks at ~2.4 GB, of which only the compact model stays.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod assets;
mod menus;
mod theme;

use etk_viewer::{APP_NAME, Workspace};
use gpui_kit::component::{TitleBar, menu::AppMenuBar};
use gpui_kit::{App, AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};

fn main() {
    // A drawing passed on the command line opens at start-up.
    let path = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    gpui_kit::application().with_assets(assets::AppAssets).run(move |cx: &mut App| {
        gpui_kit::init(cx);
        theme::init(cx);
        // Keys first: menus read the keymap when they are built.
        etk_viewer::init(cx);
        menus::bind_keys(cx);
        let menu_bar = AppMenuBar::new(cx);
        menus::install(&menu_bar, cx);

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Maximized(Bounds::centered(None, size(px(1280.), px(800.)), cx))),
            window_min_size: Some(size(px(960.), px(600.))),
            app_id: Some("etqan-toolkit".into()),
            ..TitleBar::window_options()
        };
        let opened = gpui_kit::open_window(options, cx, |window, cx| {
            window.set_window_title(APP_NAME);
            cx.new(|cx| Workspace::new(menu_bar.clone(), window, cx))
        });
        match opened {
            Ok((handle, workspace)) => {
                if let Some(path) = path {
                    let _ = handle
                        .update(cx, |_, window, cx| workspace.update(cx, |ws, cx| ws.open_path(path, window, cx)));
                }
            }
            Err(e) => {
                eprintln!("{APP_NAME} could not open its window: {e:#}");
                cx.quit();
            }
        }
        cx.activate(true);
    });
}
