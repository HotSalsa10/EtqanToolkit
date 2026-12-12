//! The done test for rooms (ADR-0005): our areas against an engineer's own
//! take-off.
//!
//! The office measures a floor by tracing its rooms over a copy of the plan
//! and hatching them, one hatch per BOQ item; AutoCAD's hatch area goes into
//! the take-off sheet. A drawing with such hatches is its own answer key.
//!
//! The drawings are private and never committed. Point `ETK_SAMPLES` at
//! them and list the cases in `$ETK_SAMPLES/rooms-answers.txt`, one a line:
//!
//! ```text
//! <file.dwg> | <x0,y0,x1,y1: the plan> | <metres per unit> | <layer of the hatches>
//! ```
//!
//! Each hatch is matched to the plan by the shift that puts most of its
//! corners on the plan's wall lines. Every traced outline of whole rooms
//! (it and the rooms whose tags it holds differ by at most 5% of its area;
//! a tracing of part of a room is for another item) must hold rooms adding
//! up to its area within 1%.
//!
//! A tracing that differs for a reason that is understood is listed under
//! its case, and then our area must stay what the line says, to 0.05 m²:
//!
//! ```text
//! known | <the rooms, as printed> | <the tracing's m²> | <ours, m²> | <why>
//! ```
//!
//! Every tracing that holds a room tag is printed, compared or not: one that
//! is far off is either for part of a room or a room found wrong, and only
//! looking tells which.

use std::path::PathBuf;

use acadrust::entities::{BoundaryEdge, EntityType};
use etk_drawing::{LoadOptions, Rect, load};
use etk_rooms::{Settings, contains, find, plan};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::single::SingleFloatOverlay;

struct Case {
    file: PathBuf,
    view: Rect,
    unit_m: f64,
    layer: String,
    known: Vec<Known>,
}

/// A tracing known to differ from the rooms it holds.
struct Known {
    rooms: String,
    theirs: f64,
    ours: f64,
}

fn cases() -> Vec<Case> {
    let Some(dir) = std::env::var_os("ETK_SAMPLES").map(PathBuf::from) else {
        eprintln!("ETK_SAMPLES is not set; skipping the take-off check");
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(dir.join("rooms-answers.txt")) else {
        eprintln!("no rooms-answers.txt in ETK_SAMPLES; skipping the take-off check");
        return Vec::new();
    };
    let mut cases: Vec<Case> = Vec::new();
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let f: Vec<&str> = l.split('|').map(str::trim).collect();
        if f[0] == "known" {
            let known = Known { rooms: f[1].to_string(), theirs: f[2].parse().unwrap(), ours: f[3].parse().unwrap() };
            cases.last_mut().expect("a known line comes under its case").known.push(known);
            continue;
        }
        let v: Vec<f64> = f[1].split(',').map(|n| n.trim().parse().unwrap()).collect();
        cases.push(Case {
            file: dir.join(f[0]),
            view: Rect::new([v[0], v[1]], [v[2], v[3]]),
            unit_m: f[2].parse().unwrap(),
            layer: f[3].to_string(),
            known: Vec::new(),
        });
    }
    cases
}

/// The outlines of each hatch on `layer`, as straight-sided loops.
fn hatches(path: &PathBuf, layer: &str) -> Vec<(u64, Vec<Vec<[f64; 2]>>)> {
    let doc =
        acadrust::DwgReader::from_file_with_options(path, acadrust::DwgReadOptions::default().without_roundtrip_data())
            .and_then(|mut r| r.read())
            .unwrap();
    let mut out = Vec::new();
    for e in doc.model_space_entities() {
        let EntityType::Hatch(h) = e else { continue };
        if h.common.layer != layer {
            continue;
        }
        let mut loops = Vec::new();
        for path in &h.paths {
            let mut pts = Vec::new();
            for edge in &path.edges {
                match edge {
                    BoundaryEdge::Line(l) => pts.push([l.start.x, l.start.y]),
                    BoundaryEdge::Polyline(p) => pts.extend(p.vertices.iter().map(|v| [v.x, v.y])),
                    BoundaryEdge::CircularArc(a) => {
                        let (s, mut t) = (a.start_angle, a.end_angle);
                        if t < s {
                            t += std::f64::consts::TAU;
                        }
                        for k in 0..16 {
                            let mut ang = s + (t - s) * f64::from(k) / 16.0;
                            if !a.counter_clockwise {
                                ang = -ang;
                            }
                            pts.push([a.center.x + a.radius * ang.cos(), a.center.y + a.radius * ang.sin()]);
                        }
                    }
                    _ => {}
                }
            }
            if pts.len() >= 3 {
                loops.push(pts);
            }
        }
        out.push((h.common.handle.value(), loops));
    }
    out
}

fn signed(c: &[[f64; 2]]) -> f64 {
    let mut a = 0.0;
    for i in 0..c.len() {
        let (p, q) = (c[i], c[(i + 1) % c.len()]);
        a += p[0] * q[1] - q[0] * p[1];
    }
    a / 2.0
}

fn area(c: &[[f64; 2]]) -> f64 {
    signed(c).abs()
}

/// The shift along one axis that lands most of `values` on `targets`, with
/// how many it lands. Rounded to 1 cm in metres.
fn best_shift(values: &[f64], targets: &[f64], step: f64) -> (f64, usize) {
    let key = |v: f64| (v / step).round() as i64;
    let mut vals: Vec<i64> = values.iter().map(|&v| key(v)).collect();
    vals.sort_unstable();
    vals.dedup();
    let mut tg: Vec<i64> = targets.iter().map(|&v| key(v)).collect();
    tg.sort_unstable();
    tg.dedup();
    let mut counts = std::collections::HashMap::new();
    for v in &vals {
        for t in &tg {
            *counts.entry(v - t).or_insert(0usize) += 1;
        }
    }
    let (shift, n) = counts.into_iter().max_by_key(|&(s, n)| (n, -s.abs())).unwrap_or((0, 0));
    (shift as f64 * step, n * 100 / vals.len().max(1))
}

#[test]
fn room_areas_match_the_engineers_traced_take_off() {
    for case in cases() {
        let name = case.file.file_name().unwrap().to_string_lossy().to_string();
        let d = load(&case.file, &LoadOptions::default()).unwrap();
        let plan = plan(&d, case.view);
        let found = find(&plan, &Settings::new(case.unit_m));
        let step = 0.01 / case.unit_m;
        let xs: Vec<f64> = plan.lines.iter().flat_map(|l| [l[0][0], l[1][0]]).collect();
        let ys: Vec<f64> = plan.lines.iter().flat_map(|l| [l[0][1], l[1][1]]).collect();

        let mut checked = Vec::new();
        for (handle, loops) in hatches(&case.file, &case.layer) {
            let vx: Vec<f64> = loops.iter().flatten().map(|p| p[0]).collect();
            let vy: Vec<f64> = loops.iter().flatten().map(|p| p[1]).collect();
            let ((dx, px), (dy, py)) = (best_shift(&vx, &xs, step), best_shift(&vy, &ys, step));
            if px < 40 || py < 40 {
                continue; // traced over another plan
            }
            for lp in &loops {
                let lp: Vec<[f64; 2]> = lp.iter().map(|p| [p[0] - dx, p[1] - dy]).collect();
                // A room is where its number is: a name can sit just across
                // a line from it.
                let rooms: Vec<&etk_rooms::Room> = found
                    .rooms
                    .iter()
                    .filter(|r| {
                        let numbers: Vec<usize> = r
                            .labels
                            .iter()
                            .copied()
                            .filter(|&i| etk_rooms::is_room_number(plan.labels[i].text.trim()))
                            .collect();
                        let tags = if numbers.is_empty() { &r.labels } else { &numbers };
                        tags.iter().any(|&i| contains(&lp, plan.tag_at(i)))
                    })
                    .collect();
                if rooms.is_empty() {
                    continue;
                }
                // Whole rooms only: the tracing and the rooms differ by at
                // most 5% of its area (a tracing of part of a room is for
                // another item). Within that, the areas must agree to 1%.
                let theirs_units = area(&lp);
                let outlines: Vec<Vec<[f64; 2]>> = rooms.iter().flat_map(|r| r.outline.iter().cloned()).collect();
                let differ: f64 = vec![lp.clone()]
                    .overlay(&outlines, OverlayRule::Xor, FillRule::NonZero)
                    .iter()
                    .map(|shape| shape.iter().map(|c| signed(c)).sum::<f64>().abs())
                    .sum();
                let theirs = theirs_units * case.unit_m * case.unit_m;
                let ours: f64 = rooms.iter().map(|r| r.area_m2).sum();
                let numbers: Vec<&str> = rooms.iter().map(|r| r.number.as_str()).collect();
                let whole = differ <= 0.05 * theirs_units;
                eprintln!(
                    "{name}: hatch {handle:x}: engineer {theirs:.2} m², ours {ours:.2} m² ({:+.2}%) [{}]{}",
                    (ours - theirs) / theirs * 100.0,
                    numbers.join(", "),
                    if whole { "" } else { " not compared: the shapes differ by more than 5%" }
                );
                if whole {
                    checked.push((handle, theirs, ours, numbers.join(", ")));
                }
            }
        }
        assert!(checked.len() >= 3, "{name}: only {} traced outlines match whole rooms", checked.len());
        let mut used = vec![false; case.known.len()];
        for (handle, theirs, ours, rooms) in &checked {
            let known = case.known.iter().position(|k| k.rooms == *rooms && (k.theirs - theirs).abs() < 0.005);
            match known {
                Some(k) => {
                    used[k] = true;
                    let expected = case.known[k].ours;
                    assert!(
                        (ours - expected).abs() <= 0.05,
                        "{name}: hatch {handle:x} [{rooms}]: known to give {expected:.2}, now {ours:.2}"
                    );
                }
                None => assert!(
                    (ours - theirs).abs() <= 0.01 * theirs,
                    "{name}: hatch {handle:x} [{rooms}]: {theirs:.2} vs {ours:.2}"
                ),
            }
        }
        if let Some(k) = used.iter().position(|u| !u) {
            let known = &case.known[k];
            panic!("{name}: no tracing of [{}] at {:.2} m² is compared any more", known.rooms, known.theirs);
        }
    }
}
