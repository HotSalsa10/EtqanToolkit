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
        let texts = plural(font.texts, "text", "texts");
        out.push(match &font.unreadable {
            None => Issue {
                effect: Effect::Approximate,
                title: format!("SHX font {} not found", font.name),
                consequence: format!("{texts} drawn in a stand-in font"),
                path: None,
            },
            Some(path) => Issue {
                effect: Effect::Approximate,
                title: format!("SHX font {} can't be read", font.name),
                consequence: format!("{texts} drawn in a stand-in font"),
                path: Some(path.display().to_string()),
            },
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
    if r.truetype_texts > 0 {
        out.push(Issue {
            effect: Effect::Approximate,
            title: plural(r.truetype_texts, "text in a TrueType font", "texts in TrueType fonts"),
            consequence: "Drawn in a stand-in font for now; Arabic in them doesn't show".into(),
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
    let verb = if many { "are" } else { "is" };
    // Fonts alone: say what they change. Old Arabic fonts draw Arabic
    // letters for Latin keys, so without the font those keys show.
    if r.missing_xrefs == 0 && r.missing_images.is_empty() {
        let texts: usize = r.missing_fonts.iter().map(|f| f.texts).sum();
        let texts = plural(texts, "text uses", "texts use");
        return Some(format!(
            "{missing} {verb} missing, so {texts} a stand-in font; Arabic may show as Latin letters."
        ));
    }
    Some(format!("{missing} {verb} missing."))
}

/// The drawing would show more with the right fonts folder.
pub(crate) fn fonts_missing(d: &Drawing) -> bool {
    !d.report.missing_fonts.is_empty()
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

    fn with_fonts(fonts: &[(&str, usize)]) -> Drawing {
        let mut d = Drawing::from_polylines(&[("0", [255, 255, 255])], &[(0, vec![[0.0, 0.0], [1.0, 1.0]])]);
        d.report.missing_fonts = fonts
            .iter()
            .map(|(name, texts)| etk_drawing::MissingFont { name: name.to_string(), texts: *texts, unreadable: None })
            .collect();
        d
    }

    #[test]
    fn missing_fonts_say_how_many_texts_they_change() {
        let d = with_fonts(&[("xarb.shx", 706), ("romans.shx", 1)]);
        assert_eq!(
            summary(&d).unwrap(),
            "2 SHX fonts are missing, so 707 texts use a stand-in font; Arabic may show as Latin letters."
        );
        let found = issues(&d);
        assert_eq!(found[0].title, "SHX font xarb.shx not found");
        assert_eq!(found[0].consequence, "706 texts drawn in a stand-in font");
        assert_eq!(found[1].consequence, "1 text drawn in a stand-in font");
        assert!(fonts_missing(&d));

        let mut d = with_fonts(&[("bigfont.shx", 3)]);
        d.report.missing_fonts[0].unreadable = Some("/fonts/bigfont.shx".into());
        d.report.missing_xrefs = 1;
        assert_eq!(summary(&d).unwrap(), "1 SHX font and 1 external reference are missing.");
        assert_eq!(issues(&d)[0].title, "SHX font bigfont.shx can't be read");
        assert_eq!(issues(&d)[0].path.as_deref(), Some("/fonts/bigfont.shx"));
        assert!(fonts_missing(&d), "another folder may have a copy that can be read");
    }
}
