//! Checks against real office drawings.
//!
//! The drawings are private and never committed. Point `ETK_SAMPLES` at a
//! folder of .dwg files; without it these tests pass without checking anything.
//! The font check also needs `ETK_FONT_DIRS`: folders of SHX fonts.

use std::path::PathBuf;

use etk_drawing::{LoadOptions, load};

fn samples() -> Vec<PathBuf> {
    let Some(dir) = std::env::var_os("ETK_SAMPLES").map(PathBuf::from) else {
        eprintln!("ETK_SAMPLES is not set; skipping the sample-drawing checks");
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        eprintln!("no sample drawings at {}; skipping", dir.display());
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dwg")))
        .collect();
    files.sort();
    files
}

/// One test walks every file in turn, so only one large drawing is in memory at a time.
#[test]
fn every_sample_opens_with_geometry_layers_and_a_usable_view() {
    for path in samples() {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let d = load(&path, &LoadOptions::default()).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        assert!(d.item_count() > 0, "{name}: no geometry");
        assert!(d.index.is_some(), "{name}: no index");
        assert!(!d.layers.is_empty(), "{name}: no layers");
        assert!(!d.content.is_empty(), "{name}: empty content box");
        let v = d.initial_view();
        assert!(v.intersects(&d.bounds), "{name}: initial view misses the drawing");
        let items = d.fills.len() + d.strokes.len() + d.texts.len();
        assert_eq!(d.item_size.len(), items, "{name}: item tables out of step");
        let per_layer: u32 = d.layers.iter().map(|l| l.items).sum();
        assert_eq!(per_layer as usize, d.item_count(), "{name}: layer item counts don't add up");
        eprintln!("{name}: {} items, {} layers, open {:.0} ms", d.item_count(), d.layers.len(), d.timings.total_ms());
    }
}

/// acadrust and cadkit are independent DWG readers; they must agree on how
/// many entities model space holds.
#[test]
fn acadrust_and_cadkit_agree_on_model_space_entity_counts() {
    for path in samples() {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let ours = acadrust::DwgReader::from_file_with_options(
            &path,
            acadrust::DwgReadOptions::default().without_roundtrip_data(),
        )
        .and_then(|mut r| r.read())
        .unwrap_or_else(|e| panic!("{name}: acadrust: {e}"))
        .model_space_entities()
        .count();
        let theirs = cadkit::open(&path).unwrap_or_else(|e| panic!("{name}: cadkit: {e}"));
        let theirs =
            theirs.models.iter().find(|m| m.name.eq_ignore_ascii_case("Model")).map(|m| m.entities.len()).unwrap_or(0);
        assert_eq!(ours, theirs, "{name}: acadrust and cadkit disagree on model-space entities");
    }
}

/// Every missing font that is in the font folders is found and read.
#[test]
fn fonts_in_the_font_folders_are_found_and_read() {
    let Some(dirs) = std::env::var_os("ETK_FONT_DIRS").map(|v| std::env::split_paths(&v).collect::<Vec<_>>()) else {
        eprintln!("ETK_FONT_DIRS is not set; skipping the font check");
        return;
    };
    let on_disk = etk_drawing::fonts::index(&dirs);
    let mut checked = 0;
    for path in samples() {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let without = load(&path, &LoadOptions::default()).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        let with = load(&path, &LoadOptions { font_dirs: dirs.clone(), ..Default::default() })
            .unwrap_or_else(|e| panic!("{name}: {e:#}"));
        for font in &without.report.missing_fonts {
            if !on_disk.contains_key(&font.name.to_ascii_lowercase()) {
                continue;
            }
            checked += 1;
            let still = with.report.missing_fonts.iter().find(|f| f.name.eq_ignore_ascii_case(&font.name));
            assert!(still.is_none(), "{name}: {} is in the font folders but {still:?}", font.name);
        }
    }
    eprintln!("{checked} missing fonts were found in the font folders");
}
