//! gpui-kit's component icons plus the Lucide icons the viewer adds.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

gpui_kit::assets::icon_assets!(
    ViewerIcons,
    [Lightbulb, LightbulbOff, Snowflake, Lock, TriangleAlert, CircleAlert, Dot, X]
);

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = ViewerIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ViewerIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An icon missing from the bundle draws nothing, and nothing says so.
    #[test]
    fn every_icon_the_viewer_uses_is_bundled() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../viewer/src");
        let mut checked = 0;
        for entry in std::fs::read_dir(src).unwrap() {
            let code = std::fs::read_to_string(entry.unwrap().path()).unwrap();
            for name in code.split("Lucide::").skip(1) {
                let name: String = name.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
                let mut file = String::new();
                for (i, c) in name.chars().enumerate() {
                    if c.is_ascii_uppercase() && i > 0 {
                        file.push('-');
                    }
                    file.push(c.to_ascii_lowercase());
                }
                let path = format!("icons/{file}.svg");
                assert!(AppAssets.load(&path).unwrap().is_some(), "Lucide::{name} ({path}) is not bundled");
                checked += 1;
            }
        }
        assert!(checked > 10, "found the viewer's icons");
    }
}
