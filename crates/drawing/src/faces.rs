//! Find TrueType fonts (docs/decisions/0004-truetype-text.md).
//!
//! A text style names a font file ("arial.ttf"), a family ("Sakkal
//! Majalla"), or both. We look in the chosen font folders first, then in the
//! fonts installed on this PC. When a font isn't anywhere, a plain sans-serif
//! stands in and the report names it.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use fontdb::{Database, FaceInfo, Source, Style};

/// One face of a font file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Face {
    pub path: PathBuf,
    /// The face within a collection (.ttc); 0 otherwise.
    pub index: u32,
    pub family: String,
}

/// Families that stand in for a font that isn't found: Arial where Windows
/// is, and fonts with the same widths elsewhere.
const STAND_INS: &[&str] = &["Arial", "Liberation Sans", "Arimo", "Helvetica", "Noto Sans", "DejaVu Sans"];

/// Families asked, in order, for characters a font doesn't have; Windows
/// does the same for Arabic in a Latin font. The Noto and DejaVu fonts are
/// for Linux, where the Windows ones are missing.
const FALLBACKS: &[&str] = &[
    "Arial",
    "Tahoma",
    "Segoe UI",
    "Arial Unicode MS",
    "Noto Sans Arabic",
    "Noto Naskh Arabic",
    "Liberation Sans",
    "DejaVu Sans",
    "Noto Sans",
    "Segoe UI Symbol",
];

/// The fonts installed on this PC, read once.
fn system() -> &'static Database {
    static SYSTEM: OnceLock<Database> = OnceLock::new();
    SYSTEM.get_or_init(|| {
        let mut db = Database::new();
        db.load_system_fonts();
        db
    })
}

pub(crate) struct Finder {
    /// Fonts in the chosen folders.
    local: Database,
    /// Fonts installed on this PC; `None` to look at the folders only.
    system: Option<&'static Database>,
}

impl Finder {
    /// `files`: the TrueType files found in the chosen font folders.
    pub fn new(files: &[PathBuf]) -> Finder {
        Finder { system: Some(system()), ..Finder::local_only(files) }
    }

    /// Only the fonts in `files`, to see what a folder has.
    pub fn local_only(files: &[PathBuf]) -> Finder {
        let mut local = Database::new();
        for file in files {
            // A file that isn't a font is skipped here.
            let _ = local.load_font_file(file);
        }
        Finder { local, system: None }
    }

    fn dbs(&self) -> impl Iterator<Item = &Database> {
        std::iter::once(&self.local).chain(self.system)
    }

    /// Whether the folders have a font with this file or family name.
    pub fn has(&self, name: &str) -> bool {
        self.local.faces().any(|f| {
            file_name(f).is_some_and(|n| n.eq_ignore_ascii_case(name))
                || f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(name))
        })
    }

    /// The font a style names: its file first, then its family.
    pub fn find(&self, file: &str, family: &str) -> Option<Face> {
        let file = file.rsplit(['\\', '/']).next().unwrap_or("").trim();
        if !file.is_empty() {
            for db in self.dbs() {
                let found = db.faces().filter(|f| file_name(f).is_some_and(|n| n.eq_ignore_ascii_case(file)));
                // The first face of a collection is its regular one.
                if let Some(face) = found.min_by_key(|f| f.index) {
                    return Some(to_face(face));
                }
            }
        }
        self.family(family.trim())
    }

    /// The regular face of a family, ignoring letter case.
    pub fn family(&self, family: &str) -> Option<Face> {
        // "@Arial Unicode MS" is Windows' name for its vertical writing.
        let family = family.trim_start_matches('@');
        if family.is_empty() {
            return None;
        }
        for db in self.dbs() {
            let found = db.faces().filter(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(family)));
            if let Some(face) = found.min_by_key(|f| (f.style != Style::Normal, f.weight.0.abs_diff(400), f.index)) {
                return Some(to_face(face));
            }
        }
        None
    }

    /// The font used when the one a style names isn't found.
    pub fn stand_in(&self) -> Option<Face> {
        STAND_INS.iter().find_map(|f| self.family(f)).or_else(|| {
            let query = fontdb::Query { families: &[fontdb::Family::SansSerif], ..Default::default() };
            let system = self.system?;
            system.face(system.query(&query)?).map(to_face)
        })
    }

    /// Fonts to take characters from that a text's own font doesn't have.
    pub fn fallbacks(&self) -> Vec<Face> {
        let mut faces: Vec<Face> = Vec::new();
        for family in FALLBACKS {
            if let Some(face) = self.family(family)
                && !faces.contains(&face)
            {
                faces.push(face);
            }
        }
        faces
    }
}

fn path_of(face: &FaceInfo) -> Option<&Path> {
    match &face.source {
        Source::File(path) | Source::SharedFile(path, _) => Some(path),
        Source::Binary(_) => None,
    }
}

fn file_name(face: &FaceInfo) -> Option<&str> {
    path_of(face)?.file_name()?.to_str()
}

fn to_face(face: &FaceInfo) -> Face {
    Face {
        path: path_of(face).map(Path::to_path_buf).unwrap_or_default(),
        index: face.index,
        family: face.families.first().map(|(n, _)| n.clone()).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> Finder {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fonts");
        Finder::local_only(&[dir.join("NotoSans-Regular.ttf"), dir.join("NotoSansArabic-Regular.ttf")])
    }

    #[test]
    fn fonts_are_found_by_file_or_family_whatever_the_case() {
        let f = folder();
        let by_file = f.find("C:\\Fonts\\NOTOSANS-REGULAR.TTF", "").unwrap();
        assert_eq!(by_file.family, "Noto Sans");
        assert_eq!(f.find("", "noto sans arabic").unwrap().family, "Noto Sans Arabic");
        assert_eq!(f.find("missing.ttf", "Noto Sans").unwrap(), by_file, "the family when the file is missing");
        assert_eq!(f.find("missing.ttf", "Missing"), None);
        assert_eq!(f.find("", "@Noto Sans").unwrap(), by_file, "vertical names are the same font");
        assert!(f.has("notosansarabic-regular.ttf") && f.has("NOTO SANS") && !f.has("Arial"));
        assert_eq!(f.stand_in().unwrap().family, "Noto Sans");
        let fallbacks: Vec<String> = f.fallbacks().into_iter().map(|f| f.family).collect();
        assert_eq!(fallbacks, ["Noto Sans Arabic", "Noto Sans"]);
    }
}
