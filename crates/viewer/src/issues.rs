//! What the viewer could not read or show (docs/DESIGN.md §2.7, §10):
//! listed, never silently substituted.

use etk_drawing::Drawing;

use crate::format::{count, plural};

/// How much an issue changes what the user sees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    /// Shown, but not as in AutoCAD (a stand-in font or hatch).
    Approximate,
    /// Not shown at all.
    Missing,
    /// Information only.
    Note,
}

#[derive(Clone, Debug)]
pub(crate) struct Issue {
    pub effect: Effect,
    /// What it is: "SHX font arabic.shx".
    pub title: String,
    /// What it does to the drawing: "Text in this font is drawn with a stand-in font".
    pub consequence: String,
    /// A path the user may want to copy.
    pub path: Option<String>,
}

pub(crate) fn issues(d: &Drawing) -> Vec<Issue> {
    let r = &d.report;
    let mut out = Vec::new();
    for font in &r.missing_fonts {
        out.push(Issue {
            effect: Effect::Approximate,
            title: format!("SHX font {font} not found"),
            consequence: "Text in this font is drawn with a stand-in font; Arabic text may show as Latin letters"
                .into(),
            path: None,
        });
    }
    if r.missing_xrefs > 0 {
        out.push(Issue {
            effect: Effect::Missing,
            title: format!("{} not found", plural(r.missing_xrefs, "external reference", "external references")),
            consequence: "Not drawn".into(),
            path: None,
        });
    }
    for image in &r.missing_images {
        out.push(Issue {
            effect: Effect::Missing,
            title: format!("Image {} not found", short_name(image)),
            consequence: "Not drawn".into(),
            path: Some(image.clone()),
        });
    }
    for (kind, n) in &r.stand_ins {
        out.push(Issue {
            effect: Effect::Approximate,
            title: format!("{} {}", count(*n), kind_label(kind, *n)),
            consequence: "Drawn as stand-ins, not their real pattern".into(),
            path: None,
        });
    }
    if r.ttf_text_runs > 0 {
        out.push(Issue {
            effect: Effect::Missing,
            title: plural(r.ttf_text_runs, "text in a TrueType font", "texts in TrueType fonts"),
            consequence: "Not drawn yet".into(),
            path: None,
        });
    }
    if r.images > 0 {
        out.push(Issue {
            effect: Effect::Missing,
            title: plural(r.images, "raster image", "raster images"),
            consequence: "Not drawn yet".into(),
            path: None,
        });
    }
    if r.infinite_lines > 0 {
        out.push(Issue {
            effect: Effect::Missing,
            title: plural(r.infinite_lines, "ray or construction line", "rays and construction lines"),
            consequence: "Not drawn yet".into(),
            path: None,
        });
    }
    for (reason, n) in &r.other_skipped {
        out.push(Issue {
            effect: Effect::Missing,
            title: format!("{} skipped: {reason}", plural(*n, "object", "objects")),
            consequence: "Not drawn".into(),
            path: None,
        });
    }
    if d.units == 0 {
        out.push(Issue {
            effect: Effect::Note,
            title: "Drawing units are not set".into(),
            consequence: "Coordinates show without units".into(),
            path: None,
        });
    }
    out
}

/// One line for the banner above the canvas, naming the biggest problems.
pub(crate) fn summary(d: &Drawing) -> Option<String> {
    let r = &d.report;
    let mut parts = Vec::new();
    if !r.missing_fonts.is_empty() {
        parts.push(plural(r.missing_fonts.len(), "SHX font", "SHX fonts"));
    }
    if r.missing_xrefs > 0 {
        parts.push(plural(r.missing_xrefs, "external reference", "external references"));
    }
    if !r.missing_images.is_empty() {
        parts.push(plural(r.missing_images.len(), "image", "images"));
    }
    if parts.is_empty() {
        return None;
    }
    let missing = match parts.len() {
        1 => parts.remove(0),
        _ => {
            let last = parts.pop().unwrap_or_default();
            format!("{} and {last}", parts.join(", "))
        }
    };
    let many = r.missing_fonts.len() + r.missing_xrefs + r.missing_images.len() > 1;
    Some(format!("{missing} {} missing.", if many { "are" } else { "is" }))
}

fn short_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// acadrust names entity kinds in its own words ("hatch", "HATCH"); make them readable.
fn kind_label(kind: &str, n: usize) -> String {
    let k = kind.to_lowercase();
    if n == 1 {
        k
    } else if k.ends_with('h') {
        format!("{k}es")
    } else {
        format!("{k}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_names_strip_windows_and_unix_folders() {
        assert_eq!(short_name("C:\\Jobs\\site photo.jpg"), "site photo.jpg");
        assert_eq!(short_name("/a/b.png"), "b.png");
        assert_eq!(kind_label("HATCH", 3), "hatches");
    }
}
