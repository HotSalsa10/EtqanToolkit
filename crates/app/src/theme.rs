//! The product theme (docs/DESIGN.md §4.2), replacing gpui-kit's default look.

use std::rc::Rc;

use gpui_kit::App;
use gpui_kit::component::{Theme, ThemeMode, ThemeSet};

const THEMES: &str = include_str!("../assets/theme.json");

pub fn init(cx: &mut App) {
    let set: ThemeSet = serde_json::from_str(THEMES).expect("assets/theme.json is valid (checked by a test)");
    Theme::update(cx, |theme| {
        // Light first, then dark: the last applied mode becomes current.
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            if let Some(config) = set.themes.iter().find(|t| t.mode == mode) {
                theme.apply_config(&Rc::new(config.clone()));
            }
        }
    });
}

pub fn set_mode(mode: ThemeMode, cx: &mut App) {
    Theme::change(mode, None, cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_file_parses_and_has_both_modes() {
        let set: ThemeSet = serde_json::from_str(THEMES).unwrap();
        assert!(set.themes.iter().any(|t| t.mode == ThemeMode::Dark));
        assert!(set.themes.iter().any(|t| t.mode == ThemeMode::Light));
        assert!(set.themes.iter().all(|t| t.font_size == Some(14.0)));
    }
}
