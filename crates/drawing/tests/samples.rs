//! Checks against real office drawings.
//!
//! The drawings are private and never committed. Point `ETK_SAMPLES` at a
//! folder of .dwg files; without it these tests pass without checking anything.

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
        assert_eq!(d.item_size.len(), d.fills.len() + d.strokes.len(), "{name}: item tables out of step");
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
