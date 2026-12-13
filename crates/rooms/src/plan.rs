//! What rooms are found from: the wall lines and room tags in part of a drawing.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use etk_drawing::{Drawing, Rect, Seg, flags, to_drawing};

/// Lines and tags in drawing units.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub lines: Vec<[[f64; 2]; 2]>,
    pub labels: Vec<Label>,
    /// Tags written away from their room, each with the point in the room
    /// that its leader points to ([`Plan::tag_at`]).
    pub leads: Vec<(usize, [f64; 2])>,
    /// Lines the engineer drew across spaces ([`crate::boq::Setup`]): they
    /// divide spaces like walls do, but are never walls themselves.
    pub splits: Vec<[[f64; 2]; 2]>,
    /// Room boundaries drawn in the drawing where no wall stands, on a
    /// layer of area boundaries ([`is_area_line_layer`]). They divide as
    /// [`Plan::splits`] do, except where they would only shave a room: one
    /// can run along a wall's face, or a step in front of a niche.
    pub area_lines: Vec<[[f64; 2]; 2]>,
    /// Outlines the engineer drew, closed: each is one space, whatever lines
    /// run inside it. Where a drawn line runs along one, that is a wall.
    pub zones: Vec<Vec<[f64; 2]>>,
    /// The door swings drawn: where one hangs in the walls, that is an
    /// opening, and its jambs are not a wall's face ([`crate::openings`]).
    pub swings: Vec<Swing>,
    /// Room names written on another layer than the tags' (indexes into
    /// `labels`): each names the space it is in only if no tag does
    /// ([`names_elsewhere`]).
    pub elsewhere: Vec<usize>,
    /// Lines on layers of hidden and overhead lines ([`is_header_layer`]):
    /// drawn along a wall's faces across an opening, they mark its header
    /// ([`crate::openings::headed`]).
    pub headers: Vec<[[f64; 2]; 2]>,
    /// Single straight lines on layer "0", the default one: the short ones
    /// that join walls' ends are walls' lines left there
    /// ([`crate::openings::walls_on_zero`]).
    pub loose: Vec<[[f64; 2]; 2]>,
}

impl Plan {
    /// Where tag `i` names a room: at the dot its leader points to, else
    /// where it is written.
    pub fn tag_at(&self, i: usize) -> [f64; 2] {
        self.leads.iter().find(|(j, _)| *j == i).map_or(self.labels[i].at, |&(_, p)| p)
    }
}

/// The swing of a door's leaf as drawn: part of a circle about the hinge.
#[derive(Clone, Debug, PartialEq)]
pub struct Swing {
    pub hinge: [f64; 2],
    /// Where the arc starts and ends: the leaf's edge when the door stands
    /// open, and where it shuts.
    pub ends: [[f64; 2]; 2],
    /// The end the leaf is drawn at, when a line runs to it from the hinge
    /// and none runs to the other.
    pub leaf: Option<usize>,
}

/// A line of a room tag: the middle of where it is written, and how tall.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub text: String,
    pub at: [f64; 2],
    pub height: f64,
}

/// Walls, columns, windows and glazing bound rooms; their hatches, tags and
/// dimensions don't, nor do elevations or hidden lines.
pub fn is_boundary_layer(name: &str) -> bool {
    let n = name.to_uppercase();
    // Anywhere in the name.
    const BOUNDS: [&str; 10] = ["WALL", "GLAZ", "CURT", "COLS", "COLUMN", "PARTITION", "جدار", "حائط", "عمود", "اعمدة"];
    // Whole words only: "COL" but not "COLOR", "WIN" but not "WIND".
    const WORDS: [&str; 11] =
        ["COL", "COLOUMNS", "WIN", "WINDOW", "WINDOWS", "GLASS", "شباك", "شبابيك", "نافذة", "نوافذ", "زجاج"];
    const NOT: [&str; 9] = ["PATT", "HATCH", "IDEN", "TEXT", "DIM", "SYMB", "NOTE", "HIDDEN", "TITLE"];
    // "FILL" but not "INFILL", "ELEV" but not "ELEVATOR".
    const NOT_WORDS: [&str; 6] = ["NO", "TAG", "FILL", "ELEV", "ELEVATION", "ELEVATIONS"];
    // All of it is read in the layer's own part: a file named "VILLA NO 5",
    // "RESIDENTIAL" or "WINDOWS & DOORS" says nothing about its layers.
    let own = own_layer_name(&n);
    let has_word = |list: &[&str]| own.split(|c: char| !c.is_alphanumeric()).any(|w| list.contains(&w));
    (BOUNDS.iter().any(|w| own.contains(w)) || has_word(&WORDS))
        && !NOT.iter().any(|w| own.contains(w))
        && !has_word(&NOT_WORDS)
}

/// A layer's own name. Binding an xref names its layers "<file>$0$<layer>",
/// or "$1$", "$2$"… where that name is in use, and binding a drawing that
/// holds bound layers nests them; the part after the last marker is the
/// layer's.
pub fn own_layer_name(name: &str) -> &str {
    let b = name.as_bytes();
    let mut own = 0;
    for (i, &c) in b.iter().enumerate() {
        // A "$" closing a marker: "$", one or more digits, "$".
        if c == b'$' && i >= 2 && b[i - 1].is_ascii_digit() {
            let digits = b[..i].iter().rev().take_while(|d| d.is_ascii_digit()).count();
            if i > digits && b[i - 1 - digits] == b'$' {
                own = i + 1;
            }
        }
    }
    &name[own..]
}

/// Room tags: names and numbers on an area or room layer.
/// Whether lines on layer `name` are room boundaries drawn where no wall
/// stands: a layer named for areas ("A-AREA", "A-AREA-BNDY"), not for their
/// tags, texts or patterns.
pub fn is_area_line_layer(name: &str) -> bool {
    const NOT: [&str; 13] =
        ["IDEN", "TEXT", "NOTE", "PATT", "HATCH", "HTCH", "TAG", "TAGS", "NAME", "NUMB", "DIM", "DIMS", "TITLE"];
    let n = name.to_uppercase();
    let words: Vec<&str> = own_layer_name(&n).split(|c: char| !c.is_alphanumeric()).collect();
    words.contains(&"AREA") && !words.iter().any(|w| NOT.contains(w))
}

/// Whether lines on layer `name` are hidden or overhead lines ("hidden",
/// "A-DETL-HDLN", "A-OVHD"): what stands above the cut, a door's header
/// among them. Or a layer named just "Hatch": some offices draw a doorway's
/// header lines there (D23, D08), with the floor patterns. Its patterns
/// bound nothing; its lines are read only as headers, which a wall's two
/// faces must both carry ([`crate::openings::headed`]). Layers merely
/// holding the word ("A-HATCH", "Wall Hatch") hold hatching drawn as lines.
pub fn is_header_layer(name: &str) -> bool {
    let n = name.to_uppercase();
    ["HIDDEN", "HDLN", "OVHD", "OVERHEAD", "LINTEL", "HEADER"].iter().any(|w| n.contains(w))
        || own_layer_name(&n).trim() == "HATCH"
}

pub fn is_tag_layer(name: &str) -> bool {
    let n = name.to_uppercase();
    ["AREA", "ROOM", "SPACE", "غرف"].iter().any(|w| n.contains(w)) && !n.contains("PATT")
}

/// The boundary lines and room tags of `d` inside `area`, by layer name
/// ([`is_boundary_layer`], [`is_tag_layer`]). Hidden layers count too: rooms
/// don't change when a layer is switched off.
pub fn plan(d: &Drawing, area: Rect) -> Plan {
    let tag: Vec<bool> = d.layers.iter().map(|l| is_tag_layer(&l.name)).collect();
    let labels: Vec<Label> =
        texts_in(d, area).filter(|(i, _)| tag[d.texts.layer[*i] as usize]).map(|(_, l)| l).collect();
    let layers: Vec<usize> = (0..d.layers.len()).filter(|&l| tag[l]).collect();
    let leads = leaders(d, area, &layers, &labels);
    let swings = swings_in(d, area);
    Plan {
        headers: headers_in(d, area),
        lines: clear_of_doors(lines_in(d, area), &swings),
        labels,
        leads,
        swings,
        area_lines: area_lines(d, area),
        loose: loose_in(d, area),
        ..Plan::default()
    }
}

/// The single straight lines on layer "0" reaching into `area`
/// ([`Plan::loose`]). A polyline's pieces are left: an outline drawn on the
/// default layer (a take-off's) runs from corner to corner of the walls.
fn loose_in(d: &Drawing, area: Rect) -> Vec<[[f64; 2]; 2]> {
    let zero: Vec<bool> = d.layers.iter().map(|l| own_layer_name(&l.name) == "0").collect();
    let s = &d.strokes;
    (0..s.len())
        .filter(|&i| zero[s.layer[i] as usize] && s.flags[i] & (BOUNDS_NOTHING | flags::CLOSED) == 0)
        .filter_map(|i| match (s.points(i), s.segs(i)) {
            (&[a, b], [] | [Seg::Line { .. }]) => {
                let mut r = Rect::EMPTY;
                r.include(a);
                r.include(b);
                r.intersects(&area).then_some([a, b])
            }
            _ => None,
        })
        .collect()
}

/// The lines on layers of area boundaries ([`is_area_line_layer`]) reaching
/// into `area`, a dashed line's dashes joined back into one line: a
/// linetype comes as a stroke for each dash. Pieces of one straight line
/// join across a gap up to twice the shorter of them, as dashes are spaced.
fn area_lines(d: &Drawing, area: Rect) -> Vec<[[f64; 2]; 2]> {
    let on: Vec<bool> = d.layers.iter().map(|l| is_area_line_layer(&l.name)).collect();
    let s = &d.strokes;
    // Each piece as its direction (to a hundredth of a degree), its offset
    // from the origin across that direction, and where it starts and ends
    // along it.
    let mut pieces: Vec<(i64, [f64; 2], f64, f64, f64)> = Vec::new();
    for i in 0..s.len() {
        if !on[s.layer[i] as usize] || s.flags[i] & BOUNDS_NOTHING != 0 {
            continue;
        }
        let pts = s.points(i);
        let mut b = Rect::EMPTY;
        pts.iter().for_each(|&p| b.include(p));
        if b.is_empty() || !b.intersects(&area) {
            continue;
        }
        for w in pts.windows(2) {
            let (a, c) = (w[0], w[1]);
            let len = (c[0] - a[0]).hypot(c[1] - a[1]);
            if len == 0.0 {
                continue;
            }
            let mut u = [(c[0] - a[0]) / len, (c[1] - a[1]) / len];
            if u[0] < 0.0 || (u[0] == 0.0 && u[1] < 0.0) {
                u = [-u[0], -u[1]];
            }
            let along = |p: [f64; 2]| u[0] * p[0] + u[1] * p[1];
            let angle = (u[1].atan2(u[0]).to_degrees() * 100.0).round() as i64;
            pieces.push((angle, u, u[0] * a[1] - u[1] * a[0], along(a).min(along(c)), along(a).max(along(c))));
        }
    }
    pieces.sort_by(|p, q| p.0.cmp(&q.0).then(p.2.total_cmp(&q.2)));
    let mut out = Vec::new();
    let mut k = 0;
    while k < pieces.len() {
        // One straight line: the same direction, and offsets apart by
        // less than a hundredth of a piece.
        let mut j = k + 1;
        while j < pieces.len()
            && pieces[j].0 == pieces[k].0
            && pieces[j].2 - pieces[j - 1].2
                <= 0.01 * (pieces[j].4 - pieces[j].3).min(pieces[j - 1].4 - pieces[j - 1].3)
        {
            j += 1;
        }
        let mut line: Vec<(f64, f64)> = pieces[k..j].iter().map(|p| (p.3, p.4)).collect();
        line.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (u, off) = (pieces[k].1, pieces[k].2);
        let at = |t: f64| [u[0] * t - u[1] * off, u[1] * t + u[0] * off];
        let (mut from, mut to, mut last) = (line[0].0, line[0].1, line[0].1 - line[0].0);
        for &(a, b) in &line[1..] {
            if a - to <= 2.0 * last.min(b - a) {
                to = to.max(b);
            } else {
                out.push([at(from), at(to)]);
                from = a;
                to = b;
            }
            last = b - a;
        }
        out.push([at(from), at(to)]);
        k = j;
    }
    out
}

/// Tags drawn away from their room, where there is no space for them, with
/// a line on their own layer from the tag to a dot in the room they name
/// (D02's G-9, G-12, G-31 and G-32). Such a tag names the room the dot is in:
/// each of its lines, the ones written beside each other, with the dot. The
/// texts stay where they are, so they read as before. A dot is a filled patch
/// on the tags' layer, about round and no wider than their tallest text; the
/// line runs from near a text's box (within one and a half times its height:
/// the box drawn round a number) to the dot, two text heights or more.
fn leaders(d: &Drawing, area: Rect, layers: &[usize], labels: &[Label]) -> Vec<(usize, [f64; 2])> {
    let mut leads = Vec::new();
    let tall = labels.iter().map(|l| l.height).fold(0.0, f64::max);
    if tall <= 0.0 || layers.is_empty() {
        return leads;
    }
    let on = |l: u16| layers.contains(&usize::from(l));
    let inside = |p: [f64; 2]| p[0] >= area.min[0] && p[0] <= area.max[0] && p[1] >= area.min[1] && p[1] <= area.max[1];
    let f = &d.fills;
    let dots: Vec<([f64; 2], f64)> = (0..f.layer.len())
        .filter(|&i| on(f.layer[i]))
        .filter_map(|i| {
            let mut r = Rect::EMPTY;
            for &p in &f.tris[f.tri_off[i] as usize..f.tri_off[i + 1] as usize] {
                r.include(p);
            }
            let (w, h) = (r.max[0] - r.min[0], r.max[1] - r.min[1]);
            let round = w > 0.0 && h > 0.0 && w.max(h) <= tall && w.max(h) <= 2.0 * w.min(h);
            (round && inside(r.center())).then(|| (r.center(), w.max(h) / 2.0))
        })
        .collect();
    if dots.is_empty() {
        return leads;
    }
    let dist = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
    // How far `p` stands outside a text's box, its width guessed as in `beside`.
    let off_box = |l: &Label, p: [f64; 2]| {
        let half_width = 0.4 * l.height * l.text.trim().chars().count() as f64;
        let dx = ((p[0] - l.at[0]).abs() - half_width).max(0.0);
        let dy = ((p[1] - l.at[1]).abs() - l.height / 2.0).max(0.0);
        dx.hypot(dy)
    };
    let s = &d.strokes;
    let mut pointed: Vec<(usize, [f64; 2])> = Vec::new();
    for i in 0..s.len() {
        if !on(s.layer[i]) || s.flags[i] & BOUNDS_NOTHING != 0 {
            continue;
        }
        let pts = &s.points[s.pt_off[i] as usize..s.pt_off[i + 1] as usize];
        if !(2..=4).contains(&pts.len()) {
            continue;
        }
        let (a, b) = (pts[0], pts[pts.len() - 1]);
        for (start, end) in [(a, b), (b, a)] {
            let Some(&(dot, _)) = dots.iter().find(|(c, r)| dist(end, *c) <= 1.5 * r) else { continue };
            let nearest = (0..labels.len())
                .filter(|&j| off_box(&labels[j], start) <= 1.5 * labels[j].height)
                .min_by(|&x, &y| off_box(&labels[x], start).total_cmp(&off_box(&labels[y], start)));
            if let Some(j) = nearest
                && dist(start, end) >= 2.0 * labels[j].height
            {
                pointed.push((j, dot));
            }
        }
    }
    let mut led = vec![false; labels.len()];
    for (j, dot) in pointed {
        if led[j] {
            continue;
        }
        // The tag's lines: those written beside each other, from line `j` on.
        let mut group = vec![j];
        let mut k = 0;
        while k < group.len() && group.len() < 6 {
            let g = group[k];
            for m in 0..labels.len() {
                if !led[m] && !group.contains(&m) && beside(&labels[g], &labels[m]) {
                    group.push(m);
                }
            }
            k += 1;
        }
        for &m in &group {
            leads.push((m, dot));
            led[m] = true;
        }
    }
    leads
}

/// The boundary lines of `d` reaching into `area`.
fn lines_in(d: &Drawing, area: Rect) -> Vec<[[f64; 2]; 2]> {
    let bound: Vec<bool> = d.layers.iter().map(|l| is_boundary_layer(&l.name)).collect();
    without_strays(lines_on(d, area, &bound))
}

/// `lines` without the construction lines left on a wall layer (D08: one
/// line corner to corner across a whole sheet, cutting rooms). Such a line
/// is long, a tenth of everything in view across or more; it runs straight
/// through six lines or more, past their ends; and no other line runs
/// beside it, as a wall's other face or any wall in line with it would.
/// A curtain wall's glass line is crossed by its mullions, but its other
/// face runs beside it.
fn without_strays(mut lines: Vec<[[f64; 2]; 2]>) -> Vec<[[f64; 2]; 2]> {
    let mut b = Rect::EMPTY;
    lines.iter().flatten().for_each(|&p| b.include(p));
    if lines.len() < 8 || b.is_empty() {
        return lines;
    }
    let size = crate::dist(b.min, b.max);
    let cross = |a: [f64; 2], b: [f64; 2]| a[0] * b[1] - a[1] * b[0];
    let stray = |i: usize| {
        let [a, e] = lines[i];
        let len = crate::dist(a, e);
        if len < 0.1 * size {
            return false;
        }
        let u = [(e[0] - a[0]) / len, (e[1] - a[1]) / len];
        let mut through = 0;
        for (j, &[c, f]) in lines.iter().enumerate() {
            let v = [f[0] - c[0], f[1] - c[1]];
            let l = v[0].hypot(v[1]);
            if j == i || l <= 0.0 {
                continue;
            }
            let den = cross(u, v);
            // Parallel, to a fifth of a degree: beside it, if not short.
            if den.abs() <= 0.0035 * l {
                if l >= 0.02 * len {
                    return false;
                }
                continue;
            }
            let ac = [c[0] - a[0], c[1] - a[1]];
            let (t, s) = (cross(ac, v) / den, cross(ac, u) / den);
            if t > 0.001 * len && t < 0.999 * len && s > 0.02 && s < 0.98 {
                through += 1;
            }
        }
        through >= 6
    };
    let strays: Vec<usize> = (0..lines.len()).filter(|&i| stray(i)).collect();
    for i in strays.into_iter().rev() {
        lines.swap_remove(i);
    }
    lines
}

/// The lines on layers of hidden and overhead lines reaching into `area`.
fn headers_in(d: &Drawing, area: Rect) -> Vec<[[f64; 2]; 2]> {
    let on: Vec<bool> = d.layers.iter().map(|l| is_header_layer(&l.name) && !is_boundary_layer(&l.name)).collect();
    lines_on(d, area, &on)
}

/// The lines of `d` on the layers `bound` marks, reaching into `area`.
fn lines_on(d: &Drawing, area: Rect, bound: &[bool]) -> Vec<[[f64; 2]; 2]> {
    let mut lines = Vec::new();
    let s = &d.strokes;
    for i in 0..s.len() {
        // Not a hatch's pattern: columns are often hatched on their own
        // layer, and two of them a room apart have lines of one pattern in
        // line with each other, which read as a wall's face with an opening.
        if !bound[s.layer[i] as usize] || s.flags[i] & BOUNDS_NOTHING != 0 {
            continue;
        }
        let pts = s.points(i);
        // Whole strokes that reach into the area: a wall cut at its edge would leak.
        let mut b = Rect::EMPTY;
        pts.iter().for_each(|&p| b.include(p));
        if b.is_empty() || !b.intersects(&area) {
            continue;
        }
        for w in pts.windows(2) {
            lines.push([w[0], w[1]]);
        }
        if s.flags[i] & flags::CLOSED != 0 && pts.len() > 2 && pts[0] != pts[pts.len() - 1] {
            lines.push([pts[pts.len() - 1], pts[0]]);
        }
    }
    lines
}

/// Strokes that bound nothing whatever their layer: a linetype's dots, a
/// hatch's pattern, a dimension's lines.
const BOUNDS_NOTHING: u8 = flags::DOT | flags::HATCH | flags::DIM;

/// A door's swing turns this far, in degrees: a quarter of the way round, or
/// less where the door is drawn half open.
const SWING_DEG: [f64; 2] = [25.0, 100.0];

/// The door swings of `d` hinged inside `area`, on any layer, hidden or not:
/// doors are drawn on layers named for them, for fittings, or on none in
/// particular. Any arc of a circle that turns like a leaf is listed; which
/// are doors is settled at the walls ([`crate::openings`]).
fn swings_in(d: &Drawing, area: Rect) -> Vec<Swing> {
    let inside = |p: [f64; 2]| p[0] >= area.min[0] && p[0] <= area.max[0] && p[1] >= area.min[1] && p[1] <= area.max[1];
    let s = &d.strokes;
    let bound: Vec<bool> = d.layers.iter().map(|l| is_boundary_layer(&l.name)).collect();
    let mut out = Vec::new();
    for i in 0..s.len() {
        if s.flags[i] & BOUNDS_NOTHING != 0 {
            continue;
        }
        for seg in s.segs(i) {
            let Seg::Arc { c, u, v, start, sweep } = *seg else { continue };
            let (ru, rv) = (u[0].hypot(u[1]), v[0].hypot(v[1]));
            let round = ru > 0.0 && (ru - rv).abs() <= 0.02 * ru && (u[0] * v[0] + u[1] * v[1]).abs() <= 0.02 * ru * rv;
            if !round || !(SWING_DEG[0]..=SWING_DEG[1]).contains(&sweep.abs().to_degrees()) || !inside(c) {
                continue;
            }
            let at = |t: f64| [c[0] + u[0] * t.cos() + v[0] * t.sin(), c[1] + u[1] * t.cos() + v[1] * t.sin()];
            let ends = [at(start), at(start + sweep)];
            out.push(Swing { hinge: c, ends, leaf: leaf_end(d, &bound, c, ends, ru) });
        }
    }
    out
}

/// Which end of a swing its leaf is drawn at: a line runs from beside the
/// hinge to beside that end (a leaf's edge, drawn as a line or a thin box),
/// and none to the other end, where a sill or a frame may be drawn. Lines on
/// the layers that bound rooms (`bound`) are not a leaf: a wall's outline can
/// run on across its door. Unless no other line tells it: some drawings put
/// their doors on a layer of walls (D04 and D22, the windows' layer). Then
/// the leaf is the line to the end that stands free in the room, and the
/// other end, where the door shuts, has a wall's line through it: its jamb.
///
/// A leaf drawn open further than its swing (D08: the leaf square to the
/// wall, the arc stopping two thirds of the way) runs from beside the hinge
/// to the circle a little past one end, in the way the door swings: that
/// end is the leaf's.
fn leaf_end(d: &Drawing, bound: &[bool], hinge: [f64; 2], ends: [[f64; 2]; 2], r: f64) -> Option<usize> {
    let hits = d.strokes_in(Rect { min: [hinge[0] - r, hinge[1] - r], max: [hinge[0] + r, hinge[1] + r] });
    // An arc with this much inside it is not a door's.
    if hits.len() > 4096 {
        return None;
    }
    let s = &d.strokes;
    let near = 0.12 * r;
    let close = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) <= near;
    let mut drawn = [false; 2];
    let mut past = [false; 2];
    let angle = |p: [f64; 2]| (p[1] - hinge[1]).atan2(p[0] - hinge[0]);
    let turn = |a: f64| (a + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
    let sweep = turn(angle(ends[1]) - angle(ends[0]));
    let beyond = |p: [f64; 2], k: usize| {
        let by = turn(angle(p) - angle(ends[k]));
        let way = if k == 1 { sweep.signum() } else { -sweep.signum() };
        (crate::dist(p, hinge) - r).abs() <= near
            && by * way > 0.0
            && by.abs() <= 50f64.to_radians()
            && !close(p, ends[k])
    };
    for i in hits {
        if bound[s.layer[i] as usize] || s.flags[i] & BOUNDS_NOTHING != 0 {
            continue;
        }
        let pts = s.points(i);
        let last = (s.flags[i] & flags::CLOSED != 0 && pts.len() > 2).then(|| [pts[pts.len() - 1], pts[0]]);
        for [a, b] in pts.windows(2).map(|w| [w[0], w[1]]).chain(last) {
            for (k, e) in ends.iter().enumerate() {
                drawn[k] |= (close(a, hinge) && close(b, *e)) || (close(b, hinge) && close(a, *e));
                past[k] |= (close(a, hinge) && beyond(b, k)) || (close(b, hinge) && beyond(a, k));
            }
        }
    }
    match drawn {
        [true, false] => return Some(0),
        [false, true] => return Some(1),
        [true, true] => return None,
        [false, false] => {}
    }
    match past {
        [true, false] => return Some(0),
        [false, true] => return Some(1),
        _ => {}
    }
    let on_circle = |p: [f64; 2]| (crate::dist(p, hinge) - r).abs() <= near;
    let (mut leaf, mut jamb, mut jamb_past) = ([false; 2], [false; 2], [false; 2]);
    // As far as a jamb is looked for: a jamb standing just past the swing,
    // a frame's depth off, starts outside the swing's own square (D03: a
    // door's block 2.4 cm short of the partition it hangs in). Lines found
    // only that far out count for where the door shuts, never against the
    // leaf's end: a wall facing the open leaf a little past it is no jamb.
    let square = Rect { min: [hinge[0] - r, hinge[1] - r], max: [hinge[0] + r, hinge[1] + r] };
    let reach = r + near;
    for i in d.strokes_in(Rect { min: [hinge[0] - reach, hinge[1] - reach], max: [hinge[0] + reach, hinge[1] + reach] })
    {
        if !bound[s.layer[i] as usize] || s.flags[i] & BOUNDS_NOTHING != 0 {
            continue;
        }
        let pts = s.points(i);
        let mut b = Rect::EMPTY;
        pts.iter().for_each(|&p| b.include(p));
        let past = !b.intersects(&square);
        let last = (s.flags[i] & flags::CLOSED != 0 && pts.len() > 2).then(|| [pts[pts.len() - 1], pts[0]]);
        for [a, b] in pts.windows(2).map(|w| [w[0], w[1]]).chain(last) {
            // The swing's own arc, and the short edges of a leaf drawn as a box.
            if (on_circle(a) && on_circle(b)) || crate::dist(a, b) <= near {
                continue;
            }
            for (k, e) in ends.iter().enumerate() {
                if (close(a, hinge) && close(b, *e)) || (close(b, hinge) && close(a, *e)) {
                    leaf[k] = true;
                } else if !close(a, hinge) && !close(b, hinge) && seg_dist(*e, a, b) <= near {
                    if past {
                        jamb_past[k] = true;
                    } else {
                        jamb[k] = true;
                    }
                }
            }
        }
    }
    (0..2).find(|&k| leaf[k] && !leaf[1 - k] && !jamb[k] && (jamb[1 - k] || jamb_past[1 - k]))
}

/// The lines of the doors drawn on layers of walls taken out of `lines`: a
/// door's swing and leaf are not walls, and would close off the floor the
/// door sweeps. For a door with a known leaf: the pieces of its arc, the
/// leaf's edges (from beside the hinge to beside the leaf's end, about as
/// long as the leaf) and the short edge across the leaf's end. Nothing else
/// in the floor it sweeps: a nib of wall beside the hinge stays.
fn clear_of_doors(mut lines: Vec<[[f64; 2]; 2]>, swings: &[Swing]) -> Vec<[[f64; 2]; 2]> {
    let doors: Vec<(&Swing, usize, f64)> =
        swings.iter().filter_map(|s| Some((s, s.leaf?, crate::dist(s.hinge, s.ends[0])))).collect();
    if doors.is_empty() {
        return lines;
    }
    let cross = |a: [f64; 2], b: [f64; 2]| a[0] * b[1] - a[1] * b[0];
    let of_a_door = |[a, b]: [[f64; 2]; 2]| {
        doors.iter().any(|&(s, leaf, r)| {
            let h = s.hinge;
            let near = 0.12 * r;
            let close = |p: [f64; 2], q: [f64; 2]| crate::dist(p, q) <= near;
            // On the arc: as far from the hinge as its ends, and between them,
            // not a hair past: a jamb's end at the door's shutting edge lies on
            // the circle too.
            let on_arc = |p: [f64; 2]| {
                let (u, w, v) = (
                    [s.ends[0][0] - h[0], s.ends[0][1] - h[1]],
                    [s.ends[1][0] - h[0], s.ends[1][1] - h[1]],
                    [p[0] - h[0], p[1] - h[1]],
                );
                let turn = cross(u, w).signum();
                (crate::dist(p, h) - r).abs() <= 0.03 * r
                    && cross(u, v) * turn >= -1e-6 * r * r
                    && cross(v, w) * turn >= -1e-6 * r * r
            };
            let len = crate::dist(a, b);
            let end = s.ends[leaf];
            (on_arc(a) && on_arc(b))
                || (((close(a, h) && close(b, end)) || (close(b, h) && close(a, end)))
                    && (0.8 * r..=1.2 * r).contains(&len))
                || (close(a, end) && close(b, end))
        })
    };
    lines.retain(|&l| !of_a_door(l));
    lines
}

/// How far `p` lies from the segment `a`-`b`.
fn seg_dist(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let len2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if len2 > 0.0 { (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / len2).clamp(0.0, 1.0) } else { 0.0 };
    crate::dist(p, [a[0] + ab[0] * t, a[1] + ab[1] * t])
}

/// The texts of `d` inside `area`, with their index: each read at the middle
/// of what it draws, as tall as that.
fn texts_in(d: &Drawing, area: Rect) -> impl Iterator<Item = (usize, Label)> + '_ {
    let inside =
        move |p: [f64; 2]| p[0] >= area.min[0] && p[0] <= area.max[0] && p[1] >= area.min[1] && p[1] <= area.max[1];
    let t = &d.texts;
    (0..t.len()).filter_map(move |i| {
        if t.text[i].trim().is_empty() {
            return None;
        }
        let mut r = Rect::EMPTY;
        for g in t.glyphs(i) {
            let [x0, y0, x1, y1] = t.outlines[g.outline as usize].bounds.map(f64::from);
            let [ax, ay] = g.at.map(f64::from);
            for p in [[x0, y0], [x1, y0], [x1, y1], [x0, y1]] {
                r.include(to_drawing(&t.xf[i], [p[0] + ax, p[1] + ay]));
            }
        }
        // A text with nothing to draw is read at its insertion point, an em tall.
        let (at, height) = if r.is_empty() {
            let xf = &t.xf[i];
            ([xf[4], xf[5]], xf[2].hypot(xf[3]))
        } else {
            (r.center(), r.height())
        };
        inside(at).then(|| (i, Label { text: t.text[i].to_string(), at, height }))
    })
}

/// Where a plan's room tags were read from (DESIGN §5.2e).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Names {
    /// Layers named for room tags ([`is_tag_layer`]), the one with the most
    /// tags in view first.
    Named(Vec<usize>),
    /// No layer is named for tags; this one names the most rooms
    /// ([`guess_name_layer`]).
    Guessed(usize),
    /// The layer the engineer chose, or `None` when this drawing has no
    /// layer of that name.
    Chosen(Option<usize>),
    /// None of these: the plan has no tags.
    NotFound,
}

/// [`plan`], with the room tags read from the layer named `chosen`, or
/// found: layers named for tags when they name a room ([`is_room_word`]),
/// else the layer [`guess_name_layer`] picks, else layers named for tags
/// anyway. Some drawings keep door and window tags on a layer named like
/// "A-Tags-ROOM", and their room names elsewhere. On a layer not named for
/// tags, only texts that could be tags count ([`could_be_tag`]). With more
/// than `max_lines` boundary lines in view nothing is guessed: guessing
/// measures the rooms, and a caller that won't measure so many shouldn't
/// wait for it.
pub fn plan_named(d: &Drawing, area: Rect, chosen: Option<&str>, max_lines: usize) -> (Plan, Names) {
    let swings = swings_in(d, area);
    let lines = clear_of_doors(lines_in(d, area), &swings);
    let texts: Vec<(usize, Label)> = texts_in(d, area).collect();
    let layer_of = |i: usize| usize::from(d.texts.layer[i]);
    let (labels, names) = match chosen {
        Some(name) => {
            let layer = d.layers.iter().position(|l| l.name == name);
            (layer.map_or_else(Vec::new, |l| labels_on(d, &texts, l)), Names::Chosen(layer))
        }
        None => {
            let mut counts: HashMap<usize, usize> = HashMap::new();
            let tags: Vec<Label> = texts
                .iter()
                .filter(|(i, _)| is_tag_layer(&d.layers[layer_of(*i)].name))
                .inspect(|(i, _)| *counts.entry(layer_of(*i)).or_default() += 1)
                .map(|(_, l)| l.clone())
                .collect();
            let named = |tags: Vec<Label>| {
                let mut counts: Vec<(usize, usize)> = counts.into_iter().collect();
                counts.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
                (tags, Names::Named(counts.into_iter().map(|(l, _)| l).collect()))
            };
            if tags.iter().any(|l| is_room_word(&l.text)) {
                named(tags)
            } else {
                let guess =
                    if lines.len() > max_lines { None } else { pick(&room_word_layers(d, &lines, &texts, None)) };
                match guess {
                    Some(l) => (labels_on(d, &texts, l), Names::Guessed(l)),
                    None if !tags.is_empty() => named(tags),
                    None => (Vec::new(), Names::NotFound),
                }
            }
        }
    };
    let layers = match &names {
        Names::Named(ls) => ls.clone(),
        Names::Guessed(l) | Names::Chosen(Some(l)) => vec![*l],
        Names::Chosen(None) | Names::NotFound => Vec::new(),
    };
    let leads = leaders(d, area, &layers, &labels);
    let mut labels = labels;
    let mut elsewhere = Vec::new();
    if let Names::Named(_) = names {
        let more = names_elsewhere(d, &texts);
        elsewhere = (labels.len()..labels.len() + more.len()).collect();
        labels.extend(more);
    }
    let area_lines = area_lines(d, area);
    let headers = headers_in(d, area);
    let loose = loose_in(d, area);
    (Plan { lines, labels, leads, swings, area_lines, elsewhere, headers, loose, ..Plan::default() }, names)
}

/// Room names on layers not named for tags, read where the tags leave a
/// space unnamed ([`Plan::elsewhere`]): an office can tag the rooms it
/// schedules and write the lobbies' names among its notes. Each text naming
/// a room ([`is_room_word`]) written as a room's title is: at least as large
/// as the tags (and no more than three times), where notes and callouts
/// ("ablution area", pointing at the basins) are smaller. With it, the words
/// written beside it on its layer as large: "بهو المدخل" over "الرئيسي".
/// Sizes are the texts' own, as set in the drawing: the letters' boxes
/// differ from one script to another.
fn names_elsewhere(d: &Drawing, texts: &[(usize, Label)]) -> Vec<Label> {
    let size = |i: usize| d.texts.xf[i][2].hypot(d.texts.xf[i][3]);
    let layer_of = |i: usize| usize::from(d.texts.layer[i]);
    let tag = |i: usize| is_tag_layer(&d.layers[layer_of(i)].name);
    let mut sizes: Vec<f64> =
        texts.iter().filter(|(i, _)| tag(*i)).map(|(i, _)| size(*i)).filter(|&h| h > 0.0).collect();
    if sizes.is_empty() {
        return Vec::new();
    }
    sizes.sort_by(f64::total_cmp);
    let middle = sizes[sizes.len() / 2];
    let words: Vec<&(usize, Label)> =
        texts.iter().filter(|(i, l)| !tag(*i) && letters(&l.text) >= 2 && size(*i) > 0.0).collect();
    let mut take: Vec<bool> = words
        .iter()
        .map(|(i, l)| is_room_word(&l.text) && (0.95 * middle..=3.0 * middle).contains(&size(*i)))
        .collect();
    let alike = |a: usize, b: usize| (0.8 * size(a)..=1.25 * size(a)).contains(&size(b));
    loop {
        let more: Vec<usize> = (0..words.len())
            .filter(|&k| {
                !take[k]
                    && (0..words.len()).any(|j| {
                        let ((a, la), (b, lb)) = (words[j], words[k]);
                        take[j] && layer_of(*a) == layer_of(*b) && alike(*a, *b) && beside(la, lb)
                    })
            })
            .collect();
        if more.is_empty() {
            break;
        }
        more.into_iter().for_each(|k| take[k] = true);
    }
    words.into_iter().zip(take).filter(|(_, t)| *t).map(|((_, l), _)| l.clone()).collect()
}

/// The texts on `layer`. On a layer not named for tags, only those that
/// could be tags ([`could_be_tag`]), and a room number only beside a name:
/// stair steps are numbered on such layers too.
fn labels_on(d: &Drawing, texts: &[(usize, Label)], layer: usize) -> Vec<Label> {
    let on: Vec<&Label> =
        texts.iter().filter(|(i, _)| usize::from(d.texts.layer[*i]) == layer).map(|(_, l)| l).collect();
    if is_tag_layer(&d.layers[layer].name) {
        return on.into_iter().cloned().collect();
    }
    let words: Vec<&Label> = on.iter().copied().filter(|l| letters(&l.text) >= 2).collect();
    on.into_iter()
        .filter(|l| letters(&l.text) >= 2 || (number_like(&l.text) && words.iter().any(|w| beside(w, l))))
        .cloned()
        .collect()
}

fn letters(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphabetic()).count()
}

/// "11", "1-2", "G-01", "G.01": a room number ([`crate::is_room_number`]),
/// or short, with a digit, and only letters, digits and dashes.
fn number_like(text: &str) -> bool {
    let t = text.trim();
    crate::is_room_number(t)
        || (t.chars().count() <= 6
            && t.chars().any(char::is_numeric)
            && t.chars().all(|c| c.is_alphanumeric() || c == '-'))
}

/// Whether `number` is written beside `name`: their boxes no further apart
/// than one and a half lines, each box's width guessed from its length.
pub(crate) fn beside(name: &Label, number: &Label) -> bool {
    let half_width = |l: &Label| 0.4 * l.height * l.text.trim().chars().count() as f64;
    let dx = ((number.at[0] - name.at[0]).abs() - half_width(name) - half_width(number)).max(0.0);
    let dy = ((number.at[1] - name.at[1]).abs() - (name.height + number.height) / 2.0).max(0.0);
    dx.hypot(dy) <= 1.5 * name.height.max(number.height)
}

/// Whether a text on a layer not named for tags could be (a line of) a room
/// tag: it has two letters or more, or it looks like a room number ("11",
/// "1-2", "G-01", "G.01"). Dimensions ("4.00"), levels ("+0.60") and section marks
/// ("A") can't.
pub fn could_be_tag(text: &str) -> bool {
    letters(text) >= 2 || number_like(text)
}

impl Names {
    /// Whether every text read is a tag, as on layers named for tags. On
    /// another layer, titles and notes sit outside the rooms too.
    pub fn all_tags(&self, d: &Drawing) -> bool {
        match self {
            Names::Named(_) | Names::NotFound => true,
            Names::Guessed(_) => false,
            Names::Chosen(layer) => layer.is_some_and(|l| is_tag_layer(&d.layers[l].name)),
        }
    }
}

/// Of the tags outside every enclosed space (`open`, indices into
/// `plan.labels`), those to list as not measured: all of them when the names
/// layer holds only tags ([`Names::all_tags`]); else the texts naming a room
/// ([`is_room_word`]) and every tag past the first `drawn`, which the
/// engineer placed.
pub fn open_to_list(open: &[usize], plan: &Plan, drawn: usize, names: &Names, d: &Drawing) -> Vec<usize> {
    let all = names.all_tags(d);
    open.iter().copied().filter(|&k| all || k >= drawn || is_room_word(&plan.labels[k].text)).collect()
}

/// The layer that most likely holds the room names in `area`, for drawings
/// whose names aren't on a layer named for them ([`is_tag_layer`]): the
/// first of [`name_layers`], if it names at least 3 different rooms and
/// twice as many as any other layer. Door tags and window types sit inside
/// spaces too, but don't name rooms; room words in notes and titles sit
/// outside them.
pub fn guess_name_layer(d: &Drawing, area: Rect) -> Option<usize> {
    let texts: Vec<(usize, Label)> = texts_in(d, area).collect();
    pick(&room_word_layers(d, &lines_in(d, area), &texts, None))
}

/// The layers with texts naming rooms ([`is_room_word`]) inside enclosed
/// spaces in `area`, each with how many different ones, the most first.
/// Spaces are found in `unit_m` metres per drawing unit, or a unit guessed
/// from those texts.
pub fn name_layers(d: &Drawing, area: Rect, unit_m: Option<f64>) -> Vec<(usize, usize)> {
    let texts: Vec<(usize, Label)> = texts_in(d, area).collect();
    room_word_layers(d, &lines_in(d, area), &texts, unit_m)
}

fn room_word_layers(
    d: &Drawing,
    lines: &[[[f64; 2]; 2]],
    texts: &[(usize, Label)],
    unit_m: Option<f64>,
) -> Vec<(usize, usize)> {
    let named: Vec<&(usize, Label)> = texts.iter().filter(|(_, l)| is_room_word(&l.text)).collect();
    if lines.is_empty() || named.is_empty() {
        return Vec::new();
    }
    let p = Plan { lines: lines.to_vec(), labels: named.iter().map(|(_, l)| l.clone()).collect(), ..Plan::default() };
    let found = match unit_m {
        Some(u) => crate::find(&p, &crate::Settings::new(u)),
        None => match crate::guess_unit(&p) {
            Some((_, found)) => found,
            None => return Vec::new(),
        },
    };
    let open: HashSet<usize> = found.open_tags.into_iter().collect();
    let mut words: HashMap<usize, HashSet<&str>> = HashMap::new();
    for (k, (i, l)) in named.iter().enumerate() {
        if !open.contains(&k) {
            words.entry(usize::from(d.texts.layer[*i])).or_default().insert(l.text.trim());
        }
    }
    let mut counts: Vec<(usize, usize)> = words.into_iter().map(|(layer, w)| (layer, w.len())).collect();
    counts.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    counts
}

/// The first layer, if it names at least 3 different rooms and twice as
/// many as the next.
fn pick(counts: &[(usize, usize)]) -> Option<usize> {
    let &(layer, top) = counts.first()?;
    let next = counts.get(1).map_or(0, |c| c.1);
    (top >= 3 && top >= 2 * next).then_some(layer)
}

/// A text that names a kind of room, in English or Arabic: "BED ROOM",
/// "Kitchen", "WC 2", "W.C", "غرفة نوم", "المطبخ", "دوره مياه". Words are
/// matched from their start, Arabic ones after "ال", "وال" or "بال", however
/// offices spell them ([`fold`]); letters on both sides of a dot are read
/// apart ("M.Bed") and together ("W.C").
pub fn is_room_word(text: &str) -> bool {
    const EN: [&str; 51] = [
        "ROOM",
        "BED",
        "BATH",
        "WC",
        "TOILET",
        "KITCHEN",
        "LIVING",
        "DINING",
        "DINNING",
        "HALL",
        "MAJLIS",
        "MAJLES",
        "MAJLAS",
        "SITTING",
        "SETTING",
        "SALON",
        "LOBBY",
        "CORRIDOR",
        "ENTRANCE",
        "STORE",
        "STORAGE",
        "LAUNDRY",
        "MAID",
        "DRIVER",
        "DRESSING",
        "OFFICE",
        "PRAYER",
        "STAIR",
        "LIFT",
        "ELEVATOR",
        "GARAGE",
        "PARKING",
        "BALCONY",
        "TERRACE",
        "PANTRY",
        "GUARD",
        "RECEPTION",
        "WAITING",
        "MEETING",
        "CLASS",
        "LIBRARY",
        "GYM",
        "ABLUTION",
        "WASH",
        "SHOP",
        "SERVICE",
        "CINEMA",
        "FAMILY",
        "GUEST",
        "MASTER",
        "STUDY",
    ];
    // Matched from the start of a word ("غرفة", "غرف").
    const AR: [&str; 33] = [
        "غرف",
        "حمام",
        "دورة",
        "مطبخ",
        "صالة",
        "صالون",
        "مجلس",
        "مخزن",
        "مستودع",
        "مدخل",
        "مصعد",
        "مواضئ",
        "وضوء",
        "استقبال",
        "انتظار",
        "مكتب",
        "غسيل",
        "مغسل",
        "مغاسل",
        "خادم",
        "سائق",
        "ملابس",
        "جلسة",
        "طعام",
        "معيشة",
        "حارس",
        "قاعة",
        "ديوان",
        "ملحق",
        "شرفة",
        "بلكون",
        "مواقف",
        "كراج",
    ];
    // Short words matched whole: "درج" is stairs, "درجة" a degree.
    const AR_WHOLE: [&str; 11] = ["درج", "سلم", "ممر", "ممرات", "بهو", "نوم", "سطح", "فصل", "فصول", "سكن", "ضيوف"];
    static FOLDED: LazyLock<[Vec<String>; 2]> =
        LazyLock::new(|| [AR.iter().map(|a| fold(a)).collect(), AR_WHOLE.iter().map(|a| fold(a)).collect()]);
    let [ar_start, ar_whole] = &*FOLDED;
    let names = |t: &str| {
        t.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).any(|w| {
            let ar = ["وال", "بال", "ال"].iter().find_map(|p| w.strip_prefix(p)).unwrap_or(w);
            EN.iter().any(|e| w.starts_with(e))
                || ar_start.iter().any(|a| ar.starts_with(a.as_str()))
                || ar_whole.iter().any(|a| a == ar)
        })
    };
    let t = fold(&text.to_uppercase());
    let chars: Vec<char> = t.chars().collect();
    let joined: String = chars
        .iter()
        .enumerate()
        .filter(|&(i, &c)| {
            c != '.' || i == 0 || !chars[i - 1].is_alphabetic() || !chars.get(i + 1).is_some_and(|n| n.is_alphabetic())
        })
        .map(|(_, &c)| c)
        .collect();
    names(&t) || names(&joined)
}

/// Arabic letters as offices spell them alike: "ة" as "ه" ("دوره مياه"), "ى"
/// as "ي", "أ", "إ" and "آ" as "ا" ("إستقبال"), and no tatweel or vowel marks.
fn fold(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            'ة' => Some('ه'),
            'ى' => Some('ي'),
            'أ' | 'إ' | 'آ' => Some('ا'),
            'ـ' | '\u{64B}'..='\u{65F}' | '\u{670}' => None,
            c => Some(c),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_layer_names() {
        for (name, own) in [
            ("A-WALL", "A-WALL"),
            ("PLAN$0$A-WALL", "A-WALL"),
            ("PLAN$1$A-WALL", "A-WALL"),
            ("SITE$0$PLAN$12$A-WALL", "A-WALL"),
            ("COST $ PLAN$0$A-WALL", "A-WALL"),
            ("A$X$B", "A$X$B"),
            ("A$$B", "A$$B"),
            ("WALL$0", "WALL$0"),
            ("$0$A-WALL", "A-WALL"),
            ("جدار$0$جدار خارجي", "جدار خارجي"),
        ] {
            assert_eq!(own_layer_name(name), own, "{name}");
        }
    }

    #[test]
    fn layer_names() {
        for yes in
            ["A-WALL-____-MCUT", "A-GLAZ-CURT-OTLN", "S-COLS-____-OTLN", "WALL", "WALL-out", "BOUNDRY WALL", "جدار"]
        {
            assert!(is_boundary_layer(yes), "{yes}");
        }
        for no in ["A-WALL-____-PATT", "A-WALL-____-IDEN", "A-DOOR-____-OTLN", "0", "A-FLOR-____-OTLN", "WALL-HATCH"] {
            assert!(!is_boundary_layer(no), "{no}");
        }
        // An xref's file name says nothing about its layers.
        for yes in [
            "RESIDENTIAL VILLA$1$A-WALL",
            "VILLA NO 5$0$A-WALL",
            "BLDG NO.2$0$A-WALL",
            "RESIDENTIAL VILLA$0$A-WALL",
            "SITE CONTEXT$0$A-GLAZ",
            "A-WALL-INFILL",
            "ELEVATOR WALL",
            "X$0$S-COL",
        ] {
            assert!(is_boundary_layer(yes), "{yes}");
        }
        for no in [
            "WINDOWS & DOORS$12$A-DOOR",
            "WINDOWS & DOORS$0$A-DOOR",
            "CURTAIN WALL$0$A-DOOR",
            "WALL$0$A-DOOR",
            "ELEVATION WALL",
            "A-COL FILL",
            "A-ELEV-MIDL",
            "WALL$0$A-TAG",
            "X$0$A-WALL-PATT",
        ] {
            assert!(!is_boundary_layer(no), "{no}");
        }
        // Windows and columns under the names offices give them.
        for yes in ["window", "A-WINDOW", "AR-WINDOW", "A-WIN", "A314G2-win", "COL", "S-GN-COL-1", "COLOUMNS"] {
            assert!(is_boundary_layer(yes), "{yes}");
        }
        for yes in ["A-EXTERIOR GLASS", "شبابيك", "A-BLDG-WINDOW"] {
            assert!(is_boundary_layer(yes), "{yes}");
        }
        // Not their hatches, numbers, hidden lines or elevations, nor words
        // that only start the same.
        for no in [
            "A-HIDDEN LINE DOOR-WIN OPERABLE",
            "A-HATCH1 - WINDOW HATCH",
            "A-WINDOWS NO",
            "A-COL FILL",
            "A-DIMENSION4-DOOR WINDOW",
            "0-FRAME COLOR",
            "Cold & Freezer Rm",
            "ELEVATION WALL",
            "WINDOWS & DOORS$0$A-ELEV-PEN0",
            "A-WINDOW-TAG",
        ] {
            assert!(!is_boundary_layer(no), "{no}");
        }
        assert!(is_tag_layer("A-AREA-____-IDEN"));
        assert!(is_tag_layer("room names"));
        assert!(!is_tag_layer("A-WALL-____-IDEN"));
    }

    /// Three 4 × 4 m rooms in a row on a wall layer, and texts on layers 1–3.
    fn three_rooms(texts: &[(u16, &str, [f64; 2])]) -> Drawing {
        three_rooms_on(["NAMES", "DOORS", "NOTES"], texts)
    }

    /// Three 4 × 4 rooms side by side, walls on layer 0, texts on layers 1–3.
    fn three_rooms_on(layers: [&str; 3], texts: &[(u16, &str, [f64; 2])]) -> Drawing {
        let white = [255, 255, 255];
        let rooms: Vec<(u16, Vec<[f64; 2]>)> = [0.0, 4.0, 8.0]
            .iter()
            .map(|&x| (0, vec![[x, 0.0], [x + 4.0, 0.0], [x + 4.0, 4.0], [x, 4.0], [x, 0.0]]))
            .collect();
        let labels: Vec<(u16, &str, [f64; 2], f64)> = texts.iter().map(|&(l, t, at)| (l, t, at, 0.3)).collect();
        let layers = [("A-WALL", white), (layers[0], white), (layers[1], white), (layers[2], white)];
        Drawing::from_polylines(&layers, &rooms).with_labels(&labels)
    }

    #[test]
    fn the_name_layer_is_the_one_naming_rooms_inside_them() {
        let area = Rect::new([-10.0, -10.0], [20.0, 20.0]);
        let names = [(1, "KITCHEN", [2.0, 2.0]), (1, "BED ROOM", [6.0, 2.0]), (1, "غرفة نوم", [10.0, 2.0])];
        // Door tags inside every room, room words in notes outside them.
        let others = [
            (2, "D01", [2.0, 1.0]),
            (2, "D01", [6.0, 1.0]),
            (2, "D02", [10.0, 1.0]),
            (3, "ALL ROOM FINISHES PER SPEC", [6.0, -3.0]),
            (3, "KITCHEN EQUIPMENT BY OTHERS", [2.0, 6.0]),
            (3, "BATH FITTINGS", [10.0, 6.0]),
        ];
        let all: Vec<_> = names.iter().chain(&others).copied().collect();
        assert_eq!(guess_name_layer(&three_rooms(&all), area), Some(1));
        // The same words outside the rooms name nothing.
        let outside: Vec<_> = names.iter().map(|&(l, t, [x, _])| (l, t, [x, 6.0])).chain(others).collect();
        assert_eq!(guess_name_layer(&three_rooms(&outside), area), None);
        // Two layers naming the rooms equally: no guess.
        let twice: Vec<_> = names.iter().chain(&names.map(|(_, t, [x, y])| (3, t, [x, y + 1.0]))).copied().collect();
        assert_eq!(guess_name_layer(&three_rooms(&twice), area), None);
        // Fewer than 3 different names: no guess.
        let few = [(1, "BATH", [2.0, 2.0]), (1, "BATH", [6.0, 2.0]), (1, "KITCHEN", [10.0, 2.0])];
        assert_eq!(guess_name_layer(&three_rooms(&few), area), None);
    }

    #[test]
    fn names_come_from_tag_layers_that_name_rooms_else_the_guess_else_the_choice() {
        let area = Rect::new([-10.0, -10.0], [20.0, 20.0]);
        let tags = |p: &Plan| p.labels.iter().map(|l| l.text.clone()).collect::<Vec<_>>();
        // Names on a layer named for tags: read as before.
        let d = three_rooms_on(
            ["A-AREA-IDEN", "DOORS", "0"],
            &[(1, "G-1", [2.0, 2.0]), (1, "KITCHEN", [2.0, 1.5]), (2, "D01", [2.0, 1.0]), (1, "G-2", [6.0, 2.0])],
        );
        let (p, names) = plan_named(&d, area, None, usize::MAX);
        assert_eq!(names, Names::Named(vec![1]));
        assert_eq!(tags(&p), ["G-1", "KITCHEN", "G-2"]);

        // A layer named like ROOM holding door tags only, and the names on
        // another layer, with a dimension and a section mark among them.
        let texts = [
            (1, "MD1", [2.0, 1.0]),
            (1, "WD2", [6.0, 1.0]),
            (3, "KITCHEN", [2.0, 2.0]),
            (3, "BED ROOM", [6.0, 2.0]),
            (3, "Bath", [10.0, 2.0]),
            (3, "11", [10.0, 2.5]),
            (3, "4.00", [6.0, 3.0]),
            (3, "A", [2.0, 3.0]),
        ];
        let d = three_rooms_on(["A-Tags-ROOM", "DOORS", "0"], &texts);
        let (p, names) = plan_named(&d, area, None, usize::MAX);
        assert_eq!(names, Names::Guessed(3));
        // Over the lines a caller would measure, nothing is guessed.
        assert_eq!(plan_named(&d, area, None, p.lines.len() - 1).1, Names::Named(vec![1]));
        assert_eq!(plan_named(&d, area, None, p.lines.len()).1, Names::Guessed(3));
        // "11" is written beside "Bath", so it is Bath's number.
        assert_eq!(tags(&p), ["KITCHEN", "BED ROOM", "Bath", "11"]);
        assert_eq!(p.lines, plan(&d, area).lines);

        // No room names anywhere: the layer named for tags all the same.
        let d = three_rooms_on(["A-Tags-ROOM", "DOORS", "0"], &texts[..2]);
        assert_eq!(plan_named(&d, area, None, usize::MAX).1, Names::Named(vec![1]));
        // Nothing at all.
        let d = three_rooms_on(["A-Tags-ROOM", "DOORS", "0"], &[]);
        let (p, names) = plan_named(&d, area, None, usize::MAX);
        assert_eq!((names, p.labels.len()), (Names::NotFound, 0));

        // The engineer's choice wins, filtered when it isn't named for tags.
        let d = three_rooms_on(["A-Tags-ROOM", "DOORS", "0"], &texts);
        let (p, names) = plan_named(&d, area, Some("A-Tags-ROOM"), usize::MAX);
        assert_eq!((names, tags(&p)), (Names::Chosen(Some(1)), vec!["MD1".to_string(), "WD2".to_string()]));
        let (p, names) = plan_named(&d, area, Some("0"), usize::MAX);
        assert_eq!(names, Names::Chosen(Some(3)));
        assert_eq!(tags(&p), ["KITCHEN", "BED ROOM", "Bath", "11"]);
        // A layer this drawing doesn't have: no tags, and it says so.
        let (p, names) = plan_named(&d, area, Some("A-ANNO-IDEN"), usize::MAX);
        assert_eq!((names, p.labels.len()), (Names::Chosen(None), 0));
    }

    #[test]
    fn area_lines_are_read_whole_from_their_dashes() {
        for yes in ["A-AREA", "A-AREA-BNDY", "AREA", "plan$0$A-AREA-OTLN"] {
            assert!(is_area_line_layer(yes), "{yes}");
        }
        for no in ["A-AREA-IDEN", "A-AREA-____-IDEN", "A-AREA-PATT", "A-WALL", "AREAS"] {
            assert!(!is_area_line_layer(no), "{no}");
        }
        let white = [255, 255, 255];
        let layers = [("A-AREA", white), ("A-AREA-IDEN", white)];
        // A dashed line from (0, 5) to (9.9, 5): dashes 0.3 long, 0.3 apart;
        // a tag's box on the tags' layer; two solid lines in line with each
        // other, further apart than twice the shorter.
        let mut strokes: Vec<(u16, Vec<[f64; 2]>)> =
            (0..17).map(|i| (0, vec![[0.6 * f64::from(i), 5.0], [0.6 * f64::from(i) + 0.3, 5.0]])).collect();
        strokes.push((1, vec![[1.0, 1.0], [2.0, 1.0], [2.0, 2.0], [1.0, 2.0], [1.0, 1.0]]));
        strokes.push((0, vec![[0.0, 8.0], [2.0, 8.0]]));
        strokes.push((0, vec![[6.5, 8.0], [9.0, 8.0]]));
        let d = Drawing::from_polylines(&layers, &strokes);
        let mut read = plan(&d, Rect::new([-10.0, -10.0], [20.0, 20.0])).area_lines;
        read.sort_by(|a, b| a[0][1].total_cmp(&b[0][1]).then(a[0][0].total_cmp(&b[0][0])));
        let round = |l: &[[f64; 2]; 2]| l.map(|p| p.map(|v| (v * 1000.0).round() / 1000.0));
        assert_eq!(
            read.iter().map(round).collect::<Vec<_>>(),
            [[[0.0, 5.0], [9.9, 5.0]], [[0.0, 8.0], [2.0, 8.0]], [[6.5, 8.0], [9.0, 8.0]]]
        );
    }

    #[test]
    fn names_on_another_layer_name_the_spaces_no_tag_names() {
        let area = Rect::new([-10.0, -10.0], [20.0, 20.0]);
        let white = [255, 255, 255];
        let rooms: Vec<(u16, Vec<[f64; 2]>)> = [0.0, 4.0, 8.0]
            .iter()
            .map(|&x| (0, vec![[x, 0.0], [x + 4.0, 0.0], [x + 4.0, 4.0], [x, 4.0], [x, 0.0]]))
            .collect();
        let layers = [("A-WALL", white), ("A-AREA-IDEN", white), ("DOORS", white), ("NOTES", white)];
        // A tagged kitchen; a lobby named in two lines among the notes; in
        // the third room a title too large for a room's name, and a callout
        // smaller than the tags.
        let texts: [(u16, &str, [f64; 2], f64); 7] = [
            (1, "G-1", [2.0, 2.0], 0.3),
            (1, "KITCHEN", [2.0, 1.6], 0.3),
            (2, "D01", [6.0, 1.0], 0.3),
            (3, "بهو المدخل", [6.0, 2.2], 0.36),
            (3, "الرئيسي", [6.0, 1.8], 0.36),
            (3, "STORE", [10.0, 2.0], 1.5),
            (3, "WASH AREA", [10.0, 1.0], 0.25),
        ];
        let d = Drawing::from_polylines(&layers, &rooms).with_labels(&texts);
        let (p, names) = plan_named(&d, area, None, usize::MAX);
        assert_eq!(names, Names::Named(vec![1]));
        let read: Vec<&str> = p.labels.iter().map(|l| l.text.as_str()).collect();
        assert_eq!((read, p.elsewhere.clone()), (vec!["G-1", "KITCHEN", "بهو المدخل", "الرئيسي"], vec![2, 3]));
        let found = crate::find(&p, &crate::Settings::new(1.0));
        let rooms: Vec<(&str, &str)> = found.rooms.iter().map(|r| (r.number.as_str(), r.name.as_str())).collect();
        assert_eq!(rooms, [("G-1", "KITCHEN"), ("", "بهو المدخل الرئيسي")]);
        assert_eq!((found.untagged.len(), found.open_tags.len()), (1, 0));
    }

    #[test]
    fn numbers_count_beside_names_and_stray_texts_go_unlisted() {
        let area = Rect::new([-10.0, -10.0], [20.0, 20.0]);
        let texts = [
            (3, "11", [1.0, 2.4]),
            (3, "FAMILY HALL", [2.0, 2.0]),
            (3, "BED ROOM", [6.0, 2.0]),
            (3, "KITCHEN", [10.0, 2.0]),
            // Stair steps, far from any name.
            (3, "12", [9.0, 3.5]),
            (3, "13", [9.4, 3.5]),
            // A plan title and a room name outside every room.
            (3, "GROUND FLOOR PLAN", [6.0, -3.0]),
            (3, "STORE", [14.0, 2.0]),
        ];
        let d = three_rooms_on(["DOORS", "NOTES", "0"], &texts);
        let (p, names) = plan_named(&d, area, None, usize::MAX);
        assert_eq!(names, Names::Guessed(3));
        let read: Vec<&str> = p.labels.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(read, ["11", "FAMILY HALL", "BED ROOM", "KITCHEN", "GROUND FLOOR PLAN", "STORE"]);
        let found = crate::find(&p, &crate::Settings::new(1.0));
        let open: Vec<&str> = found.open_tags.iter().map(|&k| p.labels[k].text.as_str()).collect();
        assert_eq!(open, ["GROUND FLOOR PLAN", "STORE"]);
        // Listed: the room name, not the title; and a tag the engineer placed.
        let mut with_mine = p.clone();
        with_mine.labels.push(Label { text: "X-1".into(), at: [20.0, 20.0], height: 0.3 });
        let mut open = found.open_tags.clone();
        open.push(with_mine.labels.len() - 1);
        let listed = open_to_list(&open, &with_mine, p.labels.len(), &names, &d);
        let listed: Vec<&str> = listed.iter().map(|&k| with_mine.labels[k].text.as_str()).collect();
        assert_eq!(listed, ["STORE", "X-1"]);
        // On a layer named for tags, every text outside the rooms is listed.
        assert_eq!(open_to_list(&open, &with_mine, p.labels.len(), &Names::Named(vec![3]), &d).len(), 3);
        assert_eq!(open_to_list(&open, &with_mine, p.labels.len(), &Names::Chosen(Some(3)), &d).len(), 2);
    }

    #[test]
    fn dotted_numbers_and_other_spellings_are_read_on_any_layer() {
        let area = Rect::new([-10.0, -10.0], [20.0, 20.0]);
        let texts = [
            (3, "KITCHEN", [2.0, 2.0]),
            (3, "G.01", [2.0, 2.4]),
            (3, "BED ROOM", [6.0, 2.0]),
            (3, "G 02", [6.0, 2.4]),
            (3, "دوره مياه", [10.0, 2.0]),
            // A toilet whose room leaks: listed as not measured.
            (3, "W.C", [14.0, 2.0]),
        ];
        let d = three_rooms_on(["DOORS", "NOTES", "0"], &texts);
        let (p, names) = plan_named(&d, area, None, usize::MAX);
        assert_eq!(names, Names::Guessed(3));
        let found = crate::find(&p, &crate::Settings::new(1.0));
        let mut rooms: Vec<(&str, &str)> = found.rooms.iter().map(|r| (r.number.as_str(), r.name.as_str())).collect();
        rooms.sort_unstable();
        assert_eq!(rooms, [("", "دوره مياه"), ("G 02", "BED ROOM"), ("G.01", "KITCHEN")]);
        let listed = open_to_list(&found.open_tags, &p, p.labels.len(), &names, &d);
        let listed: Vec<&str> = listed.iter().map(|&k| p.labels[k].text.as_str()).collect();
        assert_eq!(listed, ["W.C"]);
    }

    #[test]
    fn name_layers_count_different_room_words_inside_rooms() {
        let area = Rect::new([-10.0, -10.0], [20.0, 20.0]);
        let texts = [
            (1, "KITCHEN", [2.0, 2.0]),
            (1, "BED ROOM", [6.0, 2.0]),
            (1, "BED ROOM", [10.0, 2.0]),
            (2, "Bath", [6.0, 1.0]),
            (2, "D01", [2.0, 1.0]),
            // Outside every room: counts for nothing.
            (3, "KITCHEN", [2.0, 6.0]),
            (3, "BED ROOM", [6.0, 6.0]),
        ];
        let d = three_rooms(&texts);
        assert_eq!(name_layers(&d, area, None), [(1, 2), (2, 1)]);
        assert_eq!(name_layers(&d, area, Some(1.0)), [(1, 2), (2, 1)]);
        assert_eq!(name_layers(&three_rooms(&[]), area, None), []);
    }

    #[test]
    fn texts_that_could_be_tags() {
        for yes in ["KITCHEN", "BED ROOM", "WC", "مطبخ", "11", "1-2", "G-01", "B12", "١٢", "G.01", "G 01", "B.12"]
        {
            assert!(could_be_tag(yes), "{yes}");
        }
        for no in ["4.00", "+0.60", "A", "1:100", "", "  ", "-", "12345678", "3.70x4.00", "1.05", "4. 00"] {
            assert!(!could_be_tag(no), "{no}");
        }
    }

    #[test]
    fn room_words() {
        for yes in
            ["BED ROOM", "Bedroom 2", "M.Bed Room", "WC", "Kitchen", "MEN MAJLES", "غرفة نوم", "المطبخ", "دورة مياه"]
        {
            assert!(is_room_word(yes), "{yes}");
        }
        // Spelt other ways: dotted, "ه" for "ة", a hamza, tatweel, vowel
        // marks, a plural.
        for yes in ["W.C", "W.C.", "M.BED", "دوره مياه", "الصاله", "إستقبال", "مطـبخ", "غُرفة", "مغاسل", "الممرات"]
        {
            assert!(is_room_word(yes), "{yes}");
        }
        for no in ["D01", "3.40", "FIXED", "AWNING", "GROUND FLOOR PLAN", "اتصال", "درجة", "G-1", "WP"] {
            assert!(!is_room_word(no), "{no}");
        }
        for no in ["F.F.L +0.60", "W.D", "1.05", "دورى", "درجـة"] {
            assert!(!is_room_word(no), "{no}");
        }
    }

    #[test]
    fn plan_takes_whole_wall_strokes_that_reach_the_area() {
        let d = Drawing::from_polylines(
            &[("A-WALL", [255, 255, 255]), ("FURNITURE", [255, 255, 255])],
            &[
                (0, vec![[0.0, 0.0], [10.0, 0.0], [10.0, 5.0]]),
                (1, vec![[1.0, 1.0], [2.0, 1.0]]),
                // Runs out of the area: taken whole.
                (0, vec![[5.0, 5.0], [50.0, 5.0]]),
                // Elsewhere.
                (0, vec![[100.0, 0.0], [110.0, 0.0]]),
            ],
        );
        let p = plan(&d, Rect::new([-1.0, -1.0], [20.0, 20.0]));
        assert_eq!(p.lines, vec![[[0.0, 0.0], [10.0, 0.0]], [[10.0, 0.0], [10.0, 5.0]], [[5.0, 5.0], [50.0, 5.0]]]);
    }

    /// Three rooms; tag "G-9" and its name written in the middle one, with a
    /// line on the tags' layer from the tag to the right-hand room, ending in
    /// a filled dot there when `dot`.
    fn tag_with_leader(dot: bool) -> Drawing {
        let mut d = three_rooms_on(
            ["A-AREA-IDEN", "DOORS", "NOTES"],
            &[(1, "G-1", [2.0, 2.0]), (1, "G-9", [6.0, 2.0]), (1, "STORE", [6.0, 1.6])],
        );
        let s = &mut d.strokes;
        let start = s.points.len() as u32;
        s.points.extend([[6.0, 2.3], [10.0, 2.3]]);
        if s.pt_off.is_empty() {
            s.pt_off.push(0);
        }
        s.pt_off.push(start + 2);
        if s.seg_off.is_empty() {
            s.seg_off.push(0);
        }
        s.seg_off.push(*s.seg_off.last().unwrap());
        s.layer.push(1);
        s.rgba.push([255; 4]);
        s.flags.push(0);
        s.source.push(0);
        if dot {
            let f = &mut d.fills;
            if f.tri_off.is_empty() {
                f.tri_off.push(0);
            }
            f.tris.extend([[9.95, 2.25], [10.05, 2.25], [10.05, 2.35], [9.95, 2.25], [10.05, 2.35], [9.95, 2.35]]);
            f.tri_off.push(f.tris.len() as u32);
            f.layer.push(1);
            f.rgba.push([255; 4]);
            f.aci7.push(false);
            f.source.push(0);
        }
        d
    }

    #[test]
    fn a_tag_with_a_leader_names_the_room_its_dot_is_in() {
        let area = Rect::new([-1.0, -1.0], [13.0, 5.0]);
        let p = plan(&tag_with_leader(true), area);
        // The texts stay where they are written.
        assert_eq!(p.labels[1].at, [6.0, 2.0]);
        let found = crate::find(&p, &crate::Settings::new(1.0));
        let named = |n: &str| found.rooms.iter().find(|r| r.number == n).map(|r| (r.name.clone(), r.outline[0][0]));
        let (name, corner) = named("G-9").expect("G-9 is measured");
        assert_eq!(name, "STORE");
        assert!(corner[0] >= 7.9, "in the right-hand room: {corner:?}");
        assert_eq!(found.rooms.len(), 2, "the middle room has no tag of its own");
        // Without the dot, the line is no leader: G-9 names the middle room.
        let p = plan(&tag_with_leader(false), area);
        assert!(p.leads.is_empty());
        let found = crate::find(&p, &crate::Settings::new(1.0));
        let (_, corner) = found.rooms.iter().find(|r| r.number == "G-9").map(|r| (0, r.outline[0][0])).unwrap();
        assert!((3.9..=8.1).contains(&corner[0]), "{corner:?}");
    }

    #[test]
    fn a_hatch_pattern_or_a_dimension_on_a_wall_layer_bounds_nothing() {
        let mut d = Drawing::from_polylines(
            &[("S-COLS", [255, 255, 255])],
            &[(0, vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]), (0, vec![[0.0, 0.2], [0.8, 1.0]])],
        );
        d.strokes.flags[1] |= flags::HATCH;
        let p = plan(&d, Rect::new([-1.0, -1.0], [20.0, 20.0]));
        assert_eq!(p.lines, vec![[[0.0, 0.0], [1.0, 0.0]], [[1.0, 0.0], [1.0, 1.0]]]);
        // Nor does a dimension drawn on it.
        d.strokes.flags[1] = flags::DIM;
        let p = plan(&d, Rect::new([-1.0, -1.0], [20.0, 20.0]));
        assert_eq!(p.lines, vec![[[0.0, 0.0], [1.0, 0.0]], [[1.0, 0.0], [1.0, 1.0]]]);
    }

    /// A wall with a door's swing beside it: the hinge at the origin, the arc
    /// from where the door shuts, (1, 0), to where its leaf stands open,
    /// (0, 1). `more` is drawn too, each line on a layer of its own choice.
    fn door(more: &[(u16, Vec<[f64; 2]>)]) -> Drawing {
        let mut lines = vec![(0, vec![[-5.0, 0.0], [0.0, 0.0]])];
        lines.extend_from_slice(more);
        let mut d = Drawing::from_polylines(
            &[("A-WALL", [255, 255, 255]), ("A-DOOR", [255, 255, 255]), ("0", [255, 255, 255])],
            &lines,
        );
        let s = &mut d.strokes;
        s.layer.push(1);
        s.rgba.push([255; 4]);
        s.flags.push(0);
        s.source.push(0);
        s.points.extend([[1.0, 0.0], [0.0, 1.0]]);
        s.pt_off.push(s.points.len() as u32);
        s.segs.push(Seg::Arc {
            c: [0.0, 0.0],
            u: [1.0, 0.0],
            v: [0.0, 1.0],
            start: 0.0,
            sweep: std::f64::consts::FRAC_PI_2,
        });
        s.seg_off.push(s.segs.len() as u32);
        d
    }

    #[test]
    fn a_swing_is_read_with_the_end_its_leaf_is_drawn_at() {
        let all = Rect::new([-10.0, -10.0], [10.0, 10.0]);
        let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-9;
        // The leaf as a thin box, on any layer.
        let leaf = vec![[0.0, 0.0], [0.0, 1.0], [0.05, 1.0], [0.05, 0.0]];
        let p = plan(&door(&[(2, leaf.clone())]), all);
        assert_eq!(p.swings.len(), 1);
        assert!(near(p.swings[0].hinge, [0.0, 0.0]) && near(p.swings[0].ends[0], [1.0, 0.0]));
        assert!(near(p.swings[0].ends[1], [0.0, 1.0]));
        assert_eq!(p.swings[0].leaf, Some(1));
        // A wall's outline running on across the door is not a leaf.
        let p = plan(&door(&[(2, leaf.clone()), (0, vec![[0.0, 0.0], [1.0, 0.0]])]), all);
        assert_eq!(p.swings[0].leaf, Some(1));
        // A sill drawn where the door shuts: either end could be the leaf.
        let p = plan(&door(&[(2, leaf), (1, vec![[0.0, 0.0], [1.0, 0.0]])]), all);
        assert_eq!(p.swings[0].leaf, None);
        // The leaf drawn square to the wall, open further than the arc,
        // which stops at 64°.
        let mut d = door(&[(2, vec![[0.0, 0.0], [-0.02, 0.98]])]);
        let stop = 64f64.to_radians();
        let n = d.strokes.points.len();
        d.strokes.points[n - 1] = [stop.cos(), stop.sin()];
        if let Some(Seg::Arc { sweep, .. }) = d.strokes.segs.last_mut() {
            *sweep = stop;
        }
        assert_eq!(plan(&d, all).swings[0].leaf, Some(1));
        // No leaf drawn.
        assert_eq!(plan(&door(&[]), all).swings[0].leaf, None);
        // Hinged outside the area.
        assert!(plan(&door(&[]), Rect::new([2.0, 2.0], [10.0, 10.0])).swings.is_empty());
    }

    #[test]
    fn a_construction_line_across_the_sheet_is_no_wall() {
        // Two rooms side by side, 4 x 4 each, walls 0.2 thick.
        let mut lines: Vec<[[f64; 2]; 2]> = Vec::new();
        for y in [0.0, 0.2, 4.2, 4.4] {
            lines.push([[0.0, y], [8.6, y]]);
        }
        for x in [0.0, 0.2, 4.2, 4.4, 8.4, 8.6] {
            lines.push([[x, 0.0], [x, 4.4]]);
        }
        // A line left corner to corner across it all.
        let stray = [[-1.0, -0.5], [9.6, 4.9]];
        let mut with = lines.clone();
        with.push(stray);
        assert_eq!(without_strays(with), lines);
        // A tilted wall: its other face runs beside it.
        let mut tilted = lines.clone();
        tilted.extend([stray, [[-1.0, -0.3], [9.6, 5.1]]]);
        assert_eq!(without_strays(tilted.clone()), tilted);
        // A line crossing a few lines is left as drawn.
        let mut short = lines.clone();
        short.push([[-1.0, 1.0], [5.0, 1.0 + 6.0 * 0.05]]);
        assert_eq!(without_strays(short.clone()), short);
    }

    #[test]
    fn a_door_on_a_layer_of_walls_is_read_when_its_jamb_stands_just_past_its_swing() {
        let all = Rect::new([-10.0, -10.0], [10.0, 10.0]);
        // The leaf and the swing on the walls' layer, a frame's piece where
        // it shuts; the partition it hangs in starts 4 cm past the swing.
        let on_walls = |more: &[(u16, Vec<[f64; 2]>)]| {
            let mut lines = vec![
                (0, vec![[0.0, 0.0], [0.0, 1.0], [0.05, 1.0], [0.05, 0.0]]),
                (0, vec![[1.0, 0.0], [1.04, 0.0]]),
                (0, vec![[1.04, -0.04], [6.0, -0.04]]),
                (0, vec![[1.04, 0.11], [6.0, 0.11]]),
                (0, vec![[1.04, -0.04], [1.04, 0.11]]),
            ];
            lines.extend_from_slice(more);
            let mut d = door(&lines);
            let arc = d.strokes.layer.len() - 1;
            d.strokes.layer[arc] = 0;
            d
        };
        let p = plan(&on_walls(&[]), all);
        assert_eq!(p.swings[0].leaf, Some(1));
        // A wall facing the open leaf a little past its end is no jamb.
        assert_eq!(plan(&on_walls(&[(0, vec![[-5.0, 1.05], [6.0, 1.05]])]), all).swings[0].leaf, Some(1));
        // The walls stay; the leaf's edges and the swing go.
        assert_eq!(
            p.lines,
            [
                [[-5.0, 0.0], [0.0, 0.0]],
                [[1.0, 0.0], [1.04, 0.0]],
                [[1.04, -0.04], [6.0, -0.04]],
                [[1.04, 0.11], [6.0, 0.11]],
                [[1.04, -0.04], [1.04, 0.11]]
            ]
        );
    }

    #[test]
    fn a_layer_named_hatch_carries_header_lines() {
        for yes in
            ["Hatch", "HATCH", "hatch", "Base Plan$0$Hatch", "A-HIDDEN LINE DOOR-WIN OPERABLE", "A-DETL-____-HDLN"]
        {
            assert!(is_header_layer(yes), "{yes}");
        }
        for no in ["A-HATCH", "wall hatch", "OD-External Wall Hatch", "A-WALLHATCH", "S-HATCH", "hatchy", "A-WALL"] {
            assert!(!is_header_layer(no), "{no}");
        }
    }

    #[test]
    fn single_straight_lines_on_layer_0_are_kept_loose() {
        let d = Drawing::from_polylines(
            &[
                ("0", [255, 255, 255]),
                ("X$0$0", [255, 255, 255]),
                ("A-FURN", [255, 255, 255]),
                ("A-WALL", [255, 255, 255]),
            ],
            &[
                (0, vec![[0.0, 0.0], [0.15, 0.0]]),
                (1, vec![[1.0, 0.0], [1.15, 0.0]]),
                (0, vec![[2.0, 0.0], [2.2, 0.0], [2.2, 0.2]]),
                (2, vec![[3.0, 0.0], [3.1, 0.0]]),
                (3, vec![[4.0, 0.0], [5.0, 0.0]]),
            ],
        );
        let p = plan(&d, Rect::new([-10.0, -10.0], [10.0, 10.0]));
        assert_eq!(p.loose, [[[0.0, 0.0], [0.15, 0.0]], [[1.0, 0.0], [1.15, 0.0]]]);
        assert_eq!(p.lines, [[[4.0, 0.0], [5.0, 0.0]]]);
    }

    #[test]
    fn a_door_drawn_on_a_layer_of_walls_is_read_and_bounds_nothing() {
        let all = Rect::new([-10.0, -10.0], [10.0, 10.0]);
        // The leaf and the swing on the walls' layer; the wall runs on from
        // where the door shuts.
        let leaf = vec![[0.0, 0.0], [0.0, 1.0], [0.05, 1.0], [0.05, 0.0]];
        let strike = vec![[1.0, 0.0], [6.0, 0.0]];
        let on_walls = |more: &[(u16, Vec<[f64; 2]>)]| {
            let mut d = door(more);
            let arc = d.strokes.layer.len() - 1;
            d.strokes.layer[arc] = 0;
            d
        };
        // The jamb where it shuts, its end touching the swing's circle.
        let jamb = vec![[1.0, 0.0], [1.0, -0.02]];
        let p = plan(&on_walls(&[(0, leaf.clone()), (0, strike.clone()), (0, jamb)]), all);
        assert_eq!(p.swings[0].leaf, Some(1));
        // The walls stay; the leaf and the swing go.
        assert_eq!(p.lines, [[[-5.0, 0.0], [0.0, 0.0]], [[1.0, 0.0], [6.0, 0.0]], [[1.0, 0.0], [1.0, -0.02]]]);
        // A sill on the walls' layer where the door shuts and no leaf: the
        // sill's end has the wall through it, so it is no leaf, and nothing goes.
        let p = plan(&on_walls(&[(0, vec![[0.0, 0.0], [1.0, 0.0]]), (0, strike)]), all);
        assert_eq!(p.swings[0].leaf, None);
        assert_eq!(p.lines.len(), 4, "{:?}", p.lines);
    }

    #[test]
    fn only_arcs_of_a_circle_that_turn_like_a_leaf_are_swings() {
        let all = Rect::new([-10.0, -10.0], [10.0, 10.0]);
        let with = |seg: Seg| {
            let mut d = door(&[]);
            *d.strokes.segs.last_mut().unwrap() = seg;
            plan(&d, all).swings.len()
        };
        let quarter = std::f64::consts::FRAC_PI_2;
        assert_eq!(
            with(Seg::Arc { c: [0.0, 0.0], u: [1.0, 0.0], v: [0.0, 1.0], start: 0.0, sweep: -quarter / 2.0 }),
            1
        );
        // Half a circle, a sliver of one, and an ellipse's arc.
        assert_eq!(with(Seg::Arc { c: [0.0, 0.0], u: [1.0, 0.0], v: [0.0, 1.0], start: 0.0, sweep: 2.0 * quarter }), 0);
        assert_eq!(with(Seg::Arc { c: [0.0, 0.0], u: [1.0, 0.0], v: [0.0, 1.0], start: 0.0, sweep: 0.2 }), 0);
        assert_eq!(with(Seg::Arc { c: [0.0, 0.0], u: [1.0, 0.0], v: [0.0, 0.5], start: 0.0, sweep: quarter }), 0);
        assert_eq!(with(Seg::Line { a: [0.0, 0.0], b: [1.0, 0.0] }), 0);
    }

    #[test]
    fn tags_are_read_from_tag_layers_inside_the_area() {
        let d = Drawing::from_polylines(
            &[("A-WALL", [255, 255, 255]), ("A-AREA-IDEN", [255, 255, 255]), ("A-ANNO-TEXT", [255, 255, 255])],
            &[(0, vec![[0.0, 0.0], [10.0, 0.0]])],
        )
        .with_labels(&[
            (1, "G-1", [5.0, 5.0], 0.3),
            (2, "Note", [5.0, 6.0], 0.3),
            (1, "G-2", [50.0, 5.0], 0.3),
            (1, "  ", [5.0, 7.0], 0.3),
        ]);
        let p = plan(&d, Rect::new([-1.0, -1.0], [20.0, 20.0]));
        assert_eq!(p.labels, vec![Label { text: "G-1".into(), at: [5.0, 5.0], height: 0.3 }]);
    }
}
