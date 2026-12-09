//! Closing openings at the wall face.
//!
//! A wall's face is a line that stops at each door or arch and starts again
//! on the far side; its other face, a wall's thickness away, stops there too.
//! Where two pieces of one straight line face each other across a gap no
//! wider than the widest opening, the parallel face has a gap in the same
//! place, each end meets a line that turns off it (the jamb, or a wall), and
//! nothing crosses the gap, the gap is an opening: a line is added across it.
//! Not when the pieces beside it are no longer than the thickest wall and the
//! lines at its two ends run off opposite ways, each further than that: the
//! pieces are the edges of a jamb or a column in each of two walls, and the
//! gap lies across the room between them (a window in one and a door in the
//! other whose edges happen to line up). A wall's face runs on past its
//! openings, so a longer piece means the gap is in that wall.
//!
//! Breaks of a few centimetres in a straight line (drafting gaps, glazing
//! broken at its mullions) are joined whatever is around them.

use std::collections::HashMap;

/// Lines across the openings in `lines`. `tol` is how far apart two lines
/// can be and still be one, `join` the widest break joined unconditionally,
/// `max` the widest opening and `wall` the thickest wall, all in drawing units.
pub(crate) fn close(lines: &[[[f64; 2]; 2]], tol: f64, join: f64, max: f64, wall: f64) -> Vec<[[f64; 2]; 2]> {
    let grid = Grid::new(lines, max.max(tol * 10.0));
    let mut out = Vec::new();

    // Lines by direction, then by distance from the origin across it.
    let mut dirs: Vec<(f64, usize)> = Vec::new();
    for (i, [a, b]) in lines.iter().enumerate() {
        if super::dist(*a, *b) <= tol {
            continue;
        }
        let mut angle = (b[1] - a[1]).atan2(b[0] - a[0]);
        if angle < 0.0 {
            angle += std::f64::consts::PI;
        }
        // Nearly horizontal lines come out near 0 or near 180°: keep them together.
        if angle > std::f64::consts::PI - SAME_ANGLE {
            angle -= std::f64::consts::PI;
        }
        dirs.push((angle, i));
    }
    dirs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut start = 0;
    while start < dirs.len() {
        let mut end = start + 1;
        while end < dirs.len() && dirs[end].0 - dirs[end - 1].0 <= SAME_ANGLE {
            end += 1;
        }
        let group: Vec<usize> = dirs[start..end].iter().map(|d| d.1).collect();
        let angle = dirs[start].0;
        let d = [angle.cos(), angle.sin()];
        close_parallel(lines, &group, d, [tol, join, max, wall], &grid, &mut out);
        start = end;
    }
    out
}

/// Lines whose directions differ by less than this (radians) are parallel.
const SAME_ANGLE: f64 = 1e-4;

/// A line in a parallel group: its offset across, where it starts and ends
/// along, and its drawn ends at the start and at the end.
type Span = (f64, f64, f64, [f64; 2], [f64; 2]);

/// A gap in a straight line: its offset, from and to along, the longer of
/// the two pieces of the line beside it, and the pieces' ends either side.
type Gap = (f64, f64, f64, f64, [[f64; 2]; 2]);

fn close_parallel(
    lines: &[[[f64; 2]; 2]],
    group: &[usize],
    d: [f64; 2],
    [tol, join, max, wall]: [f64; 4],
    grid: &Grid,
    out: &mut Vec<[[f64; 2]; 2]>,
) {
    let n = [-d[1], d[0]];
    let dot = |a: [f64; 2], b: [f64; 2]| a[0] * b[0] + a[1] * b[1];
    let mut spans: Vec<Span> = group
        .iter()
        .map(|&i| {
            let [a, b] = lines[i];
            let (ta, tb) = (dot(a, d), dot(b, d));
            let offset = (dot(a, n) + dot(b, n)) / 2.0;
            if ta <= tb { (offset, ta, tb, a, b) } else { (offset, tb, ta, b, a) }
        })
        .collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));

    // The gaps in each straight line. A gap is closed between the pieces'
    // ends, as drawn: the line's offset is an average over everything in
    // view along it, which more of the drawing in view can move.
    let mut gaps: Vec<Gap> = Vec::new();
    let mut i = 0;
    while i < spans.len() {
        let mut j = i + 1;
        while j < spans.len() && spans[j].0 - spans[j - 1].0 <= tol {
            j += 1;
        }
        let offset = spans[i..j].iter().map(|s| s.0).sum::<f64>() / (j - i) as f64;
        let mut line: Vec<(f64, f64, [f64; 2], [f64; 2])> = spans[i..j].iter().map(|s| (s.1, s.2, s.3, s.4)).collect();
        line.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Spans that meet or overlap are one piece.
        let mut pieces: Vec<(f64, f64, [f64; 2], [f64; 2])> = Vec::new();
        for (s, e, start, end) in line {
            match pieces.last_mut() {
                Some(piece) if s - piece.1 <= tol => {
                    if e > piece.1 {
                        (piece.1, piece.3) = (e, end);
                    }
                }
                _ => pieces.push((s, e, start, end)),
            }
        }
        for w in pieces.windows(2) {
            if w[1].0 - w[0].1 <= max {
                gaps.push((offset, w[0].1, w[1].0, (w[0].1 - w[0].0).max(w[1].1 - w[1].0), [w[0].3, w[1].2]));
            }
        }
        i = j;
    }

    // Gaps sorted by offset, so a wall's other face is a short search away.
    for (k, &(offset, from, to, piece, ends)) in gaps.iter().enumerate() {
        let width = to - from;
        if width <= join {
            out.push(ends);
            continue;
        }
        let paired = gaps.iter().enumerate().any(|(m, &(o, f, t, _, _))| {
            let apart = (o - offset).abs();
            let overlap = to.min(t) - from.max(f);
            m != k
                && apart > 2.0 * tol
                && apart <= wall
                && overlap >= 0.5 * width.min(t - f)
                && !across_a_room(
                    grid,
                    lines,
                    ends,
                    [n[0] * (o - offset).signum(), n[1] * (o - offset).signum()],
                    [piece, apart, wall, tol],
                )
        });
        if !paired {
            continue;
        }
        let [p, q] = ends;
        if grid.turns_off(lines, p, d, tol) && grid.turns_off(lines, q, d, tol) && !grid.crosses(lines, p, q, tol) {
            out.push([p, q]);
        }
    }
}

/// Whether the gap from `ends[0]` to `ends[1]` lies across a room between two
/// walls rather than in one wall. The pieces of line beside it are no longer
/// than the thickest wall (`piece` is the longer one): a jamb's edge or a
/// column's, where a wall's face would run on past its opening. And at one end
/// a line runs back, away from the face it pairs with (`toward` it, `apart`
/// away), and at the other end a line runs on past that face, each further
/// than the thickest wall. A jamb or a pier is no longer than a wall is thick,
/// so those lines are walls: the room's two sides, where a window in one and
/// a door in the other end level (D01's bedrooms, D07).
fn across_a_room(
    grid: &Grid,
    lines: &[[[f64; 2]; 2]],
    ends: [[f64; 2]; 2],
    toward: [f64; 2],
    [piece, apart, wall, tol]: [f64; 4],
) -> bool {
    if piece > wall {
        return false;
    }
    let [(back0, on0), (back1, on1)] = ends.map(|e| grid.reach(lines, e, toward, tol));
    (back0 > wall && on1 - apart > wall) || (back1 > wall && on0 - apart > wall)
}

/// Lines by grid cell, to find the ones near a point quickly.
struct Grid {
    cell: f64,
    cells: HashMap<(i64, i64), Vec<u32>>,
}

impl Grid {
    fn new(lines: &[[[f64; 2]; 2]], cell: f64) -> Grid {
        let mut cells: HashMap<(i64, i64), Vec<u32>> = HashMap::new();
        for (i, [a, b]) in lines.iter().enumerate() {
            let (x0, x1) = ((a[0].min(b[0]) / cell).floor() as i64, (a[0].max(b[0]) / cell).floor() as i64);
            let (y0, y1) = ((a[1].min(b[1]) / cell).floor() as i64, (a[1].max(b[1]) / cell).floor() as i64);
            // A line across a huge area (a border) is not a wall: skip it here.
            if (x1 - x0 + 1) * (y1 - y0 + 1) > 4096 {
                continue;
            }
            for x in x0..=x1 {
                for y in y0..=y1 {
                    cells.entry((x, y)).or_default().push(i as u32);
                }
            }
        }
        Grid { cell, cells }
    }

    fn near(&self, p: [f64; 2], q: [f64; 2]) -> impl Iterator<Item = usize> + '_ {
        let (x0, x1) = ((p[0].min(q[0]) / self.cell).floor() as i64, (p[0].max(q[0]) / self.cell).floor() as i64);
        let (y0, y1) = ((p[1].min(q[1]) / self.cell).floor() as i64, (p[1].max(q[1]) / self.cell).floor() as i64);
        let mut ids: Vec<usize> = (x0..=x1)
            .flat_map(|x| (y0..=y1).map(move |y| (x, y)))
            .filter_map(|c| self.cells.get(&c))
            .flatten()
            .map(|&i| i as usize)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids.into_iter()
    }

    /// The lines in the cells within `tol` of `p`: a line that close may be
    /// in the next cell, when `p` is on a cell's edge.
    fn around(&self, p: [f64; 2], tol: f64) -> impl Iterator<Item = usize> + '_ {
        self.near([p[0] - tol, p[1] - tol], [p[0] + tol, p[1] + tol])
    }

    /// A line not parallel to `d` passes within `tol` of `p`: a jamb or a wall.
    fn turns_off(&self, lines: &[[[f64; 2]; 2]], p: [f64; 2], d: [f64; 2], tol: f64) -> bool {
        self.around(p, tol).any(|i| {
            let [a, b] = lines[i];
            let len = super::dist(a, b);
            len > tol && ((b[0] - a[0]) * d[1] - (b[1] - a[1]) * d[0]).abs() / len > 0.5 && seg_dist(p, a, b) <= tol
        })
    }

    /// How far the lines through `p` across the gap's line run back from it
    /// (against `n`) and on from it (along `n`).
    fn reach(&self, lines: &[[[f64; 2]; 2]], p: [f64; 2], n: [f64; 2], tol: f64) -> (f64, f64) {
        let (mut back, mut on) = (0.0f64, 0.0f64);
        for i in self.around(p, tol) {
            let [a, b] = lines[i];
            let len = super::dist(a, b);
            let along = ((b[0] - a[0]) * n[0] + (b[1] - a[1]) * n[1]).abs() / len.max(f64::MIN_POSITIVE);
            if len <= tol || along < 0.9 || seg_dist(p, a, b) > tol {
                continue;
            }
            for e in [a, b] {
                let t = (e[0] - p[0]) * n[0] + (e[1] - p[1]) * n[1];
                back = back.max(-t);
                on = on.max(t);
            }
        }
        (back, on)
    }

    /// A line crosses the gap from `p` to `q` away from its ends. One that
    /// ends a hair past it, as a partition drawn to the wall's face can,
    /// only reaches it: less than a fiftieth of `tol`, a tenth of a
    /// millimetre. On the samples such ends stop 0.07 mm or less past a gap,
    /// and lines that do cross it end 0.25 mm or more past.
    fn crosses(&self, lines: &[[[f64; 2]; 2]], p: [f64; 2], q: [f64; 2], tol: f64) -> bool {
        let len = super::dist(p, q);
        let u = [(q[0] - p[0]) / len, (q[1] - p[1]) / len];
        let (p2, q2) = ([p[0] + u[0] * tol, p[1] + u[1] * tol], [q[0] - u[0] * tol, q[1] - u[1] * tol]);
        // How far `x` lies off the gap's line.
        let off = |x: [f64; 2]| ((x[0] - p[0]) * u[1] - (x[1] - p[1]) * u[0]).abs();
        let hair = tol / 50.0;
        self.near(p, q).any(|i| {
            let [a, b] = lines[i];
            proper_cross(p2, q2, a, b) && off(a) > hair && off(b) > hair
        })
    }
}

fn seg_dist(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let len2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if len2 > 0.0 { (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / len2).clamp(0.0, 1.0) } else { 0.0 };
    super::dist(p, [a[0] + ab[0] * t, a[1] + ab[1] * t])
}

fn proper_cross(p: [f64; 2], q: [f64; 2], a: [f64; 2], b: [f64; 2]) -> bool {
    let side = |o: [f64; 2], s: [f64; 2], t: [f64; 2]| (s[0] - o[0]) * (t[1] - o[1]) - (s[1] - o[1]) * (t[0] - o[0]);
    let (d1, d2) = (side(a, b, p), side(a, b, q));
    let (d3, d4) = (side(p, q, a), side(p, q, b));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 0.2 thick wall along y = 0 with a 0.9 opening from x = 2 to 2.9.
    fn wall_with_door() -> Vec<[[f64; 2]; 2]> {
        vec![
            [[0.0, 0.0], [2.0, 0.0]],
            [[2.9, 0.0], [6.0, 0.0]],
            [[0.0, 0.2], [2.0, 0.2]],
            [[2.9, 0.2], [6.0, 0.2]],
            // Jambs.
            [[2.0, 0.0], [2.0, 0.2]],
            [[2.9, 0.0], [2.9, 0.2]],
        ]
    }

    fn near(a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> bool {
        let same = |p: [f64; 2], q: [f64; 2]| super::super::dist(p, q) < 1e-9;
        (same(a[0], b[0]) && same(a[1], b[1])) || (same(a[0], b[1]) && same(a[1], b[0]))
    }

    #[test]
    fn a_door_is_closed_on_both_faces() {
        let out = close(&wall_with_door(), 0.002, 0.1, 6.0, 1.0);
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(out.iter().any(|&l| near(l, [[2.0, 0.0], [2.9, 0.0]])));
        assert!(out.iter().any(|&l| near(l, [[2.0, 0.2], [2.9, 0.2]])));
    }

    #[test]
    fn openings_are_closed_at_the_ends_as_drawn_whatever_else_lies_in_line() {
        // A line further along, a millimetre and a half off the wall's face,
        // is the same line; a door or a break is still closed between the
        // face's ends, not on the average of all there is along it in view.
        let far = [[20.0, 0.0015], [30.0, 0.0015]];
        let mut lines = wall_with_door();
        lines.push(far);
        let out = close(&lines, 0.002, 0.1, 6.0, 1.0);
        assert!(out.iter().any(|&l| near(l, [[2.0, 0.0], [2.9, 0.0]])), "{out:?}");
        let lines = vec![[[0.0, 0.0], [2.0, 0.0]], [[2.04, 0.0], [6.0, 0.0]], far];
        let out = close(&lines, 0.002, 0.1, 6.0, 1.0);
        assert!(out.iter().any(|&l| near(l, [[2.0, 0.0], [2.04, 0.0]])), "{out:?}");
    }

    #[test]
    fn openings_wider_than_the_limit_stay_open() {
        assert!(close(&wall_with_door(), 0.002, 0.1, 0.8, 1.0).is_empty());
    }

    #[test]
    fn a_line_that_just_ends_is_not_an_opening() {
        // No jambs: two separate lines that happen to be in line.
        let lines = vec![[[0.0, 0.0], [2.0, 0.0]], [[2.9, 0.0], [6.0, 0.0]]];
        assert!(close(&lines, 0.002, 0.1, 6.0, 1.0).is_empty());
    }

    #[test]
    fn lines_in_line_without_a_wall_behind_them_are_not_an_opening() {
        // Two rooms 4 m deep whose fronts happen to line up 6 m apart.
        let mut lines = Vec::new();
        for x in [0.0, 10.0] {
            lines.extend([
                [[x, 0.0], [x + 4.0, 0.0]],
                [[x + 4.0, 0.0], [x + 4.0, 4.0]],
                [[x + 4.0, 4.0], [x, 4.0]],
                [[x, 4.0], [x, 0.0]],
            ]);
        }
        assert!(close(&lines, 0.002, 0.1, 6.0, 1.0).is_empty());
    }

    #[test]
    fn a_small_break_in_a_line_is_joined() {
        // Glazing broken for 4 cm at a mullion, nothing else around.
        let lines = vec![[[0.0, 0.0], [2.0, 0.0]], [[2.04, 0.0], [6.0, 0.0]]];
        let out = close(&lines, 0.002, 0.1, 6.0, 1.0);
        assert_eq!(out.len(), 1);
        assert!(near(out[0], [[2.0, 0.0], [2.04, 0.0]]));
        assert!(close(&lines, 0.002, 0.03, 6.0, 1.0).is_empty());
    }

    #[test]
    fn a_wall_across_the_gap_means_it_is_not_an_opening() {
        let mut lines = wall_with_door();
        lines.push([[2.45, -1.0], [2.45, 1.0]]);
        assert!(close(&lines, 0.002, 0.1, 6.0, 1.0).is_empty());
    }

    #[test]
    fn a_line_that_only_reaches_a_door_does_not_keep_it_open() {
        // The face steps 1.5 mm at the door, so the door is closed on a
        // slant. A partition drawn to the face beside it, ending a few
        // hundredths of a millimetre past that slant, leaves the door to be
        // closed; a third of a millimetre past, or on into the wall, it
        // crosses the door and keeps it open. Drawn either way.
        let mut lines = wall_with_door();
        lines[1] = [[2.9, -0.0015], [6.0, -0.0015]];
        lines[5] = [[2.9, -0.0015], [2.9, 0.2]];
        let door = [[2.0, 0.0], [2.9, -0.0015]];
        for (end, closed) in [(0.00003, true), (0.0003, false), (0.1, false)] {
            for partition in [[[2.02, -1.0], [2.02, end]], [[2.02, end], [2.02, -1.0]]] {
                let mut lines = lines.clone();
                lines.push(partition);
                let out = close(&lines, 0.005, 0.1, 6.0, 1.0);
                assert_eq!(out.iter().any(|&l| near(l, door)), closed, "{partition:?}: {out:?}");
            }
        }
    }

    #[test]
    fn tilted_walls_are_closed_too() {
        let (c, s) = (0.6f64.cos(), 0.6f64.sin());
        let turn = |p: [f64; 2]| [p[0] * c - p[1] * s + 100.0, p[0] * s + p[1] * c - 40.0];
        let lines: Vec<_> = wall_with_door().into_iter().map(|[a, b]| [turn(a), turn(b)]).collect();
        let out = close(&lines, 0.002, 0.1, 6.0, 1.0);
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(out.iter().any(|&l| near_tol(l, [turn([2.0, 0.0]), turn([2.9, 0.0])])));
    }

    /// A room 4 m wide between two 0.2 walls, from y = 0 to 5. The left wall
    /// has a window from y = 2.0 to 2.7, the right one a door from 0.8 to 2.0,
    /// and a wall leaves the right wall's back at y = 2.7: the window's lower
    /// jamb and the door's upper one end level across the room, with lines
    /// 0.7 further on like a wall's other face.
    fn window_and_door_level() -> Vec<[[f64; 2]; 2]> {
        let mut lines = vec![
            // Left wall, both faces, below and above the window.
            [[0.0, 0.0], [0.0, 2.0]],
            [[0.0, 2.7], [0.0, 5.0]],
            [[-0.2, 0.0], [-0.2, 2.0]],
            [[-0.2, 2.7], [-0.2, 5.0]],
            // Right wall, below and above the door.
            [[4.0, 0.0], [4.0, 0.8]],
            [[4.0, 2.0], [4.0, 5.0]],
            [[4.2, 0.0], [4.2, 0.8]],
            [[4.2, 2.0], [4.2, 2.7]],
            [[4.2, 2.9], [4.2, 5.0]],
            // The wall leaving the right wall's back.
            [[4.2, 2.7], [8.0, 2.7]],
            [[4.2, 2.9], [8.0, 2.9]],
        ];
        // Jambs.
        for y in [2.0, 2.7] {
            lines.push([[-0.2, y], [0.0, y]]);
        }
        for y in [0.8, 2.0] {
            lines.push([[4.0, y], [4.2, y]]);
        }
        lines
    }

    #[test]
    fn openings_that_end_level_across_a_room_do_not_cut_it() {
        let lines = window_and_door_level();
        let across =
            |out: &[[[f64; 2]; 2]]| out.iter().any(|&[p, q]| (p[1] - q[1]).abs() < 1e-9 && (p[0] - q[0]).abs() > 3.0);
        assert!(!across(&close(&lines, 0.002, 0.1, 6.0, 1.0)), "{:?}", close(&lines, 0.002, 0.1, 6.0, 1.0));
        // A wall up to 3 m thick could be one: then the gap is an opening.
        assert!(across(&close(&lines, 0.002, 0.1, 6.0, 3.0)));
    }

    #[test]
    fn a_gate_between_short_piers_is_closed() {
        // A 0.25 wall with a 3.8 gate; a 0.5 pier sticks out behind the
        // wall at one post and in front of it at the other.
        let mut lines = vec![
            [[-4.0, 0.0], [0.0, 0.0]],
            [[3.8, 0.0], [8.0, 0.0]],
            [[-4.0, 0.25], [-0.5, 0.25]],
            [[4.3, 0.25], [8.0, 0.25]],
        ];
        lines.extend([
            // The pier at x = 0, from y = -0.5 to 0.25.
            [[0.0, -0.5], [0.0, 0.25]],
            [[-0.5, -0.5], [-0.5, 0.25]],
            [[-0.5, -0.5], [0.0, -0.5]],
            [[-0.5, 0.25], [0.0, 0.25]],
            // The pier at x = 3.8, from y = 0 to 0.75.
            [[3.8, 0.0], [3.8, 0.75]],
            [[4.3, 0.0], [4.3, 0.75]],
            [[3.8, 0.75], [4.3, 0.75]],
        ]);
        let out = close(&lines, 0.002, 0.1, 6.0, 1.0);
        assert!(out.iter().any(|&l| near(l, [[0.0, 0.0], [3.8, 0.0]])), "{out:?}");
    }

    #[test]
    fn an_opening_between_offset_rooms_is_closed() {
        // A 0.2 wall with a 3 m opening from x = 1.5 to 4.5. The room below
        // has its left wall flush with the opening, the room above its right
        // wall, and each wall's inner face runs on across the wall as the
        // jamb: lines run off opposite ways at the two ends, as across a
        // room, but the wall's faces run on past the opening. Only 0.8 m of
        // wall on its left is the same: one face running on is enough.
        for left in [0.2, 0.7] {
            let lines = vec![
                [[left, 0.0], [1.5, 0.0]],
                [[4.5, 0.0], [9.5, 0.0]],
                [[left, 0.2], [1.5, 0.2]],
                [[4.5, 0.2], [9.5, 0.2]],
                // The left wall below.
                [[1.3, -4.0], [1.3, 0.0]],
                [[1.5, -4.0], [1.5, 0.2]],
                // The right wall above.
                [[4.5, 0.0], [4.5, 3.2]],
                [[4.7, 0.2], [4.7, 3.2]],
            ];
            let out = close(&lines, 0.002, 0.1, 6.0, 1.0);
            assert!(out.iter().any(|&l| near(l, [[1.5, 0.0], [4.5, 0.0]])), "{left}: {out:?}");
            assert!(out.iter().any(|&l| near(l, [[1.5, 0.2], [4.5, 0.2]])), "{left}: {out:?}");
        }
    }

    #[test]
    fn a_door_on_a_grid_cell_edge_is_closed() {
        // Lines are looked up by 6 m cell (`max`). A wall on x = 0, where
        // rounding puts a gap's end just left of the cell edge, and a jamb
        // drawn 1 mm short of x = 6, in the cell before the gap's end.
        let on_axis = vec![
            [[0.0, 0.0], [0.0, 2.0]],
            [[0.0, 2.9], [0.0, 6.0]],
            [[0.2, 0.0], [0.2, 2.0]],
            [[0.2, 2.9], [0.2, 6.0]],
            [[0.0, 2.0], [0.2, 2.0]],
            [[0.0, 2.9], [0.2, 2.9]],
        ];
        let out = close(&on_axis, 0.002, 0.1, 6.0, 1.0);
        assert!(out.iter().any(|&l| near(l, [[0.0, 2.0], [0.0, 2.9]])), "{out:?}");
        assert!(out.iter().any(|&l| near(l, [[0.2, 2.0], [0.2, 2.9]])), "{out:?}");
        let short = vec![
            [[0.0, 0.0], [6.0, 0.0]],
            [[6.9, 0.0], [12.0, 0.0]],
            [[0.0, 0.2], [6.0, 0.2]],
            [[6.9, 0.2], [12.0, 0.2]],
            [[5.999, 0.0], [5.999, 0.2]],
            [[6.9, 0.0], [6.9, 0.2]],
        ];
        let out = close(&short, 0.002, 0.1, 6.0, 1.0);
        assert!(out.iter().any(|&l| near(l, [[6.0, 0.0], [6.9, 0.0]])), "{out:?}");
        assert!(out.iter().any(|&l| near(l, [[6.0, 0.2], [6.9, 0.2]])), "{out:?}");
    }

    fn near_tol(a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> bool {
        let same = |p: [f64; 2], q: [f64; 2]| super::super::dist(p, q) < 1e-6;
        (same(a[0], b[0]) && same(a[1], b[1])) || (same(a[0], b[1]) && same(a[1], b[0]))
    }
}
