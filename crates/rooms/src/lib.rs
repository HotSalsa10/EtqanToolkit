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
//! 4. Lines and outlines the engineer draws ([`Plan::splits`],
//!    [`Plan::zones`]) then divide the rooms found. Dividing the found shape,
//!    not the lines, keeps every square metre: lines drawn close beside the
//!    engineer's (a slab edge, a beam) leave no slivers.

pub mod bill;
pub mod boq;
mod grid;
pub mod import;
pub mod items;
mod openings;
mod plan;
pub mod previous;
pub mod repeats;
mod rtl;
pub mod xlsx;
pub mod xlsx_read;

use grid::Grid;
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use std::collections::HashMap;

pub use plan::{
    Label, Names, Plan, Swing, could_be_tag, guess_name_layer, is_area_line_layer, is_boundary_layer, is_room_word,
    is_tag_layer, name_layers, open_to_list, own_layer_name, plan, plan_named,
};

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
    /// thick, are not taken off its area (metres). One drawn exactly this
    /// thick is filled however its corners fall on the lattice.
    pub fill_m: f64,
}

/// How far filling reaches past half of [`Settings::fill_m`], in metres:
/// ten lattice steps. 0.6 m is a common module, and a pilaster drawn exactly
/// that thick, turned or moved at random, came out cut round about half the
/// time, as its corners fell on the lattice.
const FILL_SPARE_M: f64 = 1e-5;

impl Settings {
    pub fn new(unit_m: f64) -> Settings {
        Settings { unit_m, gap_m: 0.005, join_m: 0.1, max_opening_m: 6.0, max_wall_m: 1.0, fill_m: 0.6 }
    }
}

/// A room: an enclosed space with at least one tag in it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Room {
    /// Room number, as tagged ("G-1"); "G-2 + G-3" when one space holds
    /// several, each once.
    pub number: String,
    /// The other tag lines, in reading order ("قاعة الاجتماعات - 40"); with
    /// several numbers, each one's name in the same order, joined by " + ".
    pub name: String,
    /// The boundary in drawing units: the outside first, then any holes
    /// (rooms standing inside this one).
    pub outline: Vec<Vec<[f64; 2]>>,
    pub area_m2: f64,
    pub perimeter_m: f64,
    /// The length wall finishes are measured on: the perimeter less what
    /// runs along the engineer's lines ([`Plan::splits`]) or along an
    /// outline of theirs where no wall is drawn ([`Plan::zones`]); inside
    /// such an outline, each wall line drawn in it too (a WC block's
    /// partitions). Doors are not taken off.
    pub wall_m: f64,
    /// Indexes into [`Plan::labels`].
    pub labels: Vec<usize>,
}

/// An enclosed space with no tag, outside every room: listed so nothing is
/// missed silently.
#[derive(Clone, Debug, PartialEq)]
pub struct Space {
    pub outline: Vec<[f64; 2]>,
    pub area_m2: f64,
    /// What stands in it and is measured apart, not its floor: a block of
    /// rooms with its walls, a plan in a sheet's frame or in its plot's
    /// yard. A point inside one of these rings is not in the space.
    pub islands: Vec<Vec<[f64; 2]>>,
}

/// A spot where the result rests on a guess.
#[derive(Clone, Debug, PartialEq)]
pub struct Doubt {
    pub kind: DoubtKind,
    /// A line at the spot, in drawing units: the closing line, the door, or
    /// from one room number to the next.
    pub at: [[f64; 2]; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoubtKind {
    /// A line was added across an opening between two measured spaces, and
    /// no door is drawn in it: an archway, or two walls' ends that only
    /// happen to be in line, and then a room is cut in two.
    NoDoor,
    /// A door is drawn with the same space on both sides of it: its opening
    /// was not closed, and two rooms may be measured as one.
    DoorOpen,
    /// One space holds two rooms: two room numbers or more, or a balcony's,
    /// terrace's or roof's name with a room's. An opening between them was
    /// not closed, or no wall is drawn there, and they are measured as one.
    Shared,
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
    /// The spots where the rooms rest on a guess, for the user to look at.
    pub doubts: Vec<Doubt>,
    /// Detection stopped: the lines are packed like hatching, or like it in a
    /// unit far too small ([`find`]). Only the engineer's outlines
    /// ([`Plan::zones`]) became rooms.
    pub crowded: bool,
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
    let zero = if s.unit_m > 0.0 {
        let limits = [s.gap_m, openings::LEAF_M[0], s.max_opening_m].map(|m| m / s.unit_m);
        openings::walls_on_zero(&plan.lines, &plan.loose, limits)
    } else {
        Vec::new()
    };
    let joined;
    let plan = if zero.is_empty() {
        plan
    } else {
        joined = Plan { lines: [&plan.lines[..], &zero[..]].concat(), ..plan.clone() };
        &joined
    };
    let base = detect(plan, &[], s);
    let lines_drawn = plan.splits.is_empty() && plan.area_lines.is_empty() && plan.zones.is_empty();
    let mut found =
        if lines_drawn || plan.lines.is_empty() || !(s.unit_m > 0.0) { base } else { divide(plan, s, base) };
    names_beside_numbers(plan, &mut found);
    let more = numbers_beside_names(plan, &mut found);
    found.doubts.extend(shared(plan, &found.rooms));
    found.doubts.extend(more);
    found
}

/// A tag is read whole. A name written beside a room's number, but just
/// across a line from it (above a niche's mouth, say), names that room:
/// when it is the only number beside the name, it is in a room numbered
/// without it or in no space at all, and the number's room has no name of
/// its own. Made on the rooms as divided, so the engineer's lines keep it.
fn names_beside_numbers(plan: &Plan, found: &mut Found) {
    let spare = spares(plan);
    let text = |i: usize| plan.labels[i].text.trim();
    let numbered = |i: usize| !spare[i] && is_room_number(text(i));
    let worded = |i: usize| !spare[i] && !numbered(i) && text(i).chars().filter(|c| c.is_alphabetic()).count() >= 2;
    let room_of = |i: usize| found.rooms.iter().position(|r| r.labels.contains(&i));
    let numbers: Vec<usize> = (0..plan.labels.len()).filter(|&i| numbered(i)).collect();
    let mut moves = Vec::new();
    for li in (0..plan.labels.len()).filter(|&i| worded(i) && !is_void(text(i))) {
        let near: Vec<usize> =
            numbers.iter().copied().filter(|&m| plan::beside(&plan.labels[li], &plan.labels[m])).collect();
        let [m] = near[..] else { continue };
        let Some(to) = room_of(m) else { continue };
        let here = room_of(li);
        // Not out of a space of its own: a void's, or one listed unnamed.
        let numbered_here = match here {
            Some(h) => found.rooms[h].labels.iter().any(|&k| numbered(k)),
            None => !found.untagged.iter().any(|u| in_space(u, plan.tag_at(li))),
        };
        if numbered_here && !found.rooms[to].labels.iter().any(|&k| worded(k)) {
            moves.push((li, here, to));
        }
    }
    for (li, from, to) in moves {
        match from {
            Some(h) => {
                let room = &mut found.rooms[h];
                room.labels.retain(|&k| k != li);
                (room.number, room.name) = names(plan, &room.labels);
            }
            None => found.open_tags.retain(|&k| k != li),
        }
        let room = &mut found.rooms[to];
        room.labels.push(li);
        room.labels.sort_unstable();
        (room.number, room.name) = names(plan, &room.labels);
    }
}

/// Room numbers outside every space whose name is written beside them in a
/// room: a tag written across the room's edge, its number fallen in a
/// strip too narrow to be a space (D29: a "17" in the 70 mm between a
/// wall's closing line and a curtain wall). Such a number joins the room
/// its name is in, when that room holds no other number nor another name.
/// Where it holds one, two rooms share the space: the number stays out,
/// and the spot is one to look at ([`DoubtKind::Shared`], from the number
/// to the other one or the other name). Only a number with no leader (its
/// dot decides), with one name beside it (copies drawn on each other count
/// once) and beside no other number, written about as large as that name
/// and within one line of the room's edge. The tag is the name's line and
/// every line of the room reached from it line by line, as a name over
/// several lines is written. A number led by letters ("D3", "W12": a door's
/// or a window's tag looks so) only where a room of the plan is numbered
/// with the same letters.
fn numbers_beside_names(plan: &Plan, found: &mut Found) -> Vec<Doubt> {
    let spare = spares(plan);
    let label = |i: usize| &plan.labels[i];
    let text = |i: usize| label(i).text.trim();
    let number = |i: usize| !spare[i] && is_room_number(text(i));
    let word =
        |i: usize| !spare[i] && !is_room_number(text(i)) && text(i).chars().filter(|c| c.is_alphabetic()).count() >= 2;
    let same_spot = |i: usize, j: usize| {
        text(i) == text(j) && dist(label(i).at, label(j).at) <= 0.25 * label(i).height.max(label(j).height)
    };
    let edge_off = |p: [f64; 2], ring: &[[f64; 2]]| {
        (0..ring.len())
            .map(|k| {
                let (a, b) = (ring[k], ring[(k + 1) % ring.len()]);
                let ab = [b[0] - a[0], b[1] - a[1]];
                let len2 = ab[0] * ab[0] + ab[1] * ab[1];
                let t = if len2 > 0.0 {
                    (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                dist(p, [a[0] + ab[0] * t, a[1] + ab[1] * t])
            })
            .fold(f64::INFINITY, f64::min)
    };
    let letters = |t: &str| t.chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_uppercase();
    let mut doubts = Vec::new();
    // One spot for each room and number: a tag drawn twice is one.
    let mut doubted: Vec<(usize, &str)> = Vec::new();
    for n in found.open_tags.clone() {
        if !number(n) || plan.leads.iter().any(|(j, _)| *j == n) {
            continue;
        }
        let lead = letters(text(n));
        if !lead.is_empty() && !found.rooms.iter().any(|r| !r.number.is_empty() && letters(&r.number) == lead) {
            continue;
        }
        let mut beside_n: Vec<usize> = Vec::new();
        for m in (0..plan.labels.len()).filter(|&m| word(m) && plan::beside(label(m), label(n))) {
            if !beside_n.iter().any(|&k| same_spot(k, m)) {
                beside_n.push(m);
            }
        }
        let [m] = beside_n[..] else { continue };
        let ratio = label(n).height / label(m).height;
        let others = |k: usize| number(k) && text(k) != text(n);
        if !(0.67..=1.5).contains(&ratio)
            || (0..plan.labels.len()).any(|k| others(k) && plan::beside(label(m), label(k)))
        {
            continue;
        }
        let Some(r) = found.rooms.iter().position(|r| r.labels.contains(&m)) else { continue };
        let room = &found.rooms[r];
        if edge_off(label(n).at, &room.outline[0]) > label(n).height {
            continue;
        }
        let mut tag = vec![m];
        let mut i = 0;
        while i < tag.len() {
            let from = label(tag[i]);
            for &k in &room.labels {
                if !tag.contains(&k) && plan::beside(from, label(k)) {
                    tag.push(k);
                }
            }
            i += 1;
        }
        let in_room = |is: &dyn Fn(usize) -> bool| room.labels.iter().copied().find(|&k| is(k));
        let other =
            in_room(&others).or_else(|| in_room(&|k| word(k) && !tag.iter().any(|&t| t == k || same_spot(k, t))));
        match other {
            Some(k) => {
                if !doubted.contains(&(r, text(n))) {
                    doubted.push((r, text(n)));
                    doubts.push(Doubt { kind: DoubtKind::Shared, at: [plan.tag_at(n), plan.tag_at(k)] });
                }
            }
            None => {
                let room = &mut found.rooms[r];
                room.labels.push(n);
                room.labels.sort_unstable();
                (room.number, room.name) = names(plan, &room.labels);
                found.open_tags.retain(|&k| k != n);
            }
        }
    }
    doubts
}

/// The rooms that hold two rooms ([`DoubtKind::Shared`]): two room numbers
/// or more, at the line from the first number to the second; or a name of
/// a space open to the sky (a balcony, a terrace, a roof) with a room's
/// name, at the line from the one to the other (D22: a bedroom and its
/// balcony, the glazed wall between them not closed). Taken from the rooms
/// as divided, so a line the engineer draws between the two clears it.
fn shared(plan: &Plan, rooms: &[Room]) -> Vec<Doubt> {
    let at = |r: &Room, n: &str| r.labels.iter().find(|&&i| plan.labels[i].text.trim() == n).map(|&i| plan.tag_at(i));
    let text = |i: &usize| plan.labels[*i].text.as_str();
    rooms
        .iter()
        .filter_map(|r| match r.number.split(" + ").collect::<Vec<_>>()[..] {
            [a, b, ..] => Some(Doubt { kind: DoubtKind::Shared, at: [at(r, a)?, at(r, b)?] }),
            _ => {
                let open = r.labels.iter().find(|i| is_open_air(text(i)))?;
                let room = r.labels.iter().find(|i| is_room_word(text(i)) && !is_open_air(text(i)))?;
                Some(Doubt { kind: DoubtKind::Shared, at: [plan.tag_at(*open), plan.tag_at(*room)] })
            }
        })
        .collect()
}

/// Whether `text` names a space open to the sky: a balcony, a terrace or a
/// roof.
fn is_open_air(text: &str) -> bool {
    let up = text.to_uppercase();
    ["BALCON", "TERRACE", "ROOF"].iter().any(|w| up.contains(w))
        || ["شرفة", "بلكونة", "تراس", "سطح"].iter().any(|w| text.contains(w))
}

/// Spaces enclosed by the plan's lines and `extra`, with their tags.
fn detect(plan: &Plan, extra: &[[[f64; 2]; 2]], s: &Settings) -> Found {
    // Names written on other layers are never listed as not measured.
    let spare = spares(plan);
    let tags_only = || (0..plan.labels.len()).filter(|&i| !spare[i]).collect();
    if !(s.unit_m > 0.0) || plan.lines.is_empty() {
        return Found { open_tags: tags_only(), ..Found::default() };
    }
    if crowded(&plan.lines, s.unit_m) {
        return Found { open_tags: tags_only(), crowded: true, ..Found::default() };
    }
    let width = s.gap_m / s.unit_m;
    let (join, max, wall) = (s.join_m / s.unit_m, s.max_opening_m / s.unit_m, s.max_wall_m / s.unit_m);
    let limits = [width, join, max, wall, 1.0 / s.unit_m];
    let mut gaps = openings::close(&plan.lines, width, join, max, wall);
    gaps.extend(openings::headed(&plan.lines, &plan.headers, [width, join, max, wall]));
    let closures = openings::at_doors(&plan.lines, &plan.swings, gaps, limits);

    // One grid for every step, whatever else is in view; work near the
    // plan, as drawings can sit a million units from their origin.
    let grid = Grid::new(s.unit_m, plan.lines[0][0]);
    let local = |p: [f64; 2]| grid.local(p);
    let world = |p: &[f64; 2]| grid.world(*p);
    // Lines the engineer drew close spaces too, but don't open or close doors.
    let paths: Vec<Contour> = plan
        .lines
        .iter()
        .chain(&closures)
        .chain(extra)
        .filter(|l| l.iter().all(|p| grid.holds(*p)))
        .map(|[a, b]| vec![local(*a), local(*b)])
        .collect();
    let shapes = grid.stroke(&paths, width);

    // Holes in the merged lines are the enclosed spaces.
    let holes: Vec<Hole> = shapes
        .iter()
        .enumerate()
        .flat_map(|(si, shape)| shape.iter().skip(1).map(move |c| Hole::new(si, c.clone())))
        .collect();

    // Each tag goes to the smallest space it is in, unless that is a sliver:
    // a tag written across a wall can have its middle in the wall's cavity
    // or a window's reveal, and no room is that narrow. Nor is the tag the
    // space's round the wall: that can be the sheet's frame.
    let roomy = |h: &Hole| {
        let p = perimeter(&h.contour);
        2.0 * (h.area + width / 2.0 * p) / p * s.unit_m >= NARROWEST_M
    };
    let smallest: Vec<Option<usize>> = (0..plan.labels.len())
        .map(|li| {
            let at = plan.tag_at(li);
            let p = local(at);
            holes
                .iter()
                .enumerate()
                .filter(|(_, h)| grid.holds(at) && h.boxes_overlap(p, p) && contains(&h.contour, p))
                .min_by(|a, b| a.1.area.total_cmp(&b.1.area))
                .map(|(i, _)| i)
        })
        .collect();
    let space_of: Vec<Option<usize>> = smallest.iter().map(|&i| i.filter(|&i| roomy(&holes[i]))).collect();
    // A sliver a tag lies in is no room, but no cavity to fill either: a
    // room is measured round it as round a room.
    let mut named = vec![false; holes.len()];
    smallest.iter().flatten().for_each(|&i| named[i] = true);
    let mut tags_of: Vec<Vec<usize>> = vec![Vec::new(); holes.len()];
    let mut open_tags = Vec::new();
    for (li, best) in space_of.iter().enumerate().filter(|&(li, _)| !spare[li]) {
        match *best {
            Some(i) => tags_of[i].push(li),
            None => open_tags.push(li),
        }
    }
    // A space no tag names takes its name from one written in it on another
    // layer: a single name (its lines beside each other), in a space with no
    // tagged room standing inside it, as a sheet's frame has the plan.
    let tagged: Vec<bool> = tags_of.iter().map(|t| !t.is_empty()).collect();
    let mut written: Vec<Vec<usize>> = vec![Vec::new(); holes.len()];
    for li in (0..plan.labels.len()).filter(|&li| spare[li]) {
        if let Some(h) = space_of[li] {
            written[h].push(li);
        }
    }
    for (h, ids) in written.into_iter().enumerate() {
        let holds_room = || holes.iter().zip(&tagged).any(|(t, &tagged)| tagged && holes[h].holds(t));
        if !ids.is_empty() && !tagged[h] && one_name(plan, &ids) && !holds_room() {
            tags_of[h] = ids;
        }
    }
    // A void has no floor here, whatever else is written in it: the name
    // of the room below, seen through it (D22: "OPEN TO BELOW" over the
    // lobby). Its tags are listed as not measured, and it as a space.
    for tags in &mut tags_of {
        if tags.iter().any(|&li| is_void(&plan.labels[li].text)) {
            open_tags.append(tags);
        }
    }
    // A space bounded by a lone line, with no wall's thickness, on three
    // sides or all four, that holds two or more plans with rooms of their
    // own is the sheet they are drawn on: its frame drawn on a layer of
    // walls (D08, D09). A tag in it is one whose room was never closed; it
    // is listed as not measured, and the sheet as a space. A wall's inner
    // face drawn as a closed line of its own has its outer face round it,
    // a wall's thickness off: a hall round blocks of rooms.
    let has_room: Vec<bool> = tags_of.iter().map(|t| !t.is_empty()).collect();
    let sheets: Vec<usize> = (holes.iter().enumerate())
        .filter(|&(qi, q)| {
            let ring = &shapes[q.shape][0];
            let lo = ring.iter().fold([f64::INFINITY; 2], |m, p| [m[0].min(p[0]), m[1].min(p[1])]);
            let hi = ring.iter().fold([f64::NEG_INFINITY; 2], |m, p| [m[0].max(p[0]), m[1].max(p[1])]);
            let lone = [q.min[0] - lo[0], q.min[1] - lo[1], hi[0] - q.max[0], hi[1] - q.max[1]];
            if !has_room[qi] || lone.iter().filter(|&&d| d <= 2.0 * width).count() < 3 {
                return false;
            }
            let faced = holes.iter().any(|h| {
                let off = [lo[0] - h.min[0], lo[1] - h.min[1], h.max[0] - hi[0], h.max[1] - hi[1]];
                h.shape != q.shape
                    && off.iter().all(|&d| d >= 0.0)
                    && off.iter().filter(|&&d| d <= wall).count() >= 3
                    && contains(&h.contour, ring[0])
            });
            if faced {
                return false;
            }
            let mut plans: Vec<usize> = (holes.iter().enumerate())
                .filter(|&(ri, r)| has_room[ri] && r.shape != q.shape && q.holds(r))
                .map(|(_, r)| r.shape)
                .collect();
            plans.sort_unstable();
            plans.dedup();
            plans.len() >= 2
        })
        .map(|(qi, _)| qi)
        .collect();
    for qi in sheets {
        open_tags.append(&mut tags_of[qi]);
    }
    let closed: Vec<[[f64; 2]; 2]> =
        closures.iter().filter(|l| l.iter().all(|p| grid.holds(*p))).map(|[a, b]| [local(*a), local(*b)]).collect();
    // Open air round a floor: a space the floor's plan stands free in,
    // covering at least half of it, that no door or doorway opens onto, and
    // whose tags name no room. D22 draws its first floor inside the plot's
    // wall, with the pool below named in the air over it. A roof is a floor,
    // and a yard has the house's doors and gates on it. Where the plan
    // touches the line round it, the space between is open air or a lower
    // roof (D07), which the lines alone don't tell apart: it stays.
    let doors: Vec<[f64; 2]> = (plan.swings.iter())
        .filter(|w| (openings::LEAF_M[0]..=openings::LEAF_M[1]).contains(&(dist(w.hinge, w.ends[0]) * s.unit_m)))
        .filter(|w| grid.holds(w.hinge))
        .map(|w| local(w.hinge))
        .collect();
    for (qi, q) in holes.iter().enumerate() {
        let named_room = |li: &usize| {
            let text = &plan.labels[*li].text;
            is_room_word(text) || text.to_uppercase().contains("ROOF")
        };
        if tags_of[qi].is_empty() || tags_of[qi].iter().any(named_room) {
            continue;
        }
        let mut plans: Vec<usize> = (holes.iter().enumerate())
            .filter(|&(ri, r)| !tags_of[ri].is_empty() && r.shape != q.shape && q.holds(r))
            .map(|(_, r)| r.shape)
            .filter(|&si| contains(&q.contour, shapes[si][0][0]))
            .collect();
        plans.sort_unstable();
        plans.dedup();
        let cover: f64 = plans.iter().map(|&si| signed_area(&shapes[si][0]).abs()).sum();
        if plans.is_empty() || cover < q.area - cover {
            continue;
        }
        let rings: Vec<Hole> = std::iter::once(Hole::new(q.shape, q.contour.clone()))
            .chain(plans.iter().map(|&si| Hole::new(si, shapes[si][0].clone())))
            .collect();
        let door = doors.iter().any(|&h| {
            rings.iter().any(|r| {
                let n = r.contour.len();
                (0..n).any(|i| segment_distance(h, r.contour[i], r.contour[(i + 1) % n]) <= wall)
            })
        });
        if !door && !rings.iter().any(|r| entered(r, &closed, width, join, wall)) {
            open_tags.append(&mut tags_of[qi]);
        }
    }
    open_tags.sort_unstable();
    let is_room: Vec<bool> = tags_of.iter().map(|t| !t.is_empty()).collect();

    let half = width / 2.0;
    let fill = (s.fill_m / 2.0 + FILL_SPARE_M) / s.unit_m;
    let m2 = s.unit_m * s.unit_m;
    let mut rooms = Vec::new();
    // Shapes are measured on the lines' centres, as AutoCAD measures a
    // boundary drawn on them: a space's edge is half a line width out. Where
    // lines meet at an angle (round a column, say), their square ends leave
    // teeth a fraction of a millimetre proud; growing a tooth's corners
    // throws spikes far out, so they go first.
    let offset = |region: &Contour, by: f64| {
        let region = grid.simplify(region);
        if region.is_empty() { Vec::new() } else { grid.outline(&[region], by) }
    };
    let reversed = |c: &Contour| c.iter().rev().copied().collect::<Contour>();
    for (ri, room) in holes.iter().enumerate().filter(|&(i, _)| is_room[i]) {
        // A hole's contour runs clockwise, a region's anticlockwise. Out to
        // the centres and then on, to fill what stands in from the walls up
        // to `fill_m` thick, and back.
        let filled = grid.outline(&offset(&reversed(&room.contour), half + fill).concat(), -fill);

        // Take off rooms standing inside this one, and spaces with a door
        // (to the centres of their outer walls: a lift shaft goes with its
        // walls), and any other room or space the filling reached into. Not
        // the slivers inside walls and partitions: those are what filling is
        // for.
        let mut cut: Vec<Contour> = Vec::new();
        for (qi, q) in holes.iter().enumerate() {
            if qi == ri || q.holds(room) {
                continue;
            }
            if room.holds(q) {
                if is_room[qi] || named[qi] || (is_space(q, half, s.unit_m) && entered(q, &closed, width, join, wall)) {
                    cut.extend(offset(&shapes[q.shape][0], -half).into_iter().flatten());
                }
            } else if (is_room[qi] || named[qi] || is_space(q, half, s.unit_m))
                && q.boxes_overlap([room.min[0] - fill, room.min[1] - fill], [room.max[0] + fill, room.max[1] + fill])
            {
                cut.extend(offset(&reversed(&q.contour), half).into_iter().flatten());
            }
        }
        let result = if cut.is_empty() {
            filled
        } else {
            grid.overlay(&filled.concat(), &cut, OverlayRule::Difference, FillRule::NonZero)
        };
        // The biggest piece is the room; filling never splits it, cutting
        // rarely does. Where three edges meet at a point, growing and
        // shrinking can leave a spike of no width as long as the fill, which
        // would count twice over as wall.
        let Some(piece) = biggest(result).and_then(|p| grid.simplify_shape(&p)) else {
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
            wall_m: perimeter * s.unit_m,
            labels,
        });
    }

    // Untagged spaces outside every room, and those with a door inside one
    // (they were taken off): not a column's inside, not the slivers within
    // walls and frames. What stands in a space and holds rooms or spaces of
    // its own, with their walls, is not its floor: they are measured apart.
    // Without it, D03's wall strips round a block of two cubicles read as a
    // space of 8 m², the cubicles counted in it and on their own. A column
    // standing in a space is floor, as it is in a room.
    let rooms_holes: Vec<&Hole> = holes.iter().enumerate().filter(|&(i, _)| is_room[i]).map(|(_, h)| h).collect();
    let mut untagged = Vec::new();
    for (qi, q) in holes.iter().enumerate() {
        let inside = rooms_holes.iter().any(|r| r.holds(q));
        if is_room[qi] || !is_space(q, half, s.unit_m) || (inside && !entered(q, &closed, width, join, wall)) {
            continue;
        }
        let mut islands: Vec<usize> = holes
            .iter()
            .enumerate()
            .filter(|&(ri, r)| {
                ri != qi && r.shape != q.shape && q.holds(r) && (is_room[ri] || is_space(r, half, s.unit_m))
            })
            .map(|(_, r)| r.shape)
            .collect();
        islands.sort_unstable();
        islands.dedup();
        let outer = |si: usize| &shapes[si][0];
        let (mut area, mut around) = (q.area, perimeter(&q.contour));
        let mut stand: Vec<Contour> = Vec::new();
        for &si in &islands {
            // Not an island standing in another one's space: that one's walls take it in.
            let within = islands.iter().any(|&sj| {
                sj != si
                    && signed_area(outer(sj)).abs() > signed_area(outer(si)).abs()
                    && contains(outer(sj), outer(si)[0])
            });
            if !within && contains(&q.contour, outer(si)[0]) {
                area -= signed_area(outer(si)).abs();
                around += perimeter(outer(si));
                stand.push(outer(si).iter().map(world).collect());
            }
        }
        let floor = area + half * around;
        if floor * m2 < 1.0 || 2.0 * floor / around * s.unit_m < 0.5 {
            continue;
        }
        untagged.push(Space { outline: q.contour.iter().map(world).collect(), area_m2: floor * m2, islands: stand });
    }
    rooms.sort_by(|a, b| b.area_m2.total_cmp(&a.area_m2));
    untagged.sort_by(|a, b| b.area_m2.total_cmp(&a.area_m2));
    let spaces = Spaces::new(&rooms, &untagged, 4.0 / s.unit_m);
    let [no_door, door_open] =
        openings::doubts(&plan.lines, &plan.swings, &closures, (|p| spaces.at(p), rooms.len()), limits);
    let doubts = (no_door.into_iter().map(|at| Doubt { kind: DoubtKind::NoDoor, at }))
        .chain(door_open.into_iter().map(|at| Doubt { kind: DoubtKind::DoorOpen, at }))
        .collect();
    Found { rooms, untagged, open_tags, closures, doubts, crowded: false }
}

/// The rooms and untagged spaces by grid cell, to name the one that holds a
/// point: a room by its index, an untagged space by its index after the rooms.
struct Spaces<'a> {
    rooms: &'a [Room],
    untagged: &'a [Space],
    cell: f64,
    cells: HashMap<(i64, i64), Vec<u32>>,
}

impl<'a> Spaces<'a> {
    fn new(rooms: &'a [Room], untagged: &'a [Space], cell: f64) -> Self {
        let mut cells: HashMap<(i64, i64), Vec<u32>> = HashMap::new();
        let outer = |r: &'a Room| r.outline.first().map_or(&[][..], |o| &o[..]);
        for (i, outline) in rooms.iter().map(outer).chain(untagged.iter().map(|u| &u.outline[..])).enumerate() {
            let (mut min, mut max) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
            for p in outline {
                min = [min[0].min(p[0]), min[1].min(p[1])];
                max = [max[0].max(p[0]), max[1].max(p[1])];
            }
            let (x0, x1) = ((min[0] / cell).floor() as i64, (max[0] / cell).floor() as i64);
            let (y0, y1) = ((min[1] / cell).floor() as i64, (max[1] / cell).floor() as i64);
            // Nothing in it, or a space the size of a site: not one to tell rooms apart by.
            if outline.is_empty() || (x1 - x0 + 1) * (y1 - y0 + 1) > 65536 {
                continue;
            }
            for x in x0..=x1 {
                for y in y0..=y1 {
                    cells.entry((x, y)).or_default().push(i as u32);
                }
            }
        }
        Spaces { rooms, untagged, cell, cells }
    }

    fn at(&self, p: [f64; 2]) -> Option<usize> {
        let ids = self.cells.get(&((p[0] / self.cell).floor() as i64, (p[1] / self.cell).floor() as i64))?;
        ids.iter().map(|&i| i as usize).find(|&i| match self.rooms.get(i) {
            Some(r) => contains(&r.outline[0], p) && !r.outline[1..].iter().any(|hole| contains(hole, p)),
            None => in_space(&self.untagged[i - self.rooms.len()], p),
        })
    }
}

/// The rooms of `base` divided by the engineer's lines, with the spaces only
/// those lines close, and each of the engineer's outlines a space of its own.
fn divide(plan: &Plan, s: &Settings, base: Found) -> Found {
    // The grid `detect` works on; rooms' outlines go back onto its lattice,
    // within half a micrometre.
    let grid = Grid::new(s.unit_m, plan.lines[0][0]);
    let local = |p: &[f64; 2]| grid.local(*p);
    let world = |p: &[f64; 2]| grid.world(*p);
    let to_local = |c: &Vec<[f64; 2]>| c.iter().map(local).collect::<Contour>();
    // The drawing's area lines, then the engineer's. An area line drawn to
    // a wall can stop at its face, or a dash short of it, while rooms reach
    // half a line further: each runs on a centimetre, as the engineer's do
    // ([`boq::Setup::apply`]).
    let reach = 0.01 / s.unit_m;
    let on = |a: [f64; 2], b: [f64; 2]| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = dx.hypot(dy);
        if len > 0.0 { [b[0] + dx / len * reach, b[1] + dy / len * reach] } else { b }
    };
    let ours = plan.area_lines.iter().map(|&[a, b]| [on(b, a), on(a, b)]).filter(|l| l.iter().all(|p| grid.holds(*p)));
    let drawn = ours.clone().count();
    let splits: Vec<Contour> = ours
        .chain(plan.splits.iter().copied().filter(|l| l.iter().all(|p| grid.holds(*p))))
        .map(|[a, b]| vec![local(&a), local(&b)])
        .collect();
    let zones: Vec<Contour> = plan
        .zones
        .iter()
        .filter(|z| z.iter().all(|p| grid.holds(*p)))
        .map(|z| {
            let mut z = to_local(z);
            if z.len() > 1 && z.first() == z.last() {
                z.pop();
            }
            z
        })
        .collect();

    // Rooms cut along the lines; spaces only the lines close come from finding again with them.
    let mut shapes: Vec<Vec<Contour>> = Vec::new();
    // Which shapes are (what is left of) the engineer's outlines.
    let mut outlined: Vec<bool> = Vec::new();
    // A space is listed if it is a square metre or more and half a metre
    // wide on average (twice its area over its perimeter): less is a wall's
    // cavity or a sliver left between lines.
    let m2 = s.unit_m * s.unit_m;
    let listed = |sh: &Vec<Contour>| {
        let area = sh.iter().map(|c| signed_area(c)).sum::<f64>().abs();
        let p: f64 = sh.iter().map(|c| perimeter(c)).sum();
        area * m2 >= 1.0 && p > 0.0 && 2.0 * area / p * s.unit_m >= 0.5
    };
    for room in &base.rooms {
        let outline: Vec<Contour> = room.outline.iter().map(to_local).collect();
        if splits.is_empty() {
            shapes.push(outline);
            continue;
        }
        // A piece the area lines cut off with no tag, too small to list,
        // goes back to the piece it lies against: along a wall's face, or
        // boxing in a step in front of a niche, they would only shave the
        // room. The engineer's lines cut where they are drawn.
        let tagged = |sh: &Vec<Contour>| room.labels.iter().any(|&i| within(sh, local(&plan.tag_at(i))));
        let (mut pieces, mut slivers): (Vec<_>, Vec<_>) = if drawn > 0 {
            grid.slice(&outline, &splits[..drawn]).into_iter().partition(|sh| tagged(sh) || listed(sh))
        } else {
            (vec![outline], Vec::new())
        };
        if pieces.is_empty() {
            pieces = std::mem::take(&mut slivers);
        }
        for sliver in slivers {
            let joined = pieces.iter().enumerate().find_map(|(k, p)| {
                let one = grid.overlay(p, &sliver, OverlayRule::Union, FillRule::EvenOdd);
                (one.len() == 1).then_some((k, one))
            });
            match joined {
                Some((k, mut one)) => pieces[k] = one.remove(0),
                None => pieces.push(sliver),
            }
        }
        for piece in pieces {
            if splits.len() > drawn {
                shapes.extend(grid.slice(&piece, &splits[drawn..]));
            } else {
                shapes.push(piece);
            }
        }
    }
    // Untagged spaces, out to the lines' centres as rooms are, without what
    // stands in them and is measured apart, as `detect` measures them.
    let half = s.gap_m / s.unit_m / 2.0;
    let to_centres = |u: &Space| -> Vec<Vec<Contour>> {
        let region: Contour = u.outline.iter().rev().map(local).collect();
        let grown = grid.outline(&[region], half);
        let stand: Vec<Contour> =
            u.islands.iter().flat_map(|ring| grid.outline(&[to_local(ring)], -half)).flatten().collect();
        if stand.is_empty() {
            grown
        } else {
            grid.overlay(&grown.concat(), &stand, OverlayRule::Difference, FillRule::EvenOdd)
        }
    };
    let mut spaces: Vec<Vec<Contour>> = base.untagged.iter().flat_map(to_centres).collect();
    if !splits.is_empty() {
        let extra: Vec<[[f64; 2]; 2]> = plan.area_lines.iter().chain(&plan.splits).copied().collect();
        let closed = detect(plan, &extra, s);
        for r in closed.rooms.iter().filter(|r| r.labels.iter().all(|l| base.open_tags.contains(l))) {
            shapes.push(r.outline.iter().map(to_local).collect());
        }
        outlined.resize(shapes.len(), false);
        // A space already known holds any point of this one's outline: rooms
        // and spaces here reach out to the lines' centres, half a line past it.
        let known = |p: [f64; 2]| shapes.iter().chain(&spaces).any(|sh| contains(&sh[0], p));
        let new: Vec<Vec<Contour>> =
            closed.untagged.iter().filter(|u| !known(local(&u.outline[0]))).flat_map(to_centres).collect();
        spaces.extend(new);
    }

    // Each outline is one space, taken out of whatever it overlaps.
    outlined.resize(shapes.len(), false);
    for z in &zones {
        let cut =
            |sh: &Vec<Contour>| grid.overlay(sh, std::slice::from_ref(z), OverlayRule::Difference, FillRule::EvenOdd);
        let (mut next, mut flags) = (Vec::new(), Vec::new());
        for (sh, &o) in shapes.iter().zip(&outlined) {
            for piece in cut(sh) {
                next.push(piece);
                flags.push(o);
            }
        }
        (shapes, outlined) = (next, flags);
        spaces = spaces.iter().flat_map(cut).collect();
        shapes.push(vec![z.clone()]);
        outlined.push(true);
    }

    // No corner cutting off less than a square millimetre, as `detect` leaves rooms.
    let (shapes, outlined): (Vec<_>, Vec<_>) =
        shapes.iter().zip(outlined).filter_map(|(sh, o)| Some((grid.simplify_shape(sh)?, o))).unzip();

    // Tags and measures.
    let tol = 2.0 * s.gap_m / s.unit_m;
    // Walls, doors included: no door is taken off a wall, as the office measures.
    let lines: Vec<[[f64; 2]; 2]> =
        plan.lines.iter().chain(&base.closures).map(|[a, b]| [local(a), local(b)]).collect();
    let splits: Vec<[[f64; 2]; 2]> =
        plan.area_lines.iter().chain(&plan.splits).map(|[a, b]| [local(a), local(b)]).collect();
    let edges: Vec<[[f64; 2]; 2]> =
        zones.iter().flat_map(|z| (0..z.len()).map(move |i| [z[i], z[(i + 1) % z.len()]])).collect();
    let mut found = Found { closures: base.closures, doubts: base.doubts, crowded: base.crowded, ..Found::default() };
    let spare = spares(plan);
    for (sh, outlined) in shapes.into_iter().zip(outlined) {
        let area = sh.iter().map(|c| signed_area(c)).sum::<f64>().abs();
        let mut tags: Vec<usize> = (0..plan.labels.len()).filter(|&i| within(&sh, local(&plan.tag_at(i)))).collect();
        if tags.iter().any(|&i| !spare[i]) || !one_name(plan, &tags) {
            tags.retain(|&i| !spare[i]);
        }
        let perimeter: f64 = sh.iter().map(|c| perimeter(c)).sum();
        if tags.is_empty() {
            spaces.push(sh);
            continue;
        }
        let (number, name) = names(plan, &tags);
        let not_walls = not_walls(&sh, &splits, &edges, &lines, tol);
        // Inside an outline, each wall line drawn is a wall face: a WC block's
        // partitions. Not the lines across openings: inside an outline drawn
        // along a wall, those are its other face's doors and arches.
        let inner: f64 =
            if outlined { lines[..plan.lines.len()].iter().map(|l| length_inside(*l, &sh, tol)).sum() } else { 0.0 };
        found.rooms.push(Room {
            number,
            name,
            outline: sh.iter().map(|c| c.iter().map(world).collect()).collect(),
            area_m2: area * m2,
            perimeter_m: perimeter * s.unit_m,
            wall_m: (perimeter - not_walls + inner) * s.unit_m,
            labels: tags,
        });
    }
    for sh in spaces.into_iter().filter(listed) {
        let area = sh.iter().map(|c| signed_area(c)).sum::<f64>().abs();
        let ring = |c: &Contour| c.iter().map(world).collect();
        found.untagged.push(Space {
            outline: ring(&sh[0]),
            area_m2: area * m2,
            islands: sh[1..].iter().map(ring).collect(),
        });
    }
    found.open_tags =
        (0..plan.labels.len()).filter(|&i| !spare[i] && !found.rooms.iter().any(|r| r.labels.contains(&i))).collect();
    found.rooms.sort_by(|a, b| b.area_m2.total_cmp(&a.area_m2));
    found.untagged.sort_by(|a, b| b.area_m2.total_cmp(&a.area_m2));
    found
}

/// Which of the plan's labels are names written on another layer
/// ([`Plan::elsewhere`]).
fn spares(plan: &Plan) -> Vec<bool> {
    let mut spare = vec![false; plan.labels.len()];
    for &i in &plan.elsewhere {
        if let Some(s) = spare.get_mut(i) {
            *s = true;
        }
    }
    spare
}

/// Whether labels `ids` are one name: each written beside another of them.
fn one_name(plan: &Plan, ids: &[usize]) -> bool {
    let Some(&first) = ids.first() else {
        return false;
    };
    let mut reached = vec![first];
    let mut k = 0;
    while k < reached.len() {
        let from = &plan.labels[reached[k]];
        for &i in ids {
            if !reached.contains(&i) && plan::beside(from, &plan.labels[i]) {
                reached.push(i);
            }
        }
        k += 1;
    }
    reached.len() == ids.len()
}

/// The shape with the largest outside.
fn biggest(shapes: Vec<Vec<Contour>>) -> Option<Vec<Contour>> {
    shapes.into_iter().max_by(|a, b| signed_area(&a[0]).total_cmp(&signed_area(&b[0])))
}

/// How much of `line` runs inside `shape`, more than `tol` from its edges.
fn length_inside(line: [[f64; 2]; 2], shape: &[Contour], tol: f64) -> f64 {
    let [a, b] = line;
    let d = [b[0] - a[0], b[1] - a[1]];
    let mut ts = vec![0.0, 1.0];
    for c in shape {
        for i in 0..c.len() {
            let (p, q) = (c[i], c[(i + 1) % c.len()]);
            let e = [q[0] - p[0], q[1] - p[1]];
            let den = d[0] * e[1] - d[1] * e[0];
            if den.abs() < 1e-12 {
                continue;
            }
            let w = [p[0] - a[0], p[1] - a[1]];
            let (t, u) = ((w[0] * e[1] - w[1] * e[0]) / den, (w[0] * d[1] - w[1] * d[0]) / den);
            if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
                ts.push(t);
            }
        }
    }
    ts.sort_by(f64::total_cmp);
    let at = |t: f64| [a[0] + d[0] * t, a[1] + d[1] * t];
    let near_edge = |p: [f64; 2]| {
        shape.iter().any(|c| (0..c.len()).any(|i| segment_distance(p, c[i], c[(i + 1) % c.len()]) <= tol))
    };
    ts.windows(2)
        .filter(|w| {
            let mid = at((w[0] + w[1]) / 2.0);
            w[1] > w[0] && within(shape, mid) && !near_edge(mid)
        })
        .map(|w| (w[1] - w[0]) * dist(a, b))
        .sum()
}

fn segment_distance(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let len2 = d[0] * d[0] + d[1] * d[1];
    let t = if len2 == 0.0 { 0.0 } else { (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / len2).clamp(0.0, 1.0) };
    dist(p, [a[0] + d[0] * t, a[1] + d[1] * t])
}

/// `p` is inside `shape`: in its outside contour and in none of its holes.
fn within(shape: &[Contour], p: [f64; 2]) -> bool {
    contains(&shape[0], p) && !shape[1..].iter().any(|h| contains(h, p))
}

/// The space `q` has a door: an opening through a wall, closed on both its
/// faces (lines in `closed`), one of them on the space's outline (within
/// `near`). The other is as long and level with it, up to `wall` away; its
/// ends can differ by `join`. A space you go into through a door is one of
/// its own, as a lift shaft standing in a stair hall is. A niche is not, nor
/// the inside of a column: a niche's mouth is open, or closed on one line.
fn entered(q: &Hole, closed: &[[[f64; 2]; 2]], near: f64, join: f64, wall: f64) -> bool {
    let n = q.contour.len();
    let on = |m: [f64; 2]| {
        (0..2).all(|k| m[k] >= q.min[k] - near && m[k] <= q.max[k] + near)
            && (0..n).any(|i| segment_distance(m, q.contour[i], q.contour[(i + 1) % n]) <= near)
    };
    closed.iter().any(|&[a, b]| {
        let len = dist(a, b);
        if len == 0.0 || !on([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]) {
            return false;
        }
        let u = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
        let along = |p: [f64; 2]| (p[0] - a[0]) * u[0] + (p[1] - a[1]) * u[1];
        let across = |p: [f64; 2]| (p[1] - a[1]) * u[0] - (p[0] - a[0]) * u[1];
        closed.iter().any(|&[c, d]| {
            let (from, to) = (along(c).min(along(d)), along(c).max(along(d)));
            let (h, k) = (across(c), across(d));
            (h - k).abs() <= join && h.abs() > near && h.abs() <= wall && from.abs() <= join && (to - len).abs() <= join
        })
    })
}

/// Whether `text` marks a void: a floor left open to the one below.
fn is_void(text: &str) -> bool {
    let up = text.to_uppercase();
    up.contains("OPEN TO BELOW")
        || up.split(|c: char| !c.is_alphanumeric()).any(|w| w == "VOID")
        || text.contains("فراغ")
}

/// The narrowest a room can be, on average (twice its area over its
/// perimeter), in metres. A wall's cavity or a window's reveal is narrower,
/// and so is either half of a double wall drawn with a line down its middle
/// (D08: 0.2 m each, named by a scrap of text lying in the wall). For a
/// square, half a metre across.
const NARROWEST_M: f64 = 0.25;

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
    // A tag drawn twice, one copy on the other, is read once.
    let same_spot = |i: usize, j: usize| {
        label(i).text.trim() == label(j).text.trim()
            && dist(label(i).at, label(j).at) <= 0.25 * label(i).height.max(label(j).height)
    };
    let ids: Vec<usize> =
        ids.iter().enumerate().filter(|&(k, &i)| !ids[..k].iter().any(|&j| same_spot(i, j))).map(|(_, &i)| i).collect();
    // Reading order: rows from the top, each read right to left. A line joins
    // the row whose top line it is level with (no further apart than half the
    // taller). Rows are formed first: "level with" doesn't chain, so as a sort
    // comparison it isn't an order, and sorting more than 20 lines with it
    // panics.
    let mut by_height = ids.clone();
    by_height.sort_by(|&a, &b| label(b).at[1].total_cmp(&label(a).at[1]));
    let mut rows: Vec<Vec<usize>> = Vec::new();
    for i in by_height {
        let level =
            |top: usize| (label(top).at[1] - label(i).at[1]).abs() <= 0.5 * label(top).height.max(label(i).height);
        match rows.last_mut() {
            Some(row) if level(row[0]) => row.push(i),
            _ => rows.push(vec![i]),
        }
    }
    // Lines on a row with words: "غرفة 1", "قاعة - 560".
    let worded: Vec<usize> = rows
        .iter()
        .filter(|row| {
            row.iter().any(|&i| !is_room_number(&label(i).text) && label(i).text.chars().any(char::is_alphabetic))
        })
        .flatten()
        .copied()
        .collect();
    // A number with words either side of it on its row is inside the name
    // ("قاعة - 560 مقعد": a capacity), never the room's number.
    let word = |i: usize| !is_room_number(&label(i).text) && label(i).text.chars().any(char::is_alphabetic);
    let mut inside = Vec::new();
    let ids: Vec<usize> = rows
        .into_iter()
        .flat_map(|mut row| {
            row.sort_by(|&a, &b| label(b).at[0].total_cmp(&label(a).at[0]));
            for j in 1..row.len() {
                if row[..j].iter().any(|&i| word(i)) && row[j + 1..].iter().any(|&i| word(i)) {
                    inside.push(row[j]);
                }
            }
            row
        })
        .collect();
    // "G-2" is the number; a bare "40" beside it is part of the name (a
    // capacity), and is the number only when nothing else is. So is a bare
    // "1" on a row with words ("غرفة 1") when a number stands on a row of its
    // own (the "23" in its box).
    let lettered = |i: usize| {
        let t = label(i).text.trim();
        is_room_number(t) && t.starts_with(|c: char| c.is_ascii_alphabetic())
    };
    let alone = |i: usize| is_room_number(&label(i).text) && !worded.contains(&i);
    let any_lettered = ids.iter().any(|&i| lettered(i));
    let any_alone = ids.iter().any(|&i| alone(i));
    let (numbers, rest): (Vec<usize>, Vec<usize>) = ids.iter().partition(|&&i| {
        if any_lettered {
            lettered(i)
        } else if any_alone {
            alone(i)
        } else {
            is_room_number(&label(i).text) && !inside.contains(&i)
        }
    });
    let text = |i: usize| label(i).text.trim().to_string();
    let words = |ids: &[usize]| ids.iter().map(|&i| text(i)).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ");
    if numbers.len() <= 1 {
        return (numbers.iter().map(|&i| text(i)).collect(), words(&rest));
    }
    // Each line goes with the number nearest to it.
    let nearest = |i: usize| {
        let p = label(i).at;
        numbers
            .iter()
            .copied()
            .min_by(|&a, &b| dist(label(a).at, p).total_cmp(&dist(label(b).at, p)))
            .unwrap_or(numbers[0])
    };
    let lines_of = |n: usize| words(&rest.iter().copied().filter(|&i| nearest(i) == n).collect::<Vec<_>>());
    // A number written twice is one room tagged twice (by the drawing and by
    // the engineer, say): "16 + 16" would match no type. Its tags' lines go
    // together, one tag after the other, so a name over two lines stays whole.
    let mut distinct: Vec<&str> = Vec::new();
    for &i in &numbers {
        let t = label(i).text.trim();
        if !distinct.contains(&t) {
            distinct.push(t);
        }
    }
    let name = distinct
        .iter()
        .map(|&t| {
            let tags = numbers.iter().copied().filter(|&n| label(n).text.trim() == t);
            tags.map(lines_of).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
        })
        .collect::<Vec<_>>()
        .join(" + ");
    (distinct.join(" + "), name)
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

/// Metres per unit of a DWG `INSUNITS` code, for the units rooms come in.
pub fn insunits_m(code: i16) -> Option<f64> {
    match code {
        4 => Some(0.001),
        5 => Some(0.01),
        6 => Some(1.0),
        _ => None,
    }
}

/// The drawing unit that makes the rooms look like rooms, from metres,
/// centimetres and millimetres. Room tags are written about 0.3 m tall on
/// the floor, so their height suggests a unit; it is taken when the rooms it
/// finds are typically between 1 and 1,000 m². Otherwise the unit that finds
/// the most such rooms. The unit and the rooms in it; `None` if no unit fits.
/// Wall lines packed so tight that they are hatching or detail drawn as
/// lines, not walls: merging them would take more memory than a laptop has
/// (a glass hatch on a window layer, 7,431 lines in one square metre, took
/// 4 GB in 5 s). Measured as the sum, over square metres, of the lines in
/// each squared: sample plans reach 3 × 10⁷; the view with that hatch 5 × 10⁸.
fn crowded(lines: &[[[f64; 2]; 2]], unit_m: f64) -> bool {
    const MAX_CROWDING: f64 = 1e8;
    let cell = 1.0 / unit_m;
    let mut cells: HashMap<(i64, i64), u32> = HashMap::new();
    for [a, b] in lines {
        let (x0, x1) = ((a[0].min(b[0]) / cell).floor() as i64, (a[0].max(b[0]) / cell).floor() as i64);
        let (y0, y1) = ((a[1].min(b[1]) / cell).floor() as i64, (a[1].max(b[1]) / cell).floor() as i64);
        // Long lines cross few others for their length.
        if (x1 - x0 + 1) * (y1 - y0 + 1) > 64 {
            continue;
        }
        for x in x0..=x1 {
            for y in y0..=y1 {
                *cells.entry((x, y)).or_default() += 1;
            }
        }
    }
    cells.values().map(|&n| f64::from(n) * f64::from(n)).sum::<f64>() > MAX_CROWDING
}

/// More wall lines to the square metre than any floor has: in a unit 100
/// times too small, a plan's lines crowd so close that merging them runs a
/// laptop out of memory (a 118,000-line plan in metres, tried in
/// centimetres, took 6 GB in 18 s).
fn too_dense(lines: usize, size: [f64; 2], unit_m: f64) -> bool {
    const MAX_LINES_PER_M2: f64 = 1000.0;
    lines as f64 > MAX_LINES_PER_M2 * size[0] * size[1] * unit_m * unit_m
}

pub fn guess_unit(plan: &Plan) -> Option<(f64, Found)> {
    let (mut min, mut max) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in plan.lines.iter().flatten() {
        min = [min[0].min(p[0]), min[1].min(p[1])];
        max = [max[0].max(p[0]), max[1].max(p[1])];
    }
    let size = [max[0] - min[0], max[1] - min[1]];
    let extent = size[0].max(size[1]);
    // The rooms `unit_m` finds, if they look like rooms.
    let rooms_in = |unit_m: f64| -> Option<Found> {
        let s = Settings::new(unit_m);
        // Lines drawn wider than a two-hundredth of the plan: not this unit,
        // and slow to find out.
        if s.gap_m / unit_m > extent / 200.0 || too_dense(plan.lines.len(), size, unit_m) {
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

/// How much of `contours` is not wall, within `tol`: where it runs along
/// `splits`, or along `edges` with no line of `walls` there too.
fn not_walls(
    contours: &[Contour],
    splits: &[[[f64; 2]; 2]],
    edges: &[[[f64; 2]; 2]],
    walls: &[[[f64; 2]; 2]],
    tol: f64,
) -> f64 {
    let mut total = 0.0;
    for c in contours {
        for i in 0..c.len() {
            let (a, b) = (c[i], c[(i + 1) % c.len()]);
            let len = dist(a, b);
            if len <= tol {
                continue;
            }
            let on = |segs: &mut dyn Iterator<Item = &[[f64; 2]; 2]>| {
                let mut spans: Vec<[f64; 2]> = segs.filter_map(|s| covered(a, b, s, tol)).collect();
                merge(&mut spans);
                spans
            };
            let (mut open, edge_spans) = (on(&mut splits.iter()), on(&mut edges.iter()));
            if edge_spans.is_empty() {
                total += len * measure(&open);
                continue;
            }
            let (lo, hi) = ([a[0].min(b[0]) - tol, a[1].min(b[1]) - tol], [a[0].max(b[0]) + tol, a[1].max(b[1]) + tol]);
            let near = |w: &&[[f64; 2]; 2]| {
                w[0][0].max(w[1][0]) >= lo[0]
                    && w[0][0].min(w[1][0]) <= hi[0]
                    && w[0][1].max(w[1][1]) >= lo[1]
                    && w[0][1].min(w[1][1]) <= hi[1]
            };
            let wall_spans = on(&mut walls.iter().filter(near));
            open.extend(subtract(&edge_spans, &wall_spans));
            merge(&mut open);
            total += len * measure(&open);
        }
    }
    total
}

/// The part of edge `a`–`b` (as 0..1 along it) that segment `s` runs along, within `tol`.
fn covered(a: [f64; 2], b: [f64; 2], s: &[[f64; 2]; 2], tol: f64) -> Option<[f64; 2]> {
    let d = [b[0] - a[0], b[1] - a[1]];
    let len2 = d[0] * d[0] + d[1] * d[1];
    let len = len2.sqrt();
    let off = |p: [f64; 2]| ((p[0] - a[0]) * d[1] - (p[1] - a[1]) * d[0]).abs() / len;
    if off(s[0]) > tol || off(s[1]) > tol {
        return None;
    }
    let t = |p: [f64; 2]| ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / len2;
    let (t0, t1) = (t(s[0]).min(t(s[1])).max(0.0), t(s[0]).max(t(s[1])).min(1.0));
    (t1 > t0).then_some([t0, t1])
}

fn merge(spans: &mut Vec<[f64; 2]>) {
    spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut out: Vec<[f64; 2]> = Vec::new();
    for s in spans.drain(..) {
        match out.last_mut() {
            Some(last) if s[0] <= last[1] => last[1] = last[1].max(s[1]),
            _ => out.push(s),
        }
    }
    *spans = out;
}

fn measure(spans: &[[f64; 2]]) -> f64 {
    spans.iter().map(|s| s[1] - s[0]).sum()
}

/// The parts of merged spans `a` outside merged spans `b` (both sorted).
fn subtract(a: &[[f64; 2]], b: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut out = Vec::new();
    for &[mut lo, hi] in a {
        for y in b {
            if y[1] <= lo || y[0] >= hi {
                continue;
            }
            if y[0] > lo {
                out.push([lo, y[0]]);
            }
            lo = y[1];
        }
        if hi > lo {
            out.push([lo, hi]);
        }
    }
    out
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
/// Whether `p` is in untagged space `u`: in its outline and in none of
/// its islands.
fn in_space(u: &Space, p: [f64; 2]) -> bool {
    contains(&u.outline, p) && !u.islands.iter().any(|ring| contains(ring, p))
}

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

    #[test]
    fn spans_take_away_what_they_share() {
        assert_eq!(subtract(&[[0.0, 1.0]], &[[0.2, 0.3], [0.5, 0.6]]), [[0.0, 0.2], [0.3, 0.5], [0.6, 1.0]]);
        assert_eq!(subtract(&[[0.0, 0.4], [0.5, 1.0]], &[[0.3, 0.6]]), [[0.0, 0.3], [0.6, 1.0]]);
        assert_eq!(subtract(&[[0.2, 0.4]], &[[0.0, 1.0]]), Vec::<[f64; 2]>::new());
        assert_eq!(subtract(&[[0.2, 0.4]], &[[0.5, 1.0]]), [[0.2, 0.4]]);
    }

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<[[f64; 2]; 2]> {
        vec![[[x0, y0], [x1, y0]], [[x1, y0], [x1, y1]], [[x1, y1], [x0, y1]], [[x0, y1], [x0, y0]]]
    }

    fn label(text: &str, x: f64, y: f64) -> Label {
        Label { text: text.into(), at: [x, y], height: 0.3 }
    }

    #[test]
    fn a_closed_room_measures_to_its_lines() {
        let plan = Plan { lines: rect(0.0, 0.0, 10.0, 4.0), labels: vec![label("G-1", 5.0, 2.0)], ..Plan::default() };
        let found = find(&plan, &Settings::new(1.0));
        assert_eq!(found.rooms.len(), 1);
        let room = &found.rooms[0];
        assert!((room.area_m2 - 40.0).abs() < 0.01, "{}", room.area_m2);
        assert!((room.perimeter_m - 28.0).abs() < 0.05, "{}", room.perimeter_m);
        assert_eq!(room.number, "G-1");
        assert!(found.open_tags.is_empty());
    }

    #[test]
    fn the_spots_resting_on_a_guess_are_listed() {
        // Two rooms either side of a wall 0.2 m thick with an opening 1 m
        // wide in it, and no door drawn.
        let mut lines = rect(0.0, 0.0, 10.0, 3.0);
        for x in [5.0, 5.2] {
            lines.push([[x, 0.0], [x, 1.0]]);
            lines.push([[x, 2.0], [x, 3.0]]);
        }
        lines.push([[5.0, 1.0], [5.2, 1.0]]);
        lines.push([[5.0, 2.0], [5.2, 2.0]]);
        let labels = vec![label("G-1", 2.5, 1.5), label("G-2", 7.5, 1.5)];
        let mut plan = Plan { lines, labels, ..Plan::default() };
        let found = find(&plan, &Settings::new(1.0));
        assert_eq!(found.rooms.len(), 2);
        assert_eq!(found.doubts.len(), 1, "{:?}", found.doubts);
        assert_eq!(found.doubts[0].kind, DoubtKind::NoDoor);
        // With its door drawn there is nothing to look at.
        plan.swings = vec![Swing { hinge: [5.0, 1.0], ends: [[5.0, 2.0], [4.0, 1.0]], leaf: Some(1) }];
        let found = find(&plan, &Settings::new(1.0));
        assert_eq!((found.rooms.len(), found.doubts.len()), (2, 0), "{:?}", found.doubts);
    }

    #[test]
    fn units_scale_the_area() {
        // The same room drawn in millimetres.
        let mut plan = Plan {
            lines: rect(0.0, 0.0, 10_000.0, 4_000.0),
            labels: vec![label("G-1", 5_000.0, 2_000.0)],
            ..Plan::default()
        };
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
        let mut plan = Plan {
            lines: rect(0.0, 0.0, 2_000.0, 2_000.0),
            labels: vec![label("G-1", 1_000.0, 1_000.0)],
            ..Plan::default()
        };
        plan.labels[0].height = 30.0;
        assert_eq!(guess_unit(&plan).map(|g| g.0), Some(0.01));
        plan.labels[0].height = 300.0;
        assert_eq!(guess_unit(&plan).map(|g| g.0), Some(0.001));
    }

    #[test]
    fn a_unit_that_crowds_the_lines_is_not_tried() {
        // A 400 × 300 unit room with 12,000 short lines in it, tagged 30
        // units tall: centimetres by the tag, but 12,000 lines in a 4 × 3 m
        // floor is a thousand to the square metre. In metres the room is
        // 120,000 m², so no unit fits.
        let mut lines = rect(0.0, 0.0, 400.0, 300.0);
        for i in 0..120 {
            for j in 0..100 {
                let (x, y) = (2.0 + 3.3 * i as f64, 1.0 + 2.9 * j as f64);
                lines.push([[x, y], [x + 0.1, y]]);
            }
        }
        let mut plan = Plan { lines, labels: vec![label("G-1", 201.0, 151.5)], ..Plan::default() };
        plan.labels[0].height = 30.0;
        assert_eq!(guess_unit(&plan).map(|g| g.0), None);
        // D07's main plan: 118,060 lines on 308 × 398 units.
        assert!(!too_dense(118_060, [308.0, 398.0], 1.0));
        assert!(too_dense(118_060, [308.0, 398.0], 0.01));
    }

    #[test]
    fn many_lines_in_one_space_are_read_without_a_panic() {
        // 50 spaces of 30 lines of mixed heights at nearby rows, as when texts
        // stand in for tags: "level with" doesn't chain, and sorting by it
        // panicked on about 4 spaces in 10.
        let mut seed: u64 = 7;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % 1000) as f64 / 1000.0
        };
        for _ in 0..50 {
            let labels: Vec<Label> = (0..30)
                .map(|k| Label {
                    text: format!("word{k}"),
                    at: [1.0 + 8.0 * rnd(), 1.0 + 3.0 * rnd()],
                    height: 0.2 + rnd(),
                })
                .collect();
            let plan = Plan { lines: rect(0.0, 0.0, 10.0, 10.0), labels, ..Plan::default() };
            let (_, name) = names(&plan, &(0..30).collect::<Vec<_>>());
            assert_eq!(name.split(' ').count(), 30);
        }
        // Rows still read top down, each right to left.
        let tags = |l: &[(&str, f64, f64)]| Plan {
            labels: l.iter().map(|&(t, x, y)| Label { text: t.into(), at: [x, y], height: 0.3 }).collect(),
            ..Plan::default()
        };
        let p = tags(&[("c", 1.0, 1.0), ("b", 1.0, 2.0), ("a", 3.0, 2.1), ("d", 0.5, 0.95)]);
        assert_eq!(names(&p, &[0, 1, 2, 3]).1, "a b c d");
    }

    #[test]
    fn lines_crowded_like_hatching_find_no_rooms() {
        // A 10 × 10 m room with 12,100 one-millimetre strokes in one square
        // metre of it: hatching drawn as lines, not walls.
        let mut lines = rect(0.0, 0.0, 10.0, 10.0);
        let room = Plan { lines: lines.clone(), labels: vec![label("G-1", 5.0, 5.0)], ..Plan::default() };
        assert_eq!(find(&room, &Settings::new(1.0)).rooms.len(), 1);
        for i in 0..110 {
            for j in 0..110 {
                let (x, y) = (1.0 + 0.009 * i as f64, 1.0 + 0.009 * j as f64);
                lines.push([[x, y], [x + 0.001, y]]);
            }
        }
        let hatched = Plan { lines, ..room.clone() };
        let found = find(&hatched, &Settings::new(1.0));
        assert!(found.rooms.is_empty());
        assert_eq!(found.open_tags, vec![0]);
        // It says why, so the viewer doesn't blame an opening.
        assert!(found.crowded && !find(&room, &Settings::new(1.0)).crowded);
        // An outline the engineer draws is still a room.
        let outlined = Plan { zones: vec![vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]], ..hatched };
        let found = find(&outlined, &Settings::new(1.0));
        assert_eq!((found.rooms.len(), found.crowded), (1, true));
    }

    #[test]
    fn lines_that_nearly_meet_still_close_a_room() {
        // The last wall stops 2 mm short.
        let mut lines = rect(0.0, 0.0, 5.0, 5.0);
        lines[3] = [[0.0, 5.0], [0.0, 0.002]];
        let plan = Plan { lines, labels: vec![label("A", 2.5, 2.5)], ..Plan::default() };
        assert_eq!(find(&plan, &Settings::new(1.0)).rooms.len(), 1);
    }

    #[test]
    fn a_tag_outside_every_space_is_reported() {
        let plan = Plan { lines: rect(0.0, 0.0, 5.0, 5.0), labels: vec![label("G-2", 20.0, 2.0)], ..Plan::default() };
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
        let plan = Plan { lines, labels: vec![label("G-1", 10.0, 8.0), label("G-2", 3.5, 3.5)], ..Plan::default() };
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
        let plan = Plan { lines, labels: vec![label("G-1", 5.0, 8.0)], ..Plan::default() };
        let found = find(&plan, &Settings::new(1.0));
        assert_eq!(found.rooms.len(), 1);
        assert!((found.rooms[0].area_m2 - 200.0).abs() < 0.02, "{}", found.rooms[0].area_m2);
        // The column's inside is part of the room, not a space of its own.
        assert!(found.untagged.is_empty(), "{:?}", found.untagged);
    }

    #[test]
    fn a_lift_standing_in_a_room_is_taken_off_with_its_walls() {
        // A stair hall 10 by 8 m with a lift shaft 2 by 2 m inside walls
        // 0.2 m thick standing in it, its door 0.9 m wide.
        let mut lines = rect(0.0, 0.0, 10.0, 8.0);
        for (lo, hi) in [(4.0, 6.4), (4.2, 6.2)] {
            let (b, t) = (lo - 2.0, hi - 2.0);
            lines.extend([[[lo, b], [hi, b]], [[lo, b], [lo, t]], [[lo, t], [hi, t]]]);
            lines.extend([[[hi, b], [hi, 2.75]], [[hi, 3.65], [hi, t]]]);
        }
        lines.extend([[[6.2, 2.75], [6.4, 2.75]], [[6.2, 3.65], [6.4, 3.65]]]);
        let plan = Plan { lines, labels: vec![label("G-1", 2.0, 6.0)], ..Plan::default() };
        let found = find(&plan, &Settings::new(1.0));
        assert_eq!(found.rooms.len(), 1);
        assert!((found.rooms[0].area_m2 - (80.0 - 2.4 * 2.4)).abs() < 0.01, "{}", found.rooms[0].area_m2);
        // The shaft is listed, so it can be named and measured.
        assert_eq!(found.untagged.len(), 1, "{:?}", found.untagged);
        assert!((found.untagged[0].area_m2 - 4.0).abs() < 0.01, "{}", found.untagged[0].area_m2);
    }

    #[test]
    fn a_niche_open_to_the_room_past_its_face_line_stays_in_it() {
        // A block 2.4 by 1.5 m standing in the hall, with a niche 2 m wide
        // and 1.3 m deep: its mouth open, or drawn closed on the block's face.
        for closed in [false, true] {
            let mut lines = rect(0.0, 0.0, 10.0, 8.0);
            lines.extend([[[4.2, 4.5], [4.0, 4.5]], [[4.0, 4.5], [4.0, 3.0]], [[4.0, 3.0], [6.4, 3.0]]]);
            lines.extend([[[6.4, 3.0], [6.4, 4.5]], [[6.4, 4.5], [6.2, 4.5]]]);
            lines.extend([[[4.2, 4.5], [4.2, 3.2]], [[4.2, 3.2], [6.2, 3.2]], [[6.2, 3.2], [6.2, 4.5]]]);
            if closed {
                lines.push([[4.2, 4.5], [6.2, 4.5]]);
            }
            let plan = Plan { lines, labels: vec![label("G-1", 2.0, 6.0)], ..Plan::default() };
            let found = find(&plan, &Settings::new(1.0));
            assert_eq!(found.rooms.len(), 1, "{closed}");
            assert!((found.rooms[0].area_m2 - 80.0).abs() < 0.02, "{closed}: {}", found.rooms[0].area_m2);
            assert!(found.untagged.is_empty(), "{closed}: {:?}", found.untagged);
        }
    }

    #[test]
    fn what_stands_in_a_space_with_rooms_or_spaces_of_its_own_is_not_its_floor() {
        // A space 4 by 4 m with no tag; in it, 0.2 m off its walls all round,
        // a block 3.6 m square holding one space: the strip round the block is
        // a wall's cavity, no space.
        let mut lines = rect(0.0, 0.0, 4.0, 4.0);
        lines.extend(rect(0.2, 0.2, 3.8, 3.8));
        let found = find(&Plan { lines, ..Plan::default() }, &Settings::new(1.0));
        let areas: Vec<f64> = found.untagged.iter().map(|u| (u.area_m2 * 100.0).round() / 100.0).collect();
        assert_eq!(areas, [12.96], "{areas:?}");
        // A hall 10 by 8 m with no tag, a store 3 by 3 m tagged in it, and a
        // column 0.8 m square: the hall is 71 m² (the column is floor).
        let mut lines = rect(0.0, 0.0, 10.0, 8.0);
        lines.extend(rect(2.0, 2.0, 5.0, 5.0));
        lines.extend(rect(7.0, 5.0, 7.8, 5.8));
        let plan = Plan { lines, labels: vec![label("G-2", 3.5, 3.5)], ..Plan::default() };
        let found = find(&plan, &Settings::new(1.0));
        let areas: Vec<f64> = found.untagged.iter().map(|u| (u.area_m2 * 100.0).round() / 100.0).collect();
        assert_eq!(areas, [71.0], "{areas:?}");
        // So too where the rooms are divided again, by a line drawn away
        // from both: the store is not counted twice.
        let far = vec![[[20.0, 20.0], [30.0, 20.0]]];
        for plan in [Plan { area_lines: far.clone(), ..plan.clone() }, Plan { splits: far, ..plan }] {
            let found = find(&plan, &Settings::new(1.0));
            let areas: Vec<f64> = found.untagged.iter().map(|u| (u.area_m2 * 100.0).round() / 100.0).collect();
            assert_eq!(areas, [71.0], "{areas:?}");
        }
    }

    #[test]
    fn a_door_into_a_space_is_an_opening_closed_on_both_faces() {
        // A space 2 by 2 m; a door 0.9 m wide in its wall 0.2 m thick.
        let q = Hole::new(0, vec![[0.0, 0.0], [0.0, 2.0], [2.0, 2.0], [2.0, 0.0]]);
        let (inner, outer) = ([[2.0, 0.5], [2.0, 1.4]], [[2.2, 1.4], [2.2, 0.5]]);
        let door = |closed: &[[[f64; 2]; 2]]| entered(&q, closed, 0.005, 0.1, 1.0);
        assert!(door(&[inner, outer]));
        assert!(door(&[outer, [[2.0, 0.45], [2.0, 1.43]]]), "jambs a few centimetres apart");
        // A niche's mouth closed on one line; one face of another opening.
        assert!(!door(&[inner]));
        assert!(!door(&[outer]));
        // Lines beyond that are no other face of this opening.
        assert!(!door(&[inner, [[2.2, 0.0], [2.2, 2.0]]]));
        assert!(!door(&[inner, [[2.2, 0.5], [2.2, 1.0]]]));
        assert!(!door(&[inner, [[3.5, 0.5], [3.5, 1.4]]]));
        assert!(!door(&[inner, [[2.0, 1.6], [2.0, 2.5]]]));
    }

    #[test]
    fn a_name_just_across_a_line_from_its_number_names_that_room() {
        // A hall 10 by 8 m with a niche 2 by 1.3 m let into its bottom wall,
        // closed by a line on the wall's face. The niche's name is written
        // just above that line, its number inside.
        let mut lines = vec![[[0.0, 0.0], [4.0, 0.0]], [[6.0, 0.0], [10.0, 0.0]], [[0.0, 8.0], [10.0, 8.0]]];
        lines.extend([[[0.0, 0.0], [0.0, 8.0]], [[10.0, 0.0], [10.0, 8.0]], [[4.0, 0.0], [6.0, 0.0]]]);
        lines.extend([[[4.0, 0.0], [4.0, -1.3]], [[4.0, -1.3], [6.0, -1.3]], [[6.0, -1.3], [6.0, 0.0]]]);
        let labels =
            vec![label("G-1", 5.0, 6.0), label("Hall", 5.0, 6.5), label("G-2", 5.0, -0.5), label("Niche", 5.0, 0.2)];
        let plan = Plan { lines, labels, ..Plan::default() };
        let found = find(&plan, &Settings::new(1.0));
        let name = |n: &str| found.rooms.iter().find(|r| r.number == n).map(|r| r.name.clone());
        assert_eq!(name("G-1").as_deref(), Some("Hall"));
        assert_eq!(name("G-2").as_deref(), Some("Niche"));
        // So too where the rooms are divided again: by the drawing's area
        // lines, or the engineer's, here clear of both rooms.
        let far = vec![[[-5.0, 20.0], [15.0, 20.0]]];
        for plan in [
            Plan { area_lines: far.clone(), ..plan.clone() },
            Plan { splits: far.clone(), ..plan.clone() },
            Plan { zones: vec![vec![[-5.0, 20.0], [15.0, 20.0], [15.0, 25.0], [-5.0, 25.0]]], ..plan.clone() },
        ] {
            let found = find(&plan, &Settings::new(1.0));
            let name = |n: &str| found.rooms.iter().find(|r| r.number == n).map(|r| r.name.clone());
            assert_eq!(name("G-1").as_deref(), Some("Hall"));
            assert_eq!(name("G-2").as_deref(), Some("Niche"), "{:?}", found.rooms);
        }

        // Not when the niche has a name of its own, nor when the hall is
        // numbered only beside it: then it is the hall's.
        let mut plan = plan;
        plan.labels.push(label("Alcove", 5.0, -0.9));
        let found = find(&plan, &Settings::new(1.0));
        let name = |n: &str| found.rooms.iter().find(|r| r.number == n).map(|r| r.name.clone());
        assert_eq!(name("G-2").as_deref(), Some("Alcove"));
        plan.labels.truncate(4);
        plan.labels[0].at = [5.0, 0.6];
        let found = find(&plan, &Settings::new(1.0));
        let name = |n: &str| found.rooms.iter().find(|r| r.number == n).map(|r| r.name.clone());
        assert_eq!(name("G-2").as_deref(), Some(""));

        // Nor out of a room it alone names, nor out of a space listed
        // unnamed: a void. Out of no space at all, it is; but no void's name.
        // Nor beside a second number, whichever is read first.
        let with = |labels: Vec<Label>| {
            let found = find(&Plan { labels, ..plan.clone() }, &Settings::new(1.0));
            let name = found.rooms.iter().find(|r| r.number == "G-2").map(|r| r.name.clone());
            (name, found.open_tags.len())
        };
        let (number, niche) = (label("G-2", 5.0, -0.5), label("Niche", 5.0, 0.2));
        assert_eq!(with(vec![number.clone(), niche.clone()]).0.as_deref(), Some(""));
        assert_eq!(with(vec![number.clone(), label("VOID", 5.0, 4.0), niche.clone()]).0.as_deref(), Some(""));
        let first = vec![number, niche, label("G-1", 5.0, 0.6), label("Hall", 5.0, 6.5)];
        assert_eq!(with(first).0.as_deref(), Some(""));
        let hall = [label("G-1", 5.0, 6.0), label("Hall", 5.0, 6.5), label("G-2", 5.0, -1.0)];
        for (text, named, open) in [("Niche", "Niche", 0), ("VOID", "", 1)] {
            let labels = [&hall[..], &[label(text, 5.0, -1.6)]].concat();
            assert_eq!(with(labels), (Some(named.to_string()), open), "{text}");
        }
        // Nor is a name in no space inside a plan in the space round it: the
        // niche's back wall drawn 0.2 thick, the name in it, and the plan in
        // a frame. Its yard is a space; the plan stands in it, measured apart.
        let mut lines = plan.lines.clone();
        lines.extend([[[4.0, -1.3], [4.0, -1.5]], [[4.0, -1.5], [6.0, -1.5]], [[6.0, -1.5], [6.0, -1.3]]]);
        lines.extend(rect(-5.0, -5.0, 15.0, 13.0));
        let labels = [&hall[..], &[label("Niche", 5.0, -1.4)]].concat();
        // Also with the rooms divided by a line away from them.
        for area_lines in [vec![], vec![[[20.0, 20.0], [30.0, 20.0]]]] {
            let plan = Plan { lines: lines.clone(), labels: labels.clone(), area_lines, ..Plan::default() };
            let found = find(&plan, &Settings::new(1.0));
            assert!(!found.untagged.is_empty(), "the yard is listed");
            let name = found.rooms.iter().find(|r| r.number == "G-2").map(|r| r.name.as_str());
            assert_eq!(name, Some("Niche"), "{:?}", found.rooms);
        }
    }

    #[test]
    fn a_line_drawn_where_no_wall_stands_divides_but_never_shaves() {
        // A lobby open to a corridor, the engineer's line across the
        // corridor's mouth stopping a few millimetres short of its far wall;
        // a line 5 cm inside the lobby's back wall; three short ones boxing
        // in a step, none cutting anything alone.
        let mut lines = rect(0.0, 0.0, 10.0, 10.0);
        lines.retain(|l| l[0][1] != 10.0 || l[1][1] != 10.0);
        lines.extend([[[0.0, 10.0], [8.0, 10.0]], [[8.0, 10.0], [8.0, 20.0]], [[10.0, 10.0], [10.0, 20.0]]]);
        lines.extend([[[8.0, 20.0], [10.0, 20.0]]]);
        let plan = Plan {
            lines,
            labels: vec![label("G-1", 5.0, 5.0)],
            area_lines: vec![
                [[8.0, 10.0], [9.997, 10.0]],
                [[0.0, 0.05], [10.0, 0.05]],
                [[2.0, 9.7], [4.0, 9.7]],
                [[2.0, 9.7], [2.0, 10.0]],
                [[4.0, 9.7], [4.0, 10.0]],
            ],
            ..Plan::default()
        };
        let found = find(&plan, &Settings::new(1.0));
        assert_eq!(found.rooms.len(), 1);
        assert!((found.rooms[0].area_m2 - 100.0).abs() < 0.01, "{}", found.rooms[0].area_m2);
        let areas: Vec<f64> = found.untagged.iter().map(|u| u.area_m2.round()).collect();
        assert_eq!(areas, [20.0], "the corridor, on its own");
        // Without the lines, one space.
        let found = find(&Plan { area_lines: vec![], ..plan }, &Settings::new(1.0));
        assert!((found.rooms[0].area_m2 - 120.0).abs() < 0.01, "{}", found.rooms[0].area_m2);
    }

    #[test]
    fn a_name_written_on_another_layer_names_a_space_no_tag_names() {
        // A tagged room and a lobby beside it, named in two lines among the
        // other notes; a stray room word in the tagged room.
        let mut lines = rect(0.0, 0.0, 10.0, 10.0);
        lines.extend(rect(10.0, 0.0, 20.0, 10.0));
        let labels = vec![
            label("G-1", 5.0, 5.0),
            label("قاعة", 5.0, 4.5),
            label("بهو المدخل", 15.0, 5.0),
            label("الخلفي", 15.0, 4.6),
            label("مصعد", 3.0, 3.0),
        ];
        let plan = Plan { lines, labels, elsewhere: vec![2, 3, 4], ..Plan::default() };
        let found = find(&plan, &Settings::new(1.0));
        let read: Vec<(&str, &str, f64)> =
            found.rooms.iter().map(|r| (r.number.as_str(), r.name.as_str(), r.area_m2.round())).collect();
        assert_eq!(read, [("G-1", "قاعة", 100.0), ("", "بهو المدخل الخلفي", 100.0)]);
        assert!(found.untagged.is_empty() && found.open_tags.is_empty(), "{:?}", found.open_tags);
        // Two names apart in one space: neither is read.
        let mut two = plan.clone();
        two.labels[3].at = [12.0, 2.0];
        let found = find(&two, &Settings::new(1.0));
        assert_eq!(found.rooms.len(), 1);
        assert_eq!(found.untagged.len(), 1);
        assert!(found.open_tags.is_empty());
        // Nor round a tagged room: the space holding the plan.
        let mut framed = plan.clone();
        framed.lines.extend(rect(-10.0, -10.0, 30.0, 20.0));
        framed.labels[2].at = [15.0, 15.0];
        framed.labels[3].at = [15.0, 14.6];
        let found = find(&framed, &Settings::new(1.0));
        assert_eq!(found.rooms.len(), 1, "{:?}", found.rooms.iter().map(|r| &r.name).collect::<Vec<_>>());
    }

    #[test]
    fn a_number_fallen_in_a_strip_under_its_room_joins_its_name() {
        // A room over a strip 75 mm deep (between a wall's closing line and
        // a curtain wall), its tag written across the edge: the number's
        // middle falls in the strip, the name's in the room. Both are drawn
        // twice, one copy on the other.
        let mut lines = rect(0.0, 0.0, 4.0, 3.0);
        lines.extend(rect(0.0, -0.075, 4.0, 0.0));
        let labels =
            vec![label("Room", 2.0, 0.6), label("17", 2.0, -0.04), label("Room", 2.0, 0.6), label("17", 2.001, -0.04)];
        let mut plan = Plan { lines, labels, ..Plan::default() };
        let read = |plan: &Plan| {
            let found = find(plan, &Settings::new(1.0));
            let rooms: Vec<(String, String)> = found.rooms.iter().map(|r| (r.number.clone(), r.name.clone())).collect();
            (rooms, found.open_tags, found.doubts.len())
        };
        let one = (vec![("17".to_string(), "Room".to_string())], vec![], 0);
        assert_eq!(read(&plan), one);
        // The same where the rooms are divided by lines drawn on an area layer.
        plan.area_lines = vec![[[-2.0, 5.0], [6.0, 5.0]]];
        assert_eq!(read(&plan), one);
        // Not a number written much smaller (a door's tag, a note).
        plan.labels = vec![label("Room", 2.0, 0.6), Label { text: "17".into(), at: [2.0, -0.04], height: 0.12 }];
        assert_eq!(read(&plan), (vec![(String::new(), "Room".to_string())], vec![1], 0));
        // Nor one standing off past the room's other wall, more than a line
        // from its edge: a tag written across the edge has its number on it.
        plan.labels = vec![label("Room", 2.0, 2.7), label("17", 2.0, 3.35)];
        assert_eq!(read(&plan), (vec![(String::new(), "Room".to_string())], vec![1], 0));
        // A name over three lines, the number under the last: one tag.
        plan.labels = vec![
            label("Manager", 2.0, 1.46),
            label("Office", 2.0, 0.96),
            label("A=12.50 m2", 2.0, 0.46),
            label("17", 2.0, -0.04),
        ];
        let tagged = vec![("17".to_string(), "Manager Office A=12.50 m2".to_string())];
        assert_eq!(read(&plan), (tagged, vec![], 0));

        // A door's tag in a wall beside a room's name, where the plan numbers
        // no room with its letters: no number of the room's.
        let mut lines = rect(0.0, 0.0, 1.5, 1.2);
        lines.extend(rect(0.0, 1.2, 1.5, 1.4));
        let door_tag = Label { text: "D3".into(), at: [0.75, 1.3], height: 0.25 };
        let mut wc = Plan { lines, labels: vec![label("WC", 0.75, 0.6), door_tag], ..Plan::default() };
        assert_eq!(read(&wc), (vec![(String::new(), "WC".to_string())], vec![1], 0));
        // Where the plan numbers its rooms so, it is the room's.
        wc.lines.extend(rect(3.0, 0.0, 6.0, 3.0));
        wc.labels.extend([label("D-01", 4.5, 2.0), label("Office", 4.5, 1.5)]);
        let found = find(&wc, &Settings::new(1.0));
        assert!(found.rooms.iter().any(|r| r.number == "D3" && r.name == "WC"), "{:?}", found.rooms);

        // A room with its own number and name in the same space: the strip's
        // number stays out, and the two rooms in one space are a spot to check.
        let strip = |dx: f64| {
            let mut lines = rect(dx, 0.0, dx + 8.0, 3.0);
            lines.extend(rect(dx, -0.075, dx + 8.0, 0.0));
            let labels = vec![
                label("Room", dx + 2.0, 0.6),
                label("17", dx + 2.0, -0.04),
                label("Store", dx + 6.0, 1.6),
                label("16", dx + 6.0, 1.0),
            ];
            Plan { lines, labels, ..Plan::default() }
        };
        // Two floors in one view: a spot on each. One drawn twice: one spot.
        for (dx, spots) in [(20.0, 2), (0.0, 1)] {
            let (mut plan, more) = (strip(0.0), strip(dx));
            plan.lines.extend(more.lines);
            plan.labels.extend(more.labels);
            let found = find(&plan, &Settings::new(1.0));
            let shared = found.doubts.iter().filter(|d| d.kind == DoubtKind::Shared).count();
            assert_eq!(shared, spots, "{:?}", found.doubts);
        }
        let found = find(&strip(0.0), &Settings::new(1.0));
        assert!(found.rooms.len() == 1 && found.rooms[0].number == "16", "{:?}", found.rooms);
        assert_eq!(found.open_tags, vec![1]);
        assert_eq!(found.doubts.len(), 1);
        assert_eq!(found.doubts[0].kind, DoubtKind::Shared);
        assert_eq!(found.doubts[0].at, [[2.0, -0.04], [6.0, 1.0]]);
    }

    #[test]
    fn a_tag_whose_middle_falls_in_a_walls_cavity_names_no_room() {
        // Two rooms either side of a cavity wall: faces 0.075 m apart, closed
        // at the ends. A tag written across the wall has its middle in the
        // cavity; one written in a room goes to the room.
        let mut lines = rect(0.0, 0.0, 10.0, 8.0);
        lines.extend(rect(0.0, 4.0, 10.0, 4.075));
        let mut plan = Plan { lines, labels: vec![label("G-1", 5.0, 4.04)], ..Plan::default() };
        let found = find(&plan, &Settings::new(1.0));
        assert!(found.rooms.is_empty(), "{:?}", found.rooms.iter().map(|r| r.area_m2).collect::<Vec<_>>());
        assert_eq!(found.open_tags, vec![0]);

        // Nor the space round it: here a frame 2 m out, as a sheet's.
        plan.lines.extend(rect(-2.0, -2.0, 12.0, 10.0));
        let found = find(&plan, &Settings::new(1.0));
        assert!(found.rooms.is_empty(), "{:?}", found.rooms.iter().map(|r| r.area_m2).collect::<Vec<_>>());
        assert_eq!(found.open_tags, vec![0]);
    }

    #[test]
    fn a_sheets_frame_round_two_plans_is_no_room() {
        // Two plans side by side, a room in each, in a frame drawn as one
        // line, with a tag written in the frame beside a plan (its room's
        // walls on a layer not read).
        let mut lines = rect(0.0, 0.0, 10.0, 8.0);
        lines.extend(rect(20.0, 0.0, 30.0, 8.0));
        let frame = rect(-10.0, -10.0, 40.0, 20.0);
        let labels = vec![label("G-1", 5.0, 4.0), label("F-1", 25.0, 4.0), label("G-2", 12.0, 4.0)];
        let plan = Plan { lines: [lines.clone(), frame].concat(), labels: labels.clone(), ..Plan::default() };
        let found = find(&plan, &Settings::new(1.0));
        let numbers: Vec<&str> = found.rooms.iter().map(|r| r.number.as_str()).collect();
        assert_eq!(numbers.len(), 2, "{numbers:?}");
        assert!(!numbers.contains(&"G-2"));
        assert_eq!(found.open_tags, vec![2]);
        // A wall round them, two faces 0.2 apart, is a room's: a hall round
        // two blocks of rooms.
        let walls = [rect(-10.0, -10.0, 40.0, 20.0), rect(-10.2, -10.2, 40.2, 20.2)].concat();
        let found = find(&Plan { lines: [lines, walls].concat(), labels, ..Plan::default() }, &Settings::new(1.0));
        assert_eq!(found.rooms.len(), 3, "{:?}", found.rooms.iter().map(|r| &r.number).collect::<Vec<_>>());
        assert!(found.open_tags.is_empty());
    }

    #[test]
    fn the_air_round_a_floor_is_no_room() {
        // A floor of two rooms standing free inside the plot's wall, with
        // the pool below named in the air beside it.
        let mut lines = rect(0.0, 0.0, 10.0, 8.0);
        lines.push([[5.0, 0.0], [5.0, 8.0]]);
        lines.extend(rect(-1.5, -1.5, 11.5, 9.5));
        let labels = vec![label("G-1", 2.5, 4.0), label("G-2", 7.5, 4.0), label("Pool", 5.0, -0.75)];
        let plan = Plan { lines, labels, ..Plan::default() };
        let found = find(&plan, &Settings::new(1.0));
        assert_eq!(found.rooms.len(), 2, "{:?}", found.rooms.iter().map(|r| &r.name).collect::<Vec<_>>());
        assert_eq!(found.open_tags, vec![2]);
        // A door opening onto it: a yard.
        let door = Swing { hinge: [2.0, 0.0], ends: [[2.0, -0.9], [2.9, 0.0]], leaf: None };
        let found = find(&Plan { swings: vec![door], ..plan.clone() }, &Settings::new(1.0));
        assert_eq!(found.rooms.len(), 3);
        // Named as a roof: a floor.
        let mut roof = plan;
        roof.labels[2].text = "ROOF".into();
        assert_eq!(find(&roof, &Settings::new(1.0)).rooms.len(), 3);
    }

    #[test]
    fn a_stub_of_wall_with_its_faces_on_layer_0_closes_the_rooms_either_side() {
        // Two rooms either side of a partition 0.15 thick, its doorway shut;
        // between the partition's end and the wall's face, a stub 0.15 long
        // whose two faces are on layer "0". The wall's face is broken where
        // the partition meets it.
        let mut lines = rect(-0.2, 0.0, 4.0, 4.0);
        lines.extend([
            [[0.0, 0.0], [0.0, 2.0]],
            [[0.0, 2.15], [0.0, 4.0]],
            [[1.0, 2.0], [4.0, 2.0]],
            [[1.0, 2.15], [4.0, 2.15]],
            [[1.0, 2.0], [1.0, 2.15]],
            [[0.15, 2.0], [0.15, 2.15]],
            [[0.15, 2.0], [1.0, 2.0]],
            [[0.15, 2.15], [1.0, 2.15]],
        ]);
        let labels = vec![label("Wash", 2.0, 3.0), label("Living", 2.0, 1.0)];
        let plan =
            |loose: Vec<[[f64; 2]; 2]>| Plan { lines: lines.clone(), labels: labels.clone(), loose, ..Plan::default() };
        let rooms = |loose| find(&plan(loose), &Settings::new(1.0)).rooms;
        assert_eq!(rooms(vec![]).len(), 1);
        let split = rooms(vec![[[0.0, 2.0], [0.15, 2.0]], [[0.0, 2.15], [0.15, 2.15]]]);
        let mut areas: Vec<f64> = split.iter().map(|r| r.area_m2).collect();
        areas.sort_by(f64::total_cmp);
        assert!(areas.len() == 2 && (areas[0] - 7.4).abs() < 0.05 && (areas[1] - 8.0).abs() < 0.05, "{areas:?}");
        // Lines stopping short of the stub's end are no wall's.
        assert_eq!(rooms(vec![[[0.0, 2.0], [0.13, 2.0]], [[0.0, 2.15], [0.13, 2.15]]]).len(), 1);
        // Nor is a line from corner to corner, both joined already: it would
        // shut a niche 0.4 wide off the room.
        let mut niche = rect(0.0, 0.0, 4.0, 3.0);
        niche.retain(|l| l[0][1] != 3.0 || l[1][1] != 3.0);
        niche.extend([[[0.0, 3.0], [1.0, 3.0]], [[1.4, 3.0], [4.0, 3.0]]]);
        niche.extend([[[1.0, 3.0], [1.0, 3.5]], [[1.4, 3.0], [1.4, 3.5]], [[1.0, 3.5], [1.4, 3.5]]]);
        let one = Plan {
            lines: niche,
            labels: vec![label("Room", 2.0, 1.5)],
            loose: vec![[[1.0, 3.0], [1.4, 3.0]]],
            ..Plan::default()
        };
        let found = find(&one, &Settings::new(1.0));
        assert!(found.rooms.len() == 1 && (found.rooms[0].area_m2 - 12.2).abs() < 0.05, "{:?}", found.rooms);
        // The same turned 45°, the wall's face left of the niche running on
        // 60 m: a line that long is still seen meeting the corner.
        let turn = |p: [f64; 2]| {
            let h = std::f64::consts::FRAC_1_SQRT_2;
            [h * (p[0] - p[1]), h * (p[0] + p[1])]
        };
        let mut long = one.clone();
        for l in long.lines.iter_mut().filter(|l| **l == [[0.0, 3.0], [1.0, 3.0]]) {
            l[0] = [-60.0, 3.0];
        }
        long.lines = long.lines.iter().map(|l| l.map(turn)).collect();
        long.loose = long.loose.iter().map(|l| l.map(turn)).collect();
        long.labels[0].at = turn(long.labels[0].at);
        let found = find(&long, &Settings::new(1.0));
        assert!(found.rooms.len() == 1 && (found.rooms[0].area_m2 - 12.2).abs() < 0.05, "{:?}", found.rooms);
    }

    #[test]
    fn a_wide_door_in_a_thick_wall_is_read_inside_a_sheets_frame() {
        // Two rooms either side of a wall 0.35 thick, its opening 1 m wide;
        // a door 1.3 wide hinged by one face at one jamb, shutting past the
        // other. The plan stands in a sheet's frame drawn on a wall layer.
        let mut lines = rect(0.0, 0.0, 10.0, 3.0);
        for x in [5.0, 5.35] {
            lines.extend([[[x, 0.0], [x, 1.0]], [[x, 2.0], [x, 3.0]]]);
        }
        lines.extend([[[5.0, 1.0], [5.35, 1.0]], [[5.0, 2.0], [5.35, 2.0]]]);
        lines.extend(rect(-2.0, -2.0, 12.0, 5.0));
        let swings = vec![Swing { hinge: [5.05, 1.05], ends: [[5.05, 2.35], [3.75, 1.05]], leaf: Some(1) }];
        let labels = vec![label("G-1", 2.5, 1.5), label("G-2", 7.5, 1.5)];
        let found = find(&Plan { lines, labels, swings, ..Plan::default() }, &Settings::new(1.0));
        assert_eq!(found.rooms.len(), 2, "{:?}", found.rooms);
        assert!(found.doubts.is_empty(), "{:?}", found.doubts);
    }

    #[test]
    fn a_void_is_no_room_whatever_is_written_in_it() {
        // Two spaces side by side; the right one is open to the floor below,
        // with that floor's room name showing through.
        let mut lines = rect(0.0, 0.0, 10.0, 8.0);
        lines.push([[5.0, 0.0], [5.0, 8.0]]);
        let labels = vec![label("G-1", 2.0, 4.0), label("Lobby", 7.0, 4.5), label("OPEN TO BELOW", 7.0, 3.5)];
        let found = find(&Plan { lines, labels, ..Plan::default() }, &Settings::new(1.0));
        assert_eq!(found.rooms.len(), 1);
        assert_eq!(found.rooms[0].number, "G-1");
        assert_eq!(found.open_tags, vec![1, 2]);
        assert!(
            found.untagged.iter().any(|u| (u.area_m2 - 40.0).abs() < 0.5),
            "{:?}",
            found.untagged.iter().map(|u| u.area_m2).collect::<Vec<_>>()
        );
        for (text, void) in
            [("Void", true), ("فراغ", true), ("open to below", true), ("Avoid", false), ("Lobby", false)]
        {
            assert_eq!(is_void(text), void, "{text}");
        }
    }

    #[test]
    fn a_scrap_of_text_in_half_a_double_wall_names_nothing() {
        // Two rooms either side of a wall 0.4 thick drawn as two halves, a
        // line down its middle; a scrap of a tag lies in the lower half.
        let mut lines = rect(0.0, 0.0, 10.0, 8.0);
        lines.extend(rect(0.0, 3.8, 10.0, 4.0));
        lines.extend(rect(0.0, 4.0, 10.0, 4.2));
        let labels = vec![label("G-1", 5.0, 2.0), label("G-2", 5.0, 6.0), label("GF", 5.0, 3.9)];
        let found = find(&Plan { lines, labels, ..Plan::default() }, &Settings::new(1.0));
        let areas: Vec<f64> = found.rooms.iter().map(|r| r.area_m2).collect();
        assert_eq!(areas.len(), 2, "{areas:?}");
        // Measured round the half as round a room, not filled over it.
        assert!(areas.iter().all(|a| (a - 38.0).abs() < 0.01), "{areas:?}");
        assert_eq!(found.open_tags, vec![2]);

        // A scrap in a partition standing into a room: the room is measured
        // round the partition, as when the scrap was read as a room of its own.
        let measured = |labels: Vec<Label>| {
            let mut lines = rect(0.0, 0.0, 10.0, 8.0);
            lines.extend(rect(5.0, 0.0, 5.2, 3.0));
            let found = find(&Plan { lines, labels, ..Plan::default() }, &Settings::new(1.0));
            found.rooms.iter().map(|r| r.area_m2).collect::<Vec<f64>>()
        };
        let plain = measured(vec![label("G-1", 2.0, 6.0)]);
        let scrap = measured(vec![label("G-1", 2.0, 6.0), label("GF", 5.1, 1.5)]);
        assert_eq!(scrap.len(), 1, "{scrap:?}");
        assert!((plain[0] - scrap[0] - 0.6).abs() < 0.01, "{plain:?} {scrap:?}");
    }

    #[test]
    fn a_narrow_room_in_a_notch_is_not_filled_over() {
        // A 0.4 m shaft against the hall's bottom wall, tagged: filling the
        // hall's notch around it must not swallow it.
        let mut lines = rect(0.0, 0.0, 10.0, 10.0);
        lines.extend(rect(5.0, 0.0, 5.4, 3.0));
        let plan = Plan { lines, labels: vec![label("G-1", 2.0, 8.0), label("S-1", 5.2, 1.5)], ..Plan::default() };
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
        let plan = Plan { lines, labels: vec![label("G-1", 5.0, 3.0)], ..Plan::default() };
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
            ..Plan::default()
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
            ..Plan::default()
        };
        let room = &find(&plan, &Settings::new(1.0)).rooms[0];
        assert_eq!(room.number, "G-2");
        assert_eq!(room.name, "قاعة الاجتماعات - 40");
    }

    #[test]
    fn a_number_written_twice_is_one_number() {
        // The drawing's tag, and the same number on the engineer's beside it.
        let plan = Plan {
            lines: rect(0.0, 0.0, 10.0, 10.0),
            labels: vec![
                label("16", 3.0, 6.0),
                label("STORE", 3.0, 5.0),
                label("16", 7.0, 6.0),
                label("Store", 7.0, 5.0),
            ],
            ..Plan::default()
        };
        let room = &find(&plan, &Settings::new(1.0)).rooms[0];
        assert_eq!(room.number, "16");
        // Rows read right to left.
        assert_eq!(room.name, "Store STORE");
        // Two numbers still show two rooms run together.
        let mut two = plan.clone();
        two.labels[2].text = "17".into();
        let room = &find(&two, &Settings::new(1.0)).rooms[0];
        assert_eq!((room.number.as_str(), room.name.as_str()), ("17 + 16", "Store + STORE"));
        // Side by side, a name over two lines stays whole: the rows hold
        // "16 16", "MASTER Master bedroom" and "BED ROOM".
        let beside = Plan {
            labels: vec![
                label("16", 3.0, 6.0),
                label("MASTER", 3.0, 5.55),
                label("BED ROOM", 3.0, 5.1),
                label("16", 1.0, 6.0),
                label("Master bedroom", 1.0, 5.55),
            ],
            ..plan.clone()
        };
        let room = &find(&beside, &Settings::new(1.0)).rooms[0];
        assert_eq!((room.number.as_str(), room.name.as_str()), ("16", "MASTER BED ROOM Master bedroom"));
    }

    #[test]
    fn two_room_numbers_in_one_space_are_a_spot_to_check() {
        let plan = Plan {
            lines: rect(0.0, 0.0, 10.0, 4.0),
            labels: vec![label("G-16", 2.0, 2.0), label("G-18", 8.0, 2.0)],
            ..Plan::default()
        };
        let found = find(&plan, &Settings::new(1.0));
        assert_eq!(found.rooms[0].number, "G-18 + G-16");
        assert_eq!(found.doubts, [Doubt { kind: DoubtKind::Shared, at: [[8.0, 2.0], [2.0, 2.0]] }]);
        // A number written twice is one room tagged twice: nothing to check.
        let twice = Plan { labels: vec![label("G-16", 2.0, 2.0), label("G-16", 8.0, 2.0)], ..plan.clone() };
        assert!(find(&twice, &Settings::new(1.0)).doubts.is_empty());
        // The engineer's line between them makes two rooms, and clears it.
        let split = Plan { splits: vec![[[5.0, -1.0], [5.0, 5.0]]], ..plan };
        let found = find(&split, &Settings::new(1.0));
        assert_eq!((found.rooms.len(), found.doubts.len()), (2, 0), "{:?}", found.doubts);
    }

    #[test]
    fn a_balcony_and_a_room_in_one_space_are_a_spot_to_check() {
        let plan = Plan {
            lines: rect(0.0, 0.0, 10.0, 4.0),
            labels: vec![label("BED ROOM", 2.0, 2.0), label("BALCONY", 8.0, 2.0)],
            ..Plan::default()
        };
        let found = find(&plan, &Settings::new(1.0));
        assert_eq!(found.doubts, [Doubt { kind: DoubtKind::Shared, at: [[8.0, 2.0], [2.0, 2.0]] }]);
        // A roof named twice, or a room alone: nothing to check.
        for names in [["ROOF", "ROOF"], ["BED ROOM", "F.F.L +4.95"]] {
            let one = Plan { labels: vec![label(names[0], 2.0, 2.0), label(names[1], 8.0, 2.0)], ..plan.clone() };
            assert!(find(&one, &Settings::new(1.0)).doubts.is_empty(), "{names:?}");
        }
    }

    #[test]
    fn a_number_on_a_row_with_words_is_part_of_the_name() {
        // "غرفة 1" over the number in its box, the tag drawn twice.
        let tag = [label("1", 6.0, 6.05), label("غرفة", 4.5, 6.0), label("23", 5.0, 4.5)];
        let plan = Plan {
            lines: rect(0.0, 0.0, 10.0, 10.0),
            labels: tag.iter().chain(&tag).cloned().collect(),
            ..Plan::default()
        };
        let room = &find(&plan, &Settings::new(1.0)).rooms[0];
        assert_eq!((room.number.as_str(), room.name.as_str()), ("23", "1 غرفة"));
        // With no number on a row of its own, the bare one is the number.
        let plan = Plan { labels: tag[..2].to_vec(), ..plan };
        let room = &find(&plan, &Settings::new(1.0)).rooms[0];
        assert_eq!((room.number.as_str(), room.name.as_str()), ("1", "غرفة"));
        // But not with words either side of it: "قاعة - 560 مقعد", a capacity
        // inside the name, read right to left.
        let words = [("قاعة", 7.0), ("-", 6.2), ("560", 5.6), ("مقعد", 4.8)];
        let plan = Plan { labels: words.iter().map(|&(t, x)| label(t, x, 6.0)).collect(), ..plan };
        let room = &find(&plan, &Settings::new(1.0)).rooms[0];
        assert_eq!((room.number.as_str(), room.name.as_str()), ("", "قاعة - 560 مقعد"));
    }

    #[test]
    fn spaces_without_tags_are_listed_but_not_slivers() {
        let mut lines = rect(0.0, 0.0, 4.0, 4.0);
        // A 5 cm cavity inside a wall.
        lines.extend(rect(10.0, 0.0, 10.05, 4.0));
        let found = find(&Plan { lines, labels: vec![], ..Plan::default() }, &Settings::new(1.0));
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

    /// A 10 × 6 m room at `at`, turned by `turn` radians, with a round column
    /// of radius `r` on its south wall: drawn as 36 chords from 0°, as
    /// circles are read, its centre `off` above the wall's face, which runs
    /// into it from both sides and stops at the circle. Under the wall, its
    /// other face.
    fn column_room(at: [f64; 2], r: f64, off: f64, turn: f64) -> Plan {
        let ring = column_ring(r, off);
        let mut lines: Vec<[[f64; 2]; 2]> = (0..36).map(|k| [ring[k], ring[(k + 1) % 36]]).collect();
        let x = (r * r - off * off).max(0.0).sqrt();
        lines.extend([
            [[-5.0, 0.0], [-x, 0.0]],
            [[x, 0.0], [5.0, 0.0]],
            [[5.0, 0.0], [5.0, 6.0]],
            [[5.0, 6.0], [-5.0, 6.0]],
            [[-5.0, 6.0], [-5.0, 0.0]],
            [[-5.0, -0.385], [5.0, -0.385]],
            [[-5.0, 0.0], [-5.0, -0.385]],
            [[5.0, 0.0], [5.0, -0.385]],
        ]);
        let (c, s) = (turn.cos(), turn.sin());
        let place = |p: [f64; 2]| [at[0] + c * p[0] - s * p[1], at[1] + s * p[0] + c * p[1]];
        let tag = place([0.0, 3.0]);
        Plan {
            lines: lines.iter().map(|[a, b]| [place(*a), place(*b)]).collect(),
            labels: vec![label("G-1", tag[0], tag[1])],
            ..Plan::default()
        }
    }

    fn column_ring(r: f64, off: f64) -> Vec<[f64; 2]> {
        (0..36)
            .map(|k| {
                let a = (k as f64 * 10.0).to_radians();
                [r * a.cos(), off + r * a.sin()]
            })
            .collect()
    }

    /// The perimeter of a [`column_room`] with the column cut round: 32 m,
    /// less the wall's face across the column, plus the chords above it.
    fn cut_round(r: f64, off: f64) -> f64 {
        let ring = column_ring(r, off);
        let (mut above, mut across) = (0.0, Vec::new());
        for k in 0..36 {
            let (p, q) = (ring[k], ring[(k + 1) % 36]);
            if p[1] >= 0.0 && q[1] >= 0.0 {
                above += dist(p, q);
            } else if p[1] >= 0.0 || q[1] >= 0.0 {
                let t = p[1] / (p[1] - q[1]);
                across.push(p[0] + t * (q[0] - p[0]));
                above += dist(p, q) * if p[1] >= 0.0 { t } else { 1.0 - t };
            }
        }
        assert_eq!(across.len(), 2);
        32.0 - (across[0] - across[1]).abs() + above
    }

    #[test]
    fn a_wall_running_into_a_column_measures_the_same_in_any_view() {
        let s = Settings::new(1.0);
        let measure = |plan: &Plan| {
            let found = find(plan, &s);
            (found.rooms[0].area_m2, found.rooms[0].perimeter_m)
        };
        // 32 m round the room, less the column's width, plus its upper 18 chords.
        let at = [512_345.67, -287_654.32];
        let (area, perimeter) = measure(&column_room(at, 0.38, 0.0, 0.0));
        let chords = 18.0 * 2.0 * 0.38 * 5f64.to_radians().sin();
        assert!((perimeter - (32.0 - 0.76 + chords)).abs() < 1e-5, "{perimeter}");
        assert!((perimeter - cut_round(0.38, 0.0)).abs() < 1e-5, "{perimeter}");
        let half_column = 18.0 * 0.5 * 0.38 * 0.38 * 10f64.to_radians().sin();
        assert!((area - (60.0 - half_column)).abs() < 1e-5, "{area}");

        // Lines elsewhere in view change nothing: the room is measured on
        // the same grid whatever else there is. (Only floats' last digits:
        // the plan's first point is where local coordinates start.)
        let mut wider = column_room(at, 0.38, 0.0, 0.0);
        wider.lines.push([[at[0] + 50.0, at[1] + 50.0], [at[0] + 53.7, at[1] + 51.3]]);
        wider.lines.insert(0, [[at[0] - 61.3, at[1] + 7.9], [at[0] - 60.0, at[1] - 4.4]]);
        let (a, p) = measure(&wider);
        assert!((a - area).abs() < 1e-9 && (p - perimeter).abs() < 1e-9, "{a} {p}");

        // A copy of the floor beside it measures the same, in one view.
        let mut two = column_room(at, 0.38, 0.0, 0.0);
        let copy = column_room([at[0] + 85.0, at[1]], 0.38, 0.0, 0.0);
        two.lines.extend(copy.lines);
        two.labels.extend(copy.labels);
        let found = find(&two, &s);
        assert_eq!(found.rooms.len(), 2);
        let (r0, r1) = (&found.rooms[0], &found.rooms[1]);
        assert!(
            (r0.perimeter_m - r1.perimeter_m).abs() < 1e-9 && (r0.area_m2 - r1.area_m2).abs() < 1e-9,
            "{r0:?} {r1:?}"
        );
        assert!((r0.perimeter_m - perimeter).abs() < 1e-9, "{}", r0.perimeter_m);
    }

    #[test]
    fn no_spike_is_left_where_a_wall_meets_a_column() {
        // Where the wall's face meets a column, growing and shrinking the
        // room can leave a spike of no width as long as the fill: 0.6 m more
        // wall, or twice that, in one place and not 40 µm along.
        let s = Settings::new(1.0);
        let columns = [
            (0.49692801320643315, -0.016123689105231345, 4.713186762204251, [512508.8477019056, -288045.1031302507]),
            (0.39602833457335096, -0.00019973793596557156, 1.6324596096540305, [512032.8729978628, -288040.1516700528]),
            (0.37420816386815176, -0.014247318855193553, 6.2811045106747025, [512385.14534376597, -288042.5382268097]),
        ];
        let along = [
            [-1.6687548290924383e-5, 6.750796221436495e-6],
            [6.773310658869659e-9, -4.443237743313273e-5],
            [-1.268390478569711e-5, 2.947515565423248e-5],
        ];
        for ((r, off, turn, at), d) in columns.into_iter().zip(along) {
            for at in [at, [at[0] + d[0], at[1] + d[1]]] {
                let p = find(&column_room(at, r, off, turn), &s).rooms[0].perimeter_m;
                assert!((p - cut_round(r, off)).abs() < 1e-4, "r {r}: {p}, not {}", cut_round(r, off));
            }
        }
    }

    #[test]
    fn a_column_nearly_as_wide_as_the_fill_draws_no_spike_into_the_room() {
        // Growing the room round a column a little narrower than the fill
        // leaves a notch of 10° under it; mitred back to its point, shrinking
        // drew a spike 3 m up into the room, 5.7 m more wall. The column is
        // filled over, cut round, or something between.
        let (r, off, turn) = (0.275795990161611, -0.003388611577959305, 5.620404625474602);
        let at = [511976.9758382121, -287218.9516113989];
        let p = find(&column_room(at, r, off, turn), &Settings::new(1.0)).rooms[0].perimeter_m;
        assert!(p > 32.0 - 1e-6 && p < cut_round(r, off) + 1e-3, "{p}");
    }

    #[test]
    fn a_line_drawn_into_a_room_without_dividing_it_leaves_its_outline_as_it_was() {
        // A room 10 × 6 m far from the drawing's origin, and a line the
        // engineer drew from a wall 4 m into it. No corner is left where the
        // line met the wall.
        let at = [512_345.678, -287_654.321];
        let mv = |[x, y]: [f64; 2]| [at[0] + x, at[1] + y];
        let lines = rect(0.0, 0.0, 10.0, 6.0).into_iter().map(|[a, b]| [mv(a), mv(b)]).collect();
        let splits = vec![[mv([0.0, 3.0]), mv([4.0, 3.7])]];
        let plan = Plan { lines, labels: vec![label("G-1", at[0] + 7.0, at[1] + 4.5)], splits, ..Plan::default() };
        let found = find(&plan, &Settings::new(1.0));
        assert_eq!(found.rooms.len(), 1);
        let room = &found.rooms[0];
        assert!((room.area_m2 - 60.0).abs() < 1e-6 && (room.perimeter_m - 32.0).abs() < 1e-6, "{room:?}");
        assert_eq!(room.outline.iter().map(|c| c.len()).sum::<usize>(), 4, "{:?}", room.outline);
    }

    #[test]
    fn a_plan_far_from_the_drawings_origin_is_measured() {
        // Northings in the southern half of the UTM grid run up to 10,000 km.
        let at = [712_345.678, 9_314_567.891];
        let mv = |[x, y]: [f64; 2]| [at[0] + x, at[1] + y];
        let lines = rect(0.0, 0.0, 10.0, 6.0).into_iter().map(|[a, b]| [mv(a), mv(b)]).collect();
        let plan = Plan { lines, labels: vec![label("G-1", at[0] + 5.0, at[1] + 3.0)], ..Plan::default() };
        let found = find(&plan, &Settings::new(1.0));
        assert_eq!(found.rooms.len(), 1, "{found:?}");
        let room = &found.rooms[0];
        assert!((room.area_m2 - 60.0).abs() < 1e-6 && (room.perimeter_m - 32.0).abs() < 1e-6, "{room:?}");
    }

    #[test]
    fn a_pilaster_as_thick_as_the_fill_is_filled_however_it_is_drawn() {
        // 0.6 m is a common module and the fill's limit. A pilaster that
        // thick, turned or moved, came out filled or cut round as its
        // corners fell on the lattice. Ten micrometres over, it is still
        // filled; a millimetre over, cut round.
        let place = |turn: f64, at: [f64; 2]| {
            let (s, c) = turn.to_radians().sin_cos();
            move |[x, y]: [f64; 2]| [at[0] + x * c - y * s, at[1] + x * s + y * c]
        };
        // Exactly the module, then just over, turned and moved: 40
        // placements, about half of which cut it round before.
        let placements: Vec<(f64, [f64; 2])> = (0..40)
            .map(|k| (k as f64 * 0.9137, [k as f64 * 13.000_000_37, -(k as f64) * 7.123_456_789]))
            .chain([(-17.0, [712_345.678, 9_314_567.891])])
            .collect();
        let mut wrong = Vec::new();
        for (thick, filled) in [(0.6, true), (0.600_01, true), (0.601, false)] {
            for &(turn, at) in &placements {
                let mv = place(turn, at);
                let mut lines = rect(0.0, 0.0, 6.0, 4.0);
                // Standing 0.3 m in from the bottom wall.
                lines.extend([
                    [[2.0, 0.0], [2.0, 0.3]],
                    [[2.0, 0.3], [2.0 + thick, 0.3]],
                    [[2.0 + thick, 0.3], [2.0 + thick, 0.0]],
                ]);
                let lines = lines.into_iter().map(|[a, b]| [mv(a), mv(b)]).collect();
                let tag = mv([4.0, 2.0]);
                let plan = Plan { lines, labels: vec![label("G-1", tag[0], tag[1])], ..Plan::default() };
                let found = find(&plan, &Settings::new(1.0));
                let (area, walls) = if filled { (24.0, 20.0) } else { (24.0 - thick * 0.3, 20.6) };
                match found.rooms.first() {
                    Some(r) if (r.area_m2 - area).abs() < 1e-4 && (r.perimeter_m - walls).abs() < 1e-4 => {}
                    r => wrong.push(format!("{thick} m turned {turn}°: {:?}", r.map(|r| (r.area_m2, r.perimeter_m)))),
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }
}
