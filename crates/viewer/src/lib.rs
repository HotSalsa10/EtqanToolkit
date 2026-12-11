//! The drawing viewer: open a DWG, look around it, turn layers on and off.
//!
//! [`Workspace`] is the window's content. It owns the open drawing and
//! composes the canvas, the Layers and Sheets panel, the Issues panel and the
//! status bar. The shell (`etk-app`) owns the window, theme and menus.

mod actions;
mod boundary;
mod canvas;
mod document;
mod export;
mod format;
mod help;
mod issues;
mod item_list;
mod item_picker;
mod layers;
mod palette;
pub mod persist;
mod quantities;
mod recent;
mod rooms;
mod setup_file;
mod sheets;
mod tiles;
mod types;
mod workspace;

pub use actions::*;
pub use recent::menu_labels as recent_menu_labels;
pub use rooms::{NamesItem, RoomNamesMenu, names_items};
pub use workspace::{APP_NAME, Region, Workspace};

use gpui_kit::App;

/// Register key bindings. Call before building menus, so menus show shortcuts.
pub fn init(cx: &mut App) {
    actions::bind_keys(cx);
}
