//! A test plan and two saved app states, for screenshots of the real app
//! on GitHub's Windows machine (.github/workflows/windows.yml): Arabic room
//! names, room types and items in the tables, the Room types editor and
//! the Quantities tab, drawn by Windows' own text system.
//!
//! `cargo run -p etk-viewer --example windows_screens -- <folder>` writes
//! `<folder>/plan.dwg`, and `state-rooms/state.json` and
//! `state-quantities/state.json` beside it, each opening the plan with its
//! room setup; the app finds them through `ETK_STATE_DIR`.

use std::path::{Path, PathBuf};

use acadrust::entities::{EntityType, Line, MText};
use acadrust::tables::{Layer, TextStyle};
use acadrust::types::Vector3;
use acadrust::{CadDocument, DwgWriter};
use etk_rooms::boq::{Finish, Measure, RoomType, Setup};
use etk_viewer::persist::{DrawingMemory, RecentDrawing, State};

/// Four rooms in metres: a hall, an office, a WC and a store.
const WALLS: [[f64; 4]; 7] = [
    [0.0, 0.0, 20.0, 0.0],
    [20.0, 0.0, 20.0, 10.0],
    [20.0, 10.0, 0.0, 10.0],
    [0.0, 10.0, 0.0, 0.0],
    [8.0, 0.0, 8.0, 10.0],
    [14.0, 0.0, 14.0, 10.0],
    [14.0, 5.0, 20.0, 5.0],
];

/// Number, name and where the tag goes.
const TAGS: [(&str, &str, [f64; 2]); 4] = [
    ("G-1", "قاعة", [4.0, 5.0]),
    ("G-2", "مكتب", [11.0, 5.0]),
    ("G-3", "دورة مياه", [17.0, 2.5]),
    ("G-4", "مستودع", [17.0, 7.5]),
];

fn plan(path: &Path) {
    let mut doc = CadDocument::new();
    doc.layers.add(Layer::new("A-WALL")).unwrap();
    doc.layers.add(Layer::new("A-AREA-IDEN")).unwrap();
    // Arial has Arabic on every Windows PC.
    let style = TextStyle { font_file: "arial.ttf".into(), true_type_font: "Arial".into(), ..TextStyle::new("TAGS") };
    doc.text_styles.add(style).unwrap();
    for [x0, y0, x1, y1] in WALLS {
        let mut line = Line::from_coords(x0, y0, 0.0, x1, y1, 0.0);
        line.common.layer = "A-WALL".into();
        doc.add_entity(EntityType::Line(line)).unwrap();
    }
    for (number, name, [x, y]) in TAGS {
        let text = format!("{number}\\P{name}");
        let mut tag =
            MText { style: "TAGS".into(), ..MText::with_value(&text, Vector3::new(x, y, 0.0)) }.with_height(0.3);
        tag.common.layer = "A-AREA-IDEN".into();
        doc.add_entity(EntityType::MText(Box::new(tag))).unwrap();
    }
    DwgWriter::write_to_file(path, &doc).unwrap();
}

fn setup() -> Setup {
    let finish = |item: &str, measure| Finish { item: item.into(), measure };
    let mut setup = Setup {
        types: vec![
            RoomType {
                name: "قاعات".into(),
                finishes: vec![
                    finish("4-1 بلاط تيرازو", Measure::Floor),
                    finish("3-1 أسقف جبسية", Measure::Ceiling),
                    finish("1-1 لياسة", Measure::Walls { height_m: 4.1 }),
                ],
            },
            RoomType {
                name: "Office".into(),
                finishes: vec![
                    finish("4-1 بلاط تيرازو", Measure::Floor),
                    finish("3-1 أسقف جبسية", Measure::Ceiling),
                    finish("6-1 Paint", Measure::Walls { height_m: 3.0 }),
                ],
            },
            RoomType {
                name: "دورات مياه".into(),
                finishes: vec![
                    finish("4-2 بورسلين", Measure::Floor),
                    finish("3-2 أسقف مقاومة للرطوبة", Measure::Ceiling),
                    finish("5-2 تكسية جدران سيراميك", Measure::Walls { height_m: 2.4 }),
                ],
            },
        ],
        ..Setup::default()
    };
    // The store keeps no type, so the Quantities tab says so.
    for (number, kind) in [("G-1", "قاعات"), ("G-2", "Office"), ("G-3", "دورات مياه")] {
        setup.assign.insert(number.into(), kind.into());
    }
    setup
}

/// The app's state with the plan open, the Room types tab on the left and
/// `bottom_tab` below.
fn state(plan: &Path, bottom_tab: usize) -> State {
    let mut state = State::default();
    state.layout.layers_open = true;
    state.layout.issues_open = true;
    state.layout.left_tab = 2;
    state.layout.bottom_tab = bottom_tab;
    state.layout.left_width = Some(320.0);
    state.layout.bottom_height = Some(240.0);
    state.session = Some(plan.to_path_buf());
    state.recent.push(RecentDrawing { path: plan.to_path_buf(), opened: 0 });
    state.drawings.push(DrawingMemory { path: plan.to_path_buf(), setup: setup(), ..DrawingMemory::default() });
    state
}

fn main() {
    let dir = PathBuf::from(std::env::args_os().nth(1).expect("usage: windows_screens <folder>"));
    std::fs::create_dir_all(&dir).unwrap();
    // Not canonicalize: on Windows it gives a \\?\ path, which the title would show.
    let dir = std::path::absolute(&dir).unwrap();
    let path = dir.join("plan.dwg");
    plan(&path);
    for (name, tab) in [("rooms", 0), ("quantities", 2)] {
        let folder = dir.join(format!("state-{name}"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("state.json"), serde_json::to_string_pretty(&state(&path, tab)).unwrap()).unwrap();
    }
    println!("{}", path.display());
}
