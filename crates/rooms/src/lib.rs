//! Rooms: the spaces a plan's walls enclose, named by its room tags and
//! measured in square metres (ADR-0005).
//!
//! 1. Openings (doors, arches) are closed where the wall's face would be, so
//!    a room ends at its walls and not halfway through a door.
//! 2. Every line is drawn a few millimetres thick and all of them are merged
//!    into one shape; the holes in that shape are the enclosed spaces. Lines
//!    that nearly meet still close a space.
//! 3. A space holding a room tag is a room. What stands inside it without
//!    closing it off (columns, a glass partition, a pilaster) is not taken
//!    off, as the office measures; a tagged room inside it is. Areas are
//!    measured to the lines' centres, as AutoCAD measures a boundary drawn on
//!    them.

mod openings;
mod plan;
pub mod xlsx;

use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::single::SingleFloatOverlay;
use i_overlay::mesh::float::outline::offset::OutlineOffset;
use i_overlay::mesh::float::stroke::offset::StrokeOffset;
use i_overlay::mesh::float::style::{LineCap, LineJoin, OutlineStyle, StrokeStyle};

pub use plan::{Label, Plan, is_boundary_layer, is_tag_layer, plan};

/// How rooms are found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Metres per drawing unit.
    pub unit_m: f64,
    /// Lines whose ends are closer than this still meet, in metres.
    pub gap_m: f64,
    /// Breaks in a straight line up to this wide are joined (drafting gaps,
    /// glazing broken at its mullions), in metres.
    pub join_m: f64,
    /// The widest opening closed at the wall face, in metres.
    pub max_opening_m: f64,
    /// The thickest wall, in metres: an opening's two faces are no further apart.
    pub max_wall_m: f64,
    /// Partitions, wall stubs and pilasters standing in a room, up to this
    /// thick, are not taken off its area (metres).
    pub fill_m: f64,
}

impl Settings {
    pub fn new(unit_m: f64) -> Settings {
        Settings { unit_m, gap_m: 0.005, join_m: 0.1, max_opening_m: 6.0, max_wall_m: 1.0, fill_m: 0.6 }
    }
}

/// A room: an enclosed space with at least one tag in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Room {
    /// Room number, as tagged ("G-1"); "G-2 + G-3" when one space holds several.
    pub number: String,
    /// The other tag lines, in reading order ("قاعة الاجتماعات - 40"); with
    /// several numbers, each one's name in the same order, joined by " + ".
    pub name: String,
    /// The boundary in drawing units: the outside first, then any holes
    /// (rooms standing inside this one).
    pub outline: Vec<Vec<[f64; 2]>>,
    pub area_m2: f64,
    pub perimeter_m: f64,
    /// Indexes into [`Plan::labels`].
    pub labels: Vec<usize>,
}

/// An enclosed space with no tag, outside every room: listed so nothing is
/// missed silently.
#[derive(Clone, Debug, PartialEq)]
pub struct Space {
    pub outline: Vec<[f64; 2]>,
    pub area_m2: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    /// Largest first.
    pub rooms: Vec<Room>,
    /// Spaces of at least 1 m² and 0.5 m across without a tag, largest first.
    pub untagged: Vec<Space>,
    /// Tag labels that are not inside any enclosed space (the room leaks
    /// through an opening wider than [`Settings::max_opening_m`], or the tag
    /// sits on a wall).
    pub open_tags: Vec<usize>,
    /// The lines added across openings, in drawing units, to show the user.
    pub closures: Vec<[[f64; 2]; 2]>,
}

impl Found {
    pub fn total_m2(&self) -> f64 {
        self.rooms.iter().map(|r| r.area_m2).sum()
    }
}

type Contour = Vec<[f64; 2]>;

/// A hole in the merged lines.
struct Hole {
    shape: usize,
    contour: Contour,
    min: [f64; 2],
    max: [f64; 2],
    area: f64,
}

impl Hole {
    fn new(shape: usize, contour: Contour) -> Hole {
        let (mut min, mut max) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for p in &contour {
            min = [min[0].min(p[0]), min[1].min(p[1])];
            max = [max[0].max(p[0]), max[1].max(p[1])];
        }
        let area = signed_area(&contour).abs();
        Hole { shape, contour, min, max, area }
    }
    fn boxes_overlap(&self, min: [f64; 2], max: [f64; 2]) -> bool {
        self.min[0] <= max[0] && min[0] <= self.max[0] && self.min[1] <= max[1] && min[1] <= self.max[1]
    }
    /// `other` lies inside this hole.
    fn holds(&self, other: &Hole) -> bool {
        self.min[0] <= other.min[0]
            && self.min[1] <= other.min[1]
            && self.max[0] >= other.max[0]
            && self.max[1] >= other.max[1]
            && self.area > other.area
            && contains(&self.contour, other.contour[0])
    }
}

/// Rooms in `plan`, measured with `s`.
pub fn find(plan: &Plan, s: &Settings) -> Found {
    if !(s.unit_m > 0.0) || plan.lines.is_empty() {
        return Found { open_tags: (0..plan.labels.len()).collect(), ..Found::default() };
    }
    let width = s.gap_m / s.unit_m;
    let closures =
        openings::close(&plan.lines, width, s.join_m / s.unit_m, s.max_opening_m / s.unit_m, s.max_wall_m / s.unit_m);

    // Work near the origin: drawings can sit a million units away from it.
    let origin = plan.lines[0][0];
    let local = |p: [f64; 2]| [p[0] - origin[0], p[1] - origin[1]];
    let world = |p: &[f64; 2]| [p[0] + origin[0], p[1] + origin[1]];
    let paths: Vec<Contour> = plan.lines.iter().chain(&closures).map(|[a, b]| vec![local(*a), local(*b)]).collect();
    let style = StrokeStyle::new(width).start_cap(LineCap::Square).end_cap(LineCap::Square);
    let shapes = paths.stroke(style, false);

    // Holes in the merged lines are the enclosed spaces.
    let holes: Vec<Hole> = shapes
        .iter()
        .enumerate()
        .flat_map(|(si, shape)| shape.iter().skip(1).map(move |c| Hole::new(si, c.clone())))
        .collect();

    // Each tag goes to the smallest space it is in.
    let mut tags_of: Vec<Vec<usize>> = vec![Vec::new(); holes.len()];
    let mut open_tags = Vec::new();
    for (li, label) in plan.labels.iter().enumerate() {
        let p = local(label.at);
        let best = holes
            .iter()
            .enumerate()
            .filter(|(_, h)| h.boxes_overlap(p, p) && contains(&h.contour, p))
            .min_by(|a, b| a.1.area.total_cmp(&b.1.area))
            .map(|(i, _)| i);
        match best {
            Some(i) => tags_of[i].push(li),
            None => open_tags.push(li),
        }
    }
    let is_room: Vec<bool> = tags_of.iter().map(|t| !t.is_empty()).collect();

    let half = width / 2.0;
    let fill = s.fill_m / s.unit_m / 2.0;
    let m2 = s.unit_m * s.unit_m;
    let mut rooms = Vec::new();
    // Shapes are measured on the lines' centres, as AutoCAD measures a
    // boundary drawn on them: a space's edge is half a line width out.
    let offset =
        |region: Contour, by: f64| vec![region].outline(&OutlineStyle::new(by).line_join(LineJoin::Miter(0.1)));
    let reversed = |c: &Contour| c.iter().rev().copied().collect::<Contour>();
    for (ri, room) in holes.iter().enumerate().filter(|&(i, _)| is_room[i]) {
        // A hole's contour runs clockwise, a region's anticlockwise. Out to
        // the centres and then on, to fill what stands in from the walls up
        // to `fill_m` thick, and back.
        let filled = offset(reversed(&room.contour), half + fill)
            .outline(&OutlineStyle::new(-fill).line_join(LineJoin::Miter(0.1)));

        // Take off rooms standing inside this one (to the centres of their
        // outer walls), and any other room or space the filling reached
        // into. Not the slivers inside walls and partitions: those are what
        // filling is for.
        let mut cut: Vec<Contour> = Vec::new();
        for (qi, q) in holes.iter().enumerate() {
            if qi == ri || q.holds(room) {
                continue;
            }
            if room.holds(q) {
                if is_room[qi] {
                    cut.extend(offset(shapes[q.shape][0].clone(), -half).into_iter().flatten());
                }
            } else if (is_room[qi] || is_space(q, half, s.unit_m))
                && q.boxes_overlap([room.min[0] - fill, room.min[1] - fill], [room.max[0] + fill, room.max[1] + fill])
            {
                cut.extend(offset(reversed(&q.contour), half).into_iter().flatten());
            }
        }
        let result =
            if cut.is_empty() { filled } else { filled.overlay(&cut, OverlayRule::Difference, FillRule::NonZero) };
        // The biggest piece is the room; filling never splits it, cutting rarely does.
        let Some(piece) = result.into_iter().max_by(|a, b| signed_area(&a[0]).total_cmp(&signed_area(&b[0]))) else {
            continue;
        };
        let area: f64 = piece.iter().map(|c| signed_area(c)).sum::<f64>().abs();
        let perimeter: f64 = piece.iter().map(|c| perimeter(c)).sum();
        let (number, name) = names(plan, &tags_of[ri]);
        let mut labels = tags_of[ri].clone();
        labels.sort_unstable();
        rooms.push(Room {
            number,
            name,
            outline: piece.iter().map(|c| c.iter().map(world).collect()).collect(),
            area_m2: area * m2,
            perimeter_m: perimeter * s.unit_m,
            labels,
        });
    }

    // Untagged spaces outside every room: not a column's inside, not the
    // slivers within walls and frames.
    let rooms_holes: Vec<&Hole> = holes.iter().enumerate().filter(|&(i, _)| is_room[i]).map(|(_, h)| h).collect();
    let mut untagged = Vec::new();
    for (qi, q) in holes.iter().enumerate() {
        if is_room[qi] || rooms_holes.iter().any(|r| r.holds(q)) || !is_space(q, half, s.unit_m) {
            continue;
        }
        let area_m2 = (q.area + half * perimeter(&q.contour)) * m2;
        untagged.push(Space { outline: q.contour.iter().map(world).collect(), area_m2 });
    }
    rooms.sort_by(|a, b| b.area_m2.total_cmp(&a.area_m2));
    untagged.sort_by(|a, b| b.area_m2.total_cmp(&a.area_m2));
    Found { rooms, untagged, open_tags, closures }
}

/// A hole big enough to be a space: at least 1 m² and 0.5 m across, not a
/// sliver inside a wall, a partition, glazing or a column.
fn is_space(h: &Hole, half: f64, unit_m: f64) -> bool {
    let p = perimeter(&h.contour);
    let area = h.area + half * p;
    area * unit_m * unit_m >= 1.0 && 2.0 * area / p * unit_m >= 0.5
}

/// A room's number and name from its tag lines. Lines on one row read right
/// to left, as Arabic does; rows read top to bottom. With several numbers in
/// one space, each name line goes with the nearest number.
fn names(plan: &Plan, ids: &[usize]) -> (String, String) {
    let label = |i: usize| &plan.labels[i];
    let mut ids = ids.to_vec();
    ids.sort_by(|&a, &b| {
        let (a, b) = (label(a), label(b));
        if (a.at[1] - b.at[1]).abs() <= 0.5 * a.height.max(b.height) {
            b.at[0].total_cmp(&a.at[0])
        } else {
            b.at[1].total_cmp(&a.at[1])
        }
    });
    // "G-2" is the number; a bare "40" beside it is part of the name (a
    // capacity), and is the number only when nothing else is.
    let lettered = |i: usize| {
        let t = label(i).text.trim();
        is_room_number(t) && t.starts_with(|c: char| c.is_ascii_alphabetic())
    };
    let any_lettered = ids.iter().any(|&i| lettered(i));
    let (numbers, rest): (Vec<usize>, Vec<usize>) =
        ids.iter().partition(|&&i| if any_lettered { lettered(i) } else { is_room_number(&label(i).text) });
    let text = |i: usize| label(i).text.trim().to_string();
    let words = |ids: &[usize]| ids.iter().map(|&i| text(i)).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ");
    if numbers.len() <= 1 {
        return (numbers.iter().map(|&i| text(i)).collect(), words(&rest));
    }
    let mut groups: Vec<Vec<usize>> = vec![Vec::new(); numbers.len()];
    for &i in &rest {
        let p = label(i).at;
        let nearest = (0..numbers.len())
            .min_by(|&a, &b| dist(label(numbers[a]).at, p).total_cmp(&dist(label(numbers[b]).at, p)))
            .unwrap_or(0);
        groups[nearest].push(i);
    }
    let number = numbers.iter().map(|&i| text(i)).collect::<Vec<_>>().join(" + ");
    let name = groups.iter().map(|g| words(g)).collect::<Vec<_>>().join(" + ");
    (number, name)
}

/// "G-1", "F-01", "B12", "101": a room number rather than a name.
pub fn is_room_number(text: &str) -> bool {
    let t = text.trim();
    let letters = t.chars().take_while(|c| c.is_ascii_alphabetic()).count();
    let rest = t[letters..].trim_start_matches(['-', '.', ' ']);
    let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
    letters <= 3
        && (1..=4).contains(&digits)
        && rest[digits..].chars().all(|c| c.is_ascii_alphabetic())
        && rest.len() - digits <= 1
        && (letters > 0 || rest.len() == t.len())
}

/// The drawing unit that makes the rooms look like rooms, from metres,
/// centimetres and millimetres. Room tags are written about 0.3 m tall on
/// the floor, so their height suggests a unit; it is taken when the rooms it
/// finds are typically between 1 and 1,000 m². Otherwise the unit that finds
/// the most such rooms. The unit and the rooms in it; `None` if no unit fits.
pub fn guess_unit(plan: &Plan) -> Option<(f64, Found)> {
    let (mut min, mut max) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in plan.lines.iter().flatten() {
        min = [min[0].min(p[0]), min[1].min(p[1])];
        max = [max[0].max(p[0]), max[1].max(p[1])];
    }
    let extent = (max[0] - min[0]).max(max[1] - min[1]);
    // The rooms `unit_m` finds, if they look like rooms.
    let rooms_in = |unit_m: f64| -> Option<Found> {
        let s = Settings::new(unit_m);
        // Lines drawn wider than a two-hundredth of the plan: not this unit,
        // and slow to find out.
        if s.gap_m / unit_m > extent / 200.0 {
            return None;
        }
        let found = find(plan, &s);
        // Largest first, so the middle one is the median.
        let median = found.rooms.get(found.rooms.len() / 2)?.area_m2;
        (1.0..=1000.0).contains(&median).then_some(found)
    };
    let mut units = [1.0, 0.01, 0.001];
    let mut heights: Vec<f64> = plan.labels.iter().map(|l| l.height).filter(|&h| h > 0.0).collect();
    if !heights.is_empty() {
        heights.sort_by(f64::total_cmp);
        let h = heights[heights.len() / 2];
        let off = |u: f64| (h * u / 0.3).ln().abs();
        units.sort_by(|&a, &b| off(a).total_cmp(&off(b)));
        if let Some(found) = rooms_in(units[0]) {
            return Some((units[0], found));
        }
    }
    let mut best: Option<(f64, Found)> = None;
    for u in units {
        if let Some(found) = rooms_in(u)
            && best.as_ref().is_none_or(|(_, b)| found.rooms.len() > b.rooms.len())
        {
            best = Some((u, found));
        }
    }
    best
}

pub(crate) fn signed_area(c: &[[f64; 2]]) -> f64 {
    let mut a = 0.0;
    for i in 0..c.len() {
        let (p, q) = (c[i], c[(i + 1) % c.len()]);
        a += p[0] * q[1] - q[0] * p[1];
    }
    a / 2.0
}

pub(crate) fn perimeter(c: &[[f64; 2]]) -> f64 {
    (0..c.len()).map(|i| dist(c[i], c[(i + 1) % c.len()])).sum()
}

pub(crate) fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Even-odd point in polygon.
pub fn contains(c: &[[f64; 2]], p: [f64; 2]) -> bool {
    let mut inside = false;
    let mut j = c.len().wrapping_sub(1);
    for i in 0..c.len() {
        let (a, b) = (c[i], c[j]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            inside = !inside;
        }
        j = i;
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<[[f64; 2]; 2]> {
        vec![[[x0, y0], [x1, y0]], [[x1, y0], [x1, y1]], [[x1, y1], [x0, y1]], [[x0, y1], [x0, y0]]]
    }

    fn label(text: &str, x: f64, y: f64) -> Label {
        Label { text: text.into(), at: [x, y], height: 0.3 }
    }

    #[test]
    fn a_closed_room_measures_to_its_lines() {
        let plan = Plan { lines: rect(0.0, 0.0, 10.0, 4.0), labels: vec![label("G-1", 5.0, 2.0)] };
        let found = find(&plan, &Settings::new(1.0));
        assert_eq!(found.rooms.len(), 1);
        let room = &found.rooms[0];
        assert!((room.area_m2 - 40.0).abs() < 0.01, "{}", room.area_m2);
        assert!((room.perimeter_m - 28.0).abs() < 0.05, "{}", room.perimeter_m);
        assert_eq!(room.number, "G-1");
        assert!(found.open_tags.is_empty());
    }

    #[test]
    fn units_scale_the_area() {
        // The same room drawn in millimetres.
        let mut plan = Plan { lines: rect(0.0, 0.0, 10_000.0, 4_000.0), labels: vec![label("G-1", 5_000.0, 2_000.0)] };
        let found = find(&plan, &Settings::new(0.001));
        assert!((found.rooms[0].area_m2 - 40.0).abs() < 0.01, "{}", found.rooms[0].area_m2);
        // Its tag is 0.3 units tall, which suggests metres: a 40 million m²
        // room says otherwise.
        assert_eq!(guess_unit(&plan).map(|g| g.0), Some(0.001));
        plan.labels[0].height = 300.0;
        assert_eq!(guess_unit(&plan).map(|g| g.0), Some(0.001));
    }

    #[test]
    fn the_tag_height_settles_a_unit_that_fits_either_way() {
        // 2,000 units square: 400 m² in centimetres, 4 m² in millimetres.
        let mut plan = Plan { lines: rect(0.0, 0.0, 2_000.0, 2_000.0), labels: vec![label("G-1", 1_000.0, 1_000.0)] };
        plan.labels[0].height = 30.0;
        assert_eq!(guess_unit(&plan).map(|g| g.0), Some(0.01));
        plan.labels[0].height = 300.0;
        assert_eq!(guess_unit(&plan).map(|g| g.0), Some(0.001));
    }

    #[test]
    fn lines_that_nearly_meet_still_close_a_room() {
        // The last wall stops 2 mm short.
        let mut lines = rect(0.0, 0.0, 5.0, 5.0);
        lines[3] = [[0.0, 5.0], [0.0, 0.002]];
        let plan = Plan { lines, labels: vec![label("A", 2.5, 2.5)] };
        assert_eq!(find(&plan, &Settings::new(1.0)).rooms.len(), 1);
    }

    #[test]
    fn a_tag_outside_every_space_is_reported() {
        let plan = Plan { lines: rect(0.0, 0.0, 5.0, 5.0), labels: vec![label("G-2", 20.0, 2.0)] };
        let found = find(&plan, &Settings::new(1.0));
        assert!(found.rooms.is_empty());
        assert_eq!(found.open_tags, vec![0]);
    }

    #[test]
    fn a_room_inside_another_is_taken_off_it() {
        // A store standing in a hall: its tag names the store, and the hall
        // doesn't count the store's floor twice.
        let mut lines = rect(0.0, 0.0, 20.0, 10.0);
        lines.extend(rect(2.0, 2.0, 5.0, 5.0));
        let plan = Plan { lines, labels: vec![label("G-1", 10.0, 8.0), label("G-2", 3.5, 3.5)] };
        let found = find(&plan, &Settings::new(1.0));
        let store = found.rooms.iter().find(|r| r.number == "G-2").unwrap();
        let hall = found.rooms.iter().find(|r| r.number == "G-1").unwrap();
        assert!((store.area_m2 - 9.0).abs() < 0.01, "{}", store.area_m2);
        assert!((hall.area_m2 - 191.0).abs() < 0.02, "{}", hall.area_m2);
        assert_eq!(hall.outline.len(), 2, "the store is a hole in the hall");
    }

    #[test]
    fn what_stands_in_a_room_without_closing_it_off_is_not_taken_off() {
        let mut lines = rect(0.0, 0.0, 20.0, 10.0);
        // A 0.15 m partition from the left wall to 2 m short of the right one,
        // and a free-standing 1.2 m column.
        lines.extend([[[0.0, 5.0], [18.0, 5.0]], [[18.0, 5.0], [18.0, 5.15]], [[18.0, 5.15], [0.0, 5.15]]]);
        lines.extend(rect(10.0, 2.0, 11.2, 3.2));
        let plan = Plan { lines, labels: vec![label("G-1", 5.0, 8.0)] };
        let found = find(&plan, &Settings::new(1.0));
        assert_eq!(found.rooms.len(), 1);
        assert!((found.rooms[0].area_m2 - 200.0).abs() < 0.02, "{}", found.rooms[0].area_m2);
        // The column's inside is part of the room, not a space of its own.
        assert!(found.untagged.is_empty(), "{:?}", found.untagged);
    }

    #[test]
    fn a_narrow_room_in_a_notch_is_not_filled_over() {
        // A 0.4 m shaft against the hall's bottom wall, tagged: filling the
        // hall's notch around it must not swallow it.
        let mut lines = rect(0.0, 0.0, 10.0, 10.0);
        lines.extend(rect(5.0, 0.0, 5.4, 3.0));
        let plan = Plan { lines, labels: vec![label("G-1", 2.0, 8.0), label("S-1", 5.2, 1.5)] };
        let found = find(&plan, &Settings::new(1.0));
        let hall = found.rooms.iter().find(|r| r.number == "G-1").unwrap();
        assert!((hall.area_m2 - 98.8).abs() < 0.01, "{}", hall.area_m2);
    }

    #[test]
    fn a_wide_recess_stays_out_of_the_room() {
        // A 1 m deep, 2 m wide bay in the bottom wall belongs to the room;
        // filling must not round its corners.
        let lines = vec![
            [[0.0, 0.0], [4.0, 0.0]],
            [[4.0, 0.0], [4.0, -1.0]],
            [[4.0, -1.0], [6.0, -1.0]],
            [[6.0, -1.0], [6.0, 0.0]],
            [[6.0, 0.0], [10.0, 0.0]],
            [[10.0, 0.0], [10.0, 5.0]],
            [[10.0, 5.0], [0.0, 5.0]],
            [[0.0, 5.0], [0.0, 0.0]],
        ];
        let plan = Plan { lines, labels: vec![label("G-1", 5.0, 3.0)] };
        let room = &find(&plan, &Settings::new(1.0)).rooms[0];
        assert!((room.area_m2 - 52.0).abs() < 0.01, "{}", room.area_m2);
    }

    #[test]
    fn several_numbers_in_one_space_keep_their_own_names() {
        let plan = Plan {
            lines: rect(0.0, 0.0, 20.0, 10.0),
            labels: vec![
                label("G-2", 5.0, 7.0),
                label("قاعة الاجتماعات", 5.0, 7.5),
                label("G-3", 15.0, 3.0),
                label("مكتب المدير", 15.0, 3.5),
            ],
        };
        let room = &find(&plan, &Settings::new(1.0)).rooms[0];
        assert_eq!(room.number, "G-2 + G-3");
        assert_eq!(room.name, "قاعة الاجتماعات + مكتب المدير");
    }

    #[test]
    fn names_read_top_to_bottom_and_numbers_stand_apart() {
        let plan = Plan {
            lines: rect(0.0, 0.0, 10.0, 10.0),
            labels: vec![
                label("G-2", 5.0, 4.0),
                label("40", 3.0, 6.0),
                label("قاعة الاجتماعات", 7.0, 6.0),
                label("-", 5.0, 6.0),
            ],
        };
        let room = &find(&plan, &Settings::new(1.0)).rooms[0];
        assert_eq!(room.number, "G-2");
        assert_eq!(room.name, "قاعة الاجتماعات - 40");
    }

    #[test]
    fn spaces_without_tags_are_listed_but_not_slivers() {
        let mut lines = rect(0.0, 0.0, 4.0, 4.0);
        // A 5 cm cavity inside a wall.
        lines.extend(rect(10.0, 0.0, 10.05, 4.0));
        let found = find(&Plan { lines, labels: vec![] }, &Settings::new(1.0));
        assert!(found.rooms.is_empty());
        assert_eq!(found.untagged.len(), 1);
        assert!((found.untagged[0].area_m2 - 16.0).abs() < 0.01);
    }

    #[test]
    fn room_numbers() {
        for yes in ["G-1", "F-01", "B12", "101", "G-12a", "R.3"] {
            assert!(is_room_number(yes), "{yes}");
        }
        for no in ["560 m", "غرفة", "-", "WC", "G-", "GROUND-1", "12345", "مكتب 2"] {
            assert!(!is_room_number(no), "{no}");
        }
    }
}
