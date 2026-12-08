//! TrueType text from file to glyphs (ADR-0004), on a drawing written here,
//! so the test needs no private files.

use std::path::{Path, PathBuf};

use acadrust::entities::{EntityType, MText, Text};
use acadrust::tables::{Layer, TextStyle};
use acadrust::types::Vector3;
use acadrust::{CadDocument, DwgWriter};
use etk_drawing::{LoadOptions, load};

fn fonts() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fonts")
}

fn style(name: &str, file: &str, family: &str) -> TextStyle {
    TextStyle { font_file: file.into(), true_type_font: family.into(), ..TextStyle::new(name) }
}

/// Our folders for acadrust in the temporary folder.
fn names_folders() -> usize {
    let mine = format!("etk-font-names-{}-", std::process::id());
    std::fs::read_dir(std::env::temp_dir())
        .map(|d| d.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&mine)).count())
        .unwrap_or(0)
}

/// Each test loads with a fonts folder, which puts one of our folders in
/// the temporary folder while it reads: one at a time, so a test counting
/// them sees only its own.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn arabic_in_truetype_fonts_is_set_whole_and_missing_fonts_are_named() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut doc = CadDocument::new();
    // Only its family name, and in the fonts folder.
    doc.text_styles.add(style("ARABIC", "", "Noto Sans Arabic")).unwrap();
    // A file no PC has: a stand-in draws it.
    doc.text_styles.add(style("GONE", "no-such-font.ttf", "No Such Font")).unwrap();
    // Arabic stored as AutoCAD writes it, one code per letter: سهو.
    let room = MText { style: "ARABIC".into(), ..MText::with_value(r"\U+0633\U+0647\U+0648", Vector3::ZERO) };
    doc.add_entity(EntityType::MText(Box::new(room.with_height(1.0)))).unwrap();
    let tag = Text { style: "GONE".into(), ..Text::with_value("G-1", Vector3::new(0.0, -3.0, 0.0)) };
    doc.add_entity(EntityType::Text(tag.with_height(1.0))).unwrap();
    let path = std::env::temp_dir().join(format!("etk-truetype-{}.dwg", std::process::id()));
    DwgWriter::write_to_file(&path, &doc).unwrap();

    let d = load(&path, &LoadOptions { font_dirs: vec![fonts()], ..Default::default() }).unwrap();
    std::fs::remove_file(&path).unwrap();

    assert_eq!(d.texts.len(), 2, "each text is one item, not one per letter");
    let glyphs: Vec<usize> = (0..2).map(|i| d.texts.glyphs(i).len()).collect();
    assert!(glyphs.contains(&3), "three joined letters: {glyphs:?}");
    let missing: Vec<_> = d.report.missing_fonts.iter().map(|f| (f.name.as_str(), f.texts, f.truetype)).collect();
    assert_eq!(missing, [("no-such-font.ttf", 1, true)], "the folder's font is found");
    assert!(d.report.missing_fonts[0].stand_in.is_some(), "a stand-in is named");
    assert_eq!(names_folders(), 0, "the folder for acadrust is gone");
}

#[test]
fn lines_of_multi_line_text_stay_on_their_texts_layer() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // acadrust 0.6.9 sends each line of multi-line text without its owner,
    // so it would land on layer 0 (owners.rs).
    let mut doc = CadDocument::new();
    doc.text_styles.add(style("TAGS", "", "Noto Sans")).unwrap();
    doc.layers.add(Layer::new("A-AREA-IDEN")).unwrap();
    doc.layers.add(Layer::new("A-NOTE")).unwrap();
    let mut tag = MText { style: "TAGS".into(), ..MText::with_value(r"G-1\PLobby", Vector3::ZERO) }.with_height(1.0);
    tag.common.layer = "A-AREA-IDEN".into();
    doc.add_entity(EntityType::MText(Box::new(tag))).unwrap();
    // The same words elsewhere on another layer: the nearer text owns a line.
    let mut note = MText { style: "TAGS".into(), ..MText::with_value(r"G-1\PLobby", Vector3::new(100.0, 0.0, 0.0)) }
        .with_height(1.0);
    note.common.layer = "A-NOTE".into();
    doc.add_entity(EntityType::MText(Box::new(note))).unwrap();
    let path = std::env::temp_dir().join(format!("etk-mtext-layers-{}.dwg", std::process::id()));
    DwgWriter::write_to_file(&path, &doc).unwrap();

    let d = load(&path, &LoadOptions { font_dirs: vec![fonts()], ..Default::default() }).unwrap();
    std::fs::remove_file(&path).unwrap();

    let layer_of = |i: usize| d.layers[d.texts.layer[i] as usize].name.as_str();
    let mut lines: Vec<(String, &str, bool)> =
        (0..d.texts.len()).map(|i| (d.texts.text[i].to_string(), layer_of(i), d.texts.xf[i][4] > 50.0)).collect();
    lines.sort();
    assert_eq!(
        lines,
        [
            ("G-1".into(), "A-AREA-IDEN", false),
            ("G-1".into(), "A-NOTE", true),
            ("Lobby".into(), "A-AREA-IDEN", false),
            ("Lobby".into(), "A-NOTE", true),
        ]
    );
}
