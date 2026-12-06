//! Fonts for text (docs/DESIGN.md §2.7: say what is missing).
//!
//! acadrust draws text whose font it can't load in its own stand-in font and
//! says nothing, and it reads SHX files only in part (see [`crate::shx`]).
//! So we find each SHX font ourselves, in the given folders and ignoring
//! letter case as Windows does, redraw it in a form acadrust reads, and hand
//! it over as bytes.
//! Folders are never given to acadrust: it would also pick up TrueType files,
//! which we don't draw yet, and that text would vanish.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use acadrust::CadDocument;
use acadrust::entities::EntityType;

/// An SHX font that text needs but that couldn't be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingFont {
    /// The file name the drawing asks for: "xarb.shx".
    pub name: String,
    /// Texts drawn in a stand-in font because of it.
    pub texts: usize,
    /// Found here, but not in a format we can read.
    pub unreadable: Option<PathBuf>,
}

pub(crate) struct Fonts {
    /// For acadrust: each name a style uses, and the font's bytes.
    pub files: Vec<(String, Vec<u8>)>,
    /// Most texts first.
    pub missing: Vec<MissingFont>,
    /// Texts whose style uses a TrueType (or PostScript) font.
    pub truetype_texts: usize,
}

/// Subfolders searched below each font folder, so choosing
/// "C:\Program Files\Autodesk" finds "AutoCAD 2024\Fonts".
const DEPTH: usize = 3;
/// Folders looked at in all, so choosing a whole drive stays quick.
const FOLDERS_MAX: usize = 2000;
/// Bigger files aren't fonts.
const FILE_MAX: u64 = 32 << 20;

/// What a text style's font is.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Face {
    /// Candidate file names, the first as the drawing names it.
    Shx(Vec<String>),
    TrueType,
    /// No font named: acadrust's stand-in is all there is.
    None,
}

fn face(font_file: &str, true_type_font: &str) -> Face {
    // Drawings may keep the folder of the PC that saved them.
    let file = font_file.rsplit(['\\', '/']).next().unwrap_or("").trim();
    let lower = file.to_ascii_lowercase();
    // Any other font file is an outline font (TrueType, or PostScript .pfb).
    if lower.rsplit_once('.').is_some_and(|(_, ext)| ext != "shx") {
        return Face::TrueType;
    }
    if file.is_empty() {
        return if true_type_font.trim().is_empty() { Face::None } else { Face::TrueType };
    }
    if Path::new(file).extension().is_some() {
        Face::Shx(vec![file.to_string()])
    } else {
        // "txt" means txt.shx.
        Face::Shx(vec![format!("{file}.shx")])
    }
}

/// Every .shx file in `dirs` and below, by lower-case name; the
/// first folder that has a name wins.
pub fn index(dirs: &[PathBuf]) -> HashMap<String, PathBuf> {
    let mut found = HashMap::new();
    let mut visited = 0;
    for dir in dirs {
        let mut stack = vec![(dir.clone(), 0)];
        while let Some((dir, depth)) = stack.pop() {
            visited += 1;
            if visited > FOLDERS_MAX {
                return found;
            }
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            let mut subdirs = Vec::new();
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(kind) = entry.file_type() else { continue };
                if kind.is_dir() {
                    if depth < DEPTH {
                        subdirs.push(path);
                    }
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if name.ends_with(".shx") {
                    found.entry(name).or_insert(path);
                }
            }
            // Visit subfolders in name order, the first one first.
            subdirs.sort();
            stack.extend(subdirs.into_iter().rev().map(|d| (d, depth + 1)));
        }
    }
    found
}

/// The names of `missing` fonts that `dir` has.
pub fn found_in(dir: &Path, missing: &[MissingFont]) -> Vec<String> {
    let found = index(&[dir.to_path_buf()]);
    missing
        .iter()
        .filter(|m| candidates(&m.name).iter().any(|c| found.contains_key(&c.to_ascii_lowercase())))
        .map(|m| m.name.clone())
        .collect()
}

fn candidates(name: &str) -> Vec<String> {
    match face(name, "") {
        Face::Shx(names) => names,
        _ => vec![name.to_string()],
    }
}

/// The number of texts in each text style, by lower-case style name.
fn texts_per_style(doc: &CadDocument) -> HashMap<String, usize> {
    let mut texts: HashMap<String, usize> = HashMap::new();
    let mut add = |style: &str| *texts.entry(style.to_ascii_lowercase()).or_default() += 1;
    for entity in doc.entities() {
        match entity {
            EntityType::Text(t) => add(&t.style),
            EntityType::MText(t) => add(&t.style),
            EntityType::AttributeDefinition(a) => add(&a.text_style),
            EntityType::Insert(insert) => insert.attributes.iter().for_each(|a| add(&a.text_style)),
            _ => {}
        }
    }
    texts
}

pub(crate) fn resolve(doc: &CadDocument, dirs: &[PathBuf]) -> Fonts {
    let texts = texts_per_style(doc);
    let on_disk = index(dirs);
    let mut fonts = Fonts { files: Vec::new(), missing: Vec::new(), truetype_texts: 0 };
    // Per font file (lower case): what became of it, and its texts.
    let mut missing: BTreeMap<String, MissingFont> = BTreeMap::new();
    let mut loaded: HashMap<String, Option<Vec<u8>>> = HashMap::new();
    for style in doc.text_styles.iter() {
        // Shape-only styles hold linetype symbols; acadrust skips, and
        // reports, any text set in one whose file is missing.
        let n = if style.is_shape_file { 0 } else { texts.get(&style.name.to_ascii_lowercase()).copied().unwrap_or(0) };
        let names = match face(&style.font_file, &style.true_type_font) {
            Face::Shx(names) => names,
            Face::TrueType => {
                fonts.truetype_texts += n;
                continue;
            }
            Face::None => continue,
        };
        let path = names.iter().find_map(|name| on_disk.get(&name.to_ascii_lowercase()));
        let bytes = path.and_then(|path| {
            loaded.entry(path.to_string_lossy().into_owned()).or_insert_with(|| read_font(path)).clone()
        });
        match bytes {
            Some(bytes) => {
                // acadrust matches this against the style's own spelling.
                let key = style.font_file.trim().to_string();
                if !fonts.files.iter().any(|(k, _)| k.eq_ignore_ascii_case(&key)) {
                    fonts.files.push((key, bytes));
                }
            }
            // A font no text uses changes nothing the user can see.
            None if n > 0 => {
                let entry = missing.entry(names[0].to_ascii_lowercase()).or_insert_with(|| MissingFont {
                    name: names[0].clone(),
                    texts: 0,
                    unreadable: path.cloned(),
                });
                entry.texts += n;
            }
            None => {}
        }
    }
    fonts.missing = missing.into_values().collect();
    fonts.missing.sort_by(|a, b| b.texts.cmp(&a.texts).then_with(|| a.name.cmp(&b.name)));
    fonts
}

/// A font file's bytes in a layout acadrust reads, or `None` if it isn't a
/// shape font we can read (big fonts, damaged files).
fn read_font(path: &Path) -> Option<Vec<u8>> {
    if std::fs::metadata(path).ok()?.len() > FILE_MAX {
        return None;
    }
    crate::shx::for_acadrust(&std::fs::read(path).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_name_shx_truetype_or_nothing() {
        assert_eq!(face("xarb.shx", ""), Face::Shx(vec!["xarb.shx".into()]));
        assert_eq!(face("C:\\Fonts\\XARB.SHX", ""), Face::Shx(vec!["XARB.SHX".into()]));
        assert_eq!(face("txt", ""), Face::Shx(vec!["txt.shx".into()]));
        assert_eq!(face("ARIALN.TTF", "Arial Narrow"), Face::TrueType);
        assert_eq!(face("", "Andalus"), Face::TrueType);
        assert_eq!(face("sasb____.pfb", ""), Face::TrueType, "PostScript fonts are outline fonts too");
        assert_eq!(face("", ""), Face::None);
    }

    #[test]
    fn fonts_are_found_in_subfolders_whatever_their_case() {
        let root = std::env::temp_dir().join(format!("etk-fonts-{}", std::process::id()));
        let fonts = root.join("AutoCAD 2024").join("Fonts");
        std::fs::create_dir_all(&fonts).unwrap();
        std::fs::write(fonts.join("XARB.SHX"), b"not read here").unwrap();
        let found = index(std::slice::from_ref(&root));
        assert_eq!(found.get("xarb.shx"), Some(&fonts.join("XARB.SHX")));
        let missing = |name: &str| MissingFont { name: name.into(), texts: 1, unreadable: None };
        assert_eq!(found_in(&root, &[missing("xarb.shx"), missing("jadid.shx")]), vec!["xarb.shx".to_string()]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
