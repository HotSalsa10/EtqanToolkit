//! A dimension's lines are marked, on a drawing written here: whatever
//! layer it is on, a dimension bounds nothing.

use acadrust::entities::{Dimension, DimensionLinear, EntityType, Line};
use acadrust::tables::{BlockRecord, Layer, TableEntry};
use acadrust::types::Vector3;
use acadrust::{CadDocument, DwgWriter};
use etk_drawing::{LoadOptions, flags, load};

#[test]
fn a_dimensions_lines_are_marked_and_a_walls_are_not() {
    let mut doc = CadDocument::new();
    doc.layers.add(Layer::new("WALL")).unwrap();
    let mut wall = Line::from_coords(0.0, -1.0, 0.0, 20.0, -1.0, 0.0);
    wall.common.layer = "WALL".into();
    doc.add_entity(EntityType::Line(wall)).unwrap();
    // As AutoCAD saves a dimension: its picture in a block of its own, drawn
    // through it, on layer 0 so that it takes the dimension's layer.
    let mut record = BlockRecord::new("*D1");
    let block = doc.allocate_handle();
    record.set_handle(block);
    doc.block_records.add(record).unwrap();
    for [x0, y0, x1, y1] in [[0.0, 0.5, 0.0, 6.0], [20.0, 0.5, 20.0, 6.0], [0.0, 5.0, 20.0, 5.0]] {
        let mut line = Line::from_coords(x0, y0, 0.0, x1, y1, 0.0);
        line.common.owner_handle = block;
        doc.add_entity(EntityType::Line(line)).unwrap();
    }
    let mut dimension = DimensionLinear::horizontal(Vector3::ZERO, Vector3::new(20.0, 0.0, 0.0));
    dimension.definition_point = Vector3::new(0.0, 5.0, 0.0);
    dimension.base.block_name = "*D1".into();
    dimension.base.common.layer = "WALL".into();
    doc.add_entity(EntityType::Dimension(Box::new(Dimension::Linear(dimension)))).unwrap();
    let path = std::env::temp_dir().join(format!("etk-dimensions-{}.dwg", std::process::id()));
    DwgWriter::write_to_file(&path, &doc).unwrap();

    let d = load(&path, &LoadOptions::default()).unwrap();
    std::fs::remove_file(&path).unwrap();

    let s = &d.strokes;
    let is_wall = |i: usize| s.points(i).iter().all(|p| (p[1] + 1.0).abs() < 1e-9);
    let walls: Vec<usize> = (0..s.len()).filter(|&i| is_wall(i)).collect();
    assert_eq!(walls.len(), 1, "the wall is one stroke");
    assert_eq!(s.flags[walls[0]] & flags::DIM, 0, "the wall is no dimension");
    let others: Vec<usize> = (0..s.len()).filter(|&i| !is_wall(i)).collect();
    assert_eq!(others.len(), 3, "the dimension's picture is drawn");
    assert!(others.iter().all(|&i| s.flags[i] & flags::DIM != 0), "every line of the dimension is marked");
    assert!(others.iter().all(|&i| d.layers[s.layer[i] as usize].name == "WALL"), "on the dimension's layer");
}
