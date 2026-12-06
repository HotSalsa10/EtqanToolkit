//! Fonts for text (docs/DESIGN.md §2.7: say what is missing).
//!
//! acadrust draws text whose font it can't load in its own stand-in font and
//! says nothing, and it reads SHX files only in part (see [`crate::shx`]).
//! So we find each SHX font ourselves, in the given folders and ignoring
//! letter case as Windows does, redraw it in a form acadrust reads, and hand
//! it over as bytes.
//! TrueType text we set ourselves ([`crate::text`]). acadrust 0.6.9 finds a
//! TrueType font only as a file with the exact name a style gives, so we
//! give it a folder holding a file under each of those names (ADR-0004).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use acadrust::CadDocument;
use acadrust::entities::EntityType;

use crate::faces::Finder;
use crate::text::Typesetter;

/// A font that text needs but that couldn't be used.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MissingFont {
    /// The font the drawing asks for: "xarb.shx", "arial.ttf", "Montserrat".
    pub name: String,
    /// Texts drawn in a stand-in font because of it.
    pub texts: usize,
    /// Found here, but not in a format we can read.
    pub unreadable: Option<PathBuf>,
    /// A TrueType (or other outline) font rather than SHX.
    pub truetype: bool,
    /// The font drawn instead, for TrueType: "Arial". `None` is acadrust's
    /// simple stroke font.
    pub stand_in: Option<String>,
}

pub(crate) struct Fonts {
    /// For acadrust: each name a style uses, and the font's bytes.
    pub files: Vec<(String, Vec<u8>)>,
    /// Most texts first.
    pub missing: Vec<MissingFont>,
    /// For acadrust: a file under each name a TrueType style asks for.
    pub names: Option<NamesDir>,
    /// The font each file in `names` stands for, by lower-case file name:
    /// a font number in `typesetter`.
    pub truetype: HashMap<String, usize>,
    pub typesetter: Typesetter,
}

/// A folder of our own in the temporary folder, deleted when dropped.
pub(crate) struct NamesDir(PathBuf);

impl NamesDir {
    fn new() -> Option<NamesDir> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("etk-font-names-{}-{n}", std::process::id()));
        // Left over from a run that crashed with the same process id.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).ok()?;
        Some(NamesDir(dir))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Put `font` here as `name`: a link where the system allows, a copy
    /// otherwise. acadrust reads it only for the widths of words that
    /// follow a change of formatting in multi-line text.
    fn place(&self, name: &str, font: &Path) -> bool {
        let to = self.0.join(name);
        if to.exists() {
            return true;
        }
        #[cfg(unix)]
        if std::os::unix::fs::symlink(font, &to).is_ok() {
            return true;
        }
        std::fs::hard_link(font, &to).is_ok() || std::fs::copy(font, &to).is_ok()
    }
}

impl Drop for NamesDir {
    fn drop(&mut self) {
        // Holds only the links and copies `place` made.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The file acadrust 0.6.9 looks for when a style asks for `name`: the name
/// itself if it ends in .ttf, otherwise the name with .ttf added (it accepts
/// no other extension). `None` if no file can have that name here.
fn names_file(name: &str) -> Option<String> {
    let base = Path::new(name).file_name()?.to_str()?;
    let file = if base.to_ascii_lowercase().ends_with(".ttf") { base.to_string() } else { format!("{base}.ttf") };
    (!file.starts_with('.')).then_some(file)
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
    walk(dirs).0
}

/// The .shx files in `dirs` and below, as [`index`], and the TrueType ones.
fn walk(dirs: &[PathBuf]) -> (HashMap<String, PathBuf>, Vec<PathBuf>) {
    let mut found = HashMap::new();
    let mut outline = Vec::new();
    let mut visited = 0;
    for dir in dirs {
        let mut stack = vec![(dir.clone(), 0)];
        while let Some((dir, depth)) = stack.pop() {
            visited += 1;
            if visited > FOLDERS_MAX {
                return (found, outline);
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
                } else if [".ttf", ".otf", ".ttc"].iter().any(|ext| name.ends_with(ext)) {
                    outline.push(path);
                }
            }
            // Visit subfolders in name order, the first one first.
            subdirs.sort();
            stack.extend(subdirs.into_iter().rev().map(|d| (d, depth + 1)));
        }
    }
    (found, outline)
}

/// The names of `missing` fonts that `dir` has.
pub fn found_in(dir: &Path, missing: &[MissingFont]) -> Vec<String> {
    let (shx, outline) = walk(&[dir.to_path_buf()]);
    let local = if missing.iter().any(|m| m.truetype) { Some(Finder::local_only(&outline)) } else { None };
    missing
        .iter()
        .filter(|m| match &local {
            Some(local) if m.truetype => local.has(&m.name),
            _ => candidates(&m.name).iter().any(|c| shx.contains_key(&c.to_ascii_lowercase())),
        })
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
    let (on_disk, outline) = walk(dirs);
    let mut fonts = Fonts {
        files: Vec::new(),
        missing: Vec::new(),
        names: None,
        truetype: HashMap::new(),
        typesetter: Typesetter::new(Finder::new(&outline)),
    };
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
                truetype(&mut fonts, &mut missing, &style.font_file, &style.true_type_font, n);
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
                    unreadable: path.cloned(),
                    ..Default::default()
                });
                entry.texts += n;
            }
            None => {}
        }
    }
    // A font no text uses changes nothing the user can see.
    fonts.missing = missing.into_values().filter(|m| m.texts > 0).collect();
    fonts.missing.sort_by(|a, b| b.texts.cmp(&a.texts).then_with(|| a.name.cmp(&b.name)));
    fonts
}

/// Find the TrueType font of a style that names `file` and `family`, or a
/// stand-in, and put it where acadrust will look.
fn truetype(fonts: &mut Fonts, missing: &mut BTreeMap<String, MissingFont>, file: &str, family: &str, n: usize) {
    let (file, family) = (file.trim(), family.trim());
    // acadrust looks for the file first, then the family.
    let asked = if file.is_empty() { family } else { file };
    let Some(name) = names_file(asked) else { return };
    let key = name.to_ascii_lowercase();
    // Another style asks for the same font.
    if fonts.truetype.contains_key(&key) || missing.contains_key(&key) {
        if let Some(m) = missing.get_mut(&key) {
            m.texts += n;
        }
        return;
    }
    let ts = &mut fonts.typesetter;
    let found = ts.finder().find(file, family);
    let (font, path) = match found.as_ref().and_then(|face| Some((ts.font(face)?, face.path.clone()))) {
        Some(ok) => ok,
        None => {
            let stand_in = ts.finder().stand_in();
            let font = stand_in.as_ref().and_then(|face| Some((ts.font(face)?, face.path.clone())));
            // Named after the file, as the drawing gives it, or the family.
            let shown = file.rsplit(['\\', '/']).next().filter(|f| !f.is_empty()).unwrap_or(family);
            missing.insert(
                key.clone(),
                MissingFont {
                    name: shown.to_string(),
                    texts: n,
                    unreadable: found.map(|f| f.path),
                    truetype: true,
                    stand_in: font.as_ref().and(stand_in.map(|f| f.family)),
                },
            );
            // Nothing at all to draw with: acadrust's stroke font stays.
            let Some(font) = font else { return };
            font
        }
    };
    if fonts.names.is_none() {
        fonts.names = NamesDir::new();
    }
    if let Some(names) = &fonts.names
        && names.place(&name, &path)
    {
        fonts.truetype.insert(key, font);
    }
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
    fn truetype_names_become_the_files_acadrust_looks_for() {
        assert_eq!(names_file("arial.ttf").as_deref(), Some("arial.ttf"));
        assert_eq!(names_file("ARIALN.TTF").as_deref(), Some("ARIALN.TTF"));
        assert_eq!(names_file("Sakkal Majalla").as_deref(), Some("Sakkal Majalla.ttf"));
        assert_eq!(names_file("font.otf").as_deref(), Some("font.otf.ttf"), "it takes .ttf only");
        assert_eq!(names_file(""), None);
    }

    #[test]
    fn fonts_are_found_in_subfolders_whatever_their_case() {
        let root = std::env::temp_dir().join(format!("etk-fonts-{}", std::process::id()));
        let fonts = root.join("AutoCAD 2024").join("Fonts");
        std::fs::create_dir_all(&fonts).unwrap();
        std::fs::write(fonts.join("XARB.SHX"), b"not read here").unwrap();
        let found = index(std::slice::from_ref(&root));
        assert_eq!(found.get("xarb.shx"), Some(&fonts.join("XARB.SHX")));
        let missing = |name: &str| MissingFont { name: name.into(), texts: 1, ..Default::default() };
        assert_eq!(found_in(&root, &[missing("xarb.shx"), missing("jadid.shx")]), vec!["xarb.shx".to_string()]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
