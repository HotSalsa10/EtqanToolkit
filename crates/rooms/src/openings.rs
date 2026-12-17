//! Closing openings at the wall face.
//!
//! A wall's face is a line that stops at each door or arch and starts again
//! on the far side; its other face, a wall's thickness away, stops there too.
//! Where two pieces of one straight line face each other across a gap no
//! wider than the widest opening, the parallel face has a gap in the same
//! place, each end meets a line that turns off it (the jamb, or a wall), and
//! nothing crosses the gap, the gap is an opening: a line is added across it.
//! A jamb drawn only part of the way across the wall, in line with the end,
//! is a jamb still, and the rest of it is drawn in.
//! Not when the pieces beside it are no longer than the thickest wall and the
//! lines at its two ends run off opposite ways, each further than that: the
//! pieces are the edges of a jamb or a column in each of two walls, and the
//! gap lies across the room between them (a window in one and a door in the
//! other whose edges happen to line up). A wall's face runs on past its
//! openings, so a longer piece means the gap is in that wall.
//!
//! Breaks of a few centimetres in a straight line (drafting gaps, glazing
//! broken at its mullions) are joined whatever is around them. So is a wall
//! stopping a few centimetres short of another wall's face: both its faces
//! stop short of one line that runs across their ends, and each is carried on
//! to it.
//!
//! Then the doors drawn are read ([`at_doors`]): a door's swing says where an
//! opening is, which the lines of the walls alone can only suggest.

use std::collections::HashMap;

use crate::plan::Swing;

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

/// Lines across the openings that header lines mark between a wall's end
/// and the face of a wall across from it, where no jamb stands to pair the
/// end with (D04: a doorway from a wall's end down to the face of a wall
/// turning off). Header lines run along both the end's faces, from the end
/// to that face, dashed or not; most of the way, as dashes leave gaps. A
/// line goes from each face's end to the face across. Not where header
/// lines run between the faces too: those are a pattern's. Limits as for
/// [`close`].
pub(crate) fn headed(
    lines: &[[[f64; 2]; 2]],
    headers: &[[[f64; 2]; 2]],
    [tol, join, max, wall]: [f64; 4],
) -> Vec<[[f64; 2]; 2]> {
    if headers.is_empty() || lines.is_empty() {
        return Vec::new();
    }
    let grid = Grid::new(lines, max.max(tol * 10.0));
    let heads = Grid::new(headers, max.max(tol * 10.0));
    let dot = |a: [f64; 2], b: [f64; 2]| a[0] * b[0] + a[1] * b[1];
    // The parts of the way from `p` along `u`, `h` long, that header lines
    // run along, each from where along the way to where.
    let along = |p: [f64; 2], u: [f64; 2], h: f64| {
        let q = [p[0] + u[0] * h, p[1] + u[1] * h];
        let n = [-u[1], u[0]];
        let lo = [p[0].min(q[0]) - tol, p[1].min(q[1]) - tol];
        let hi = [p[0].max(q[0]) + tol, p[1].max(q[1]) + tol];
        let mut runs: Vec<(f64, f64)> = heads
            .near(lo, hi)
            .filter_map(|i| {
                let [a, b] = headers[i];
                let (ra, rb) = ([a[0] - p[0], a[1] - p[1]], [b[0] - p[0], b[1] - p[1]]);
                if dot(ra, n).abs() > 2.0 * tol || dot(rb, n).abs() > 2.0 * tol {
                    return None;
                }
                let (s, e) = (dot(ra, u).min(dot(rb, u)).max(0.0), dot(ra, u).max(dot(rb, u)).min(h));
                (e > s + tol).then_some((s, e))
            })
            .collect();
        runs.sort_by(|a, b| a.0.total_cmp(&b.0));
        runs
    };
    // The longest stretch of the way header lines run along, a dashed
    // line's dashes joined across gaps up to twice the shorter dash.
    //
    // A dashed line shorter than its linetype's pattern comes in as one dash
    // over two thirds of it, from where it was drawn: the pattern is fitted
    // a whole number of times, at least once, and ends in a gap (D23: 0.83
    // of a 1.25 m doorway). AutoCAD draws such a line whole. So one dash
    // alone, from one end of the way, over at least 0.6 of it, marks all of
    // it. Dashes joined, or one stopping short of both ends, are lines drawn
    // part way.
    let marked = |p: [f64; 2], u: [f64; 2], h: f64| {
        let mut best: f64 = 0.0;
        let mut run: Option<(f64, f64, f64, usize)> = None;
        for (s, e) in along(p, u, h) {
            run = match run {
                Some((rs, re, last, k)) if s - re <= tol.max(2.0 * last.min(e - s)) => {
                    Some((rs, re.max(e), e - s, k + 1))
                }
                _ => Some((s, e, e - s, 1)),
            };
            if let Some((rs, re, _, k)) = run {
                let whole = k == 1 && (rs <= tol || h - re <= tol) && re - rs >= 0.6 * h;
                best = best.max(if whole { h } else { re - rs });
            }
        }
        best
    };
    // Header lines between the faces of a wall's end too, along its way:
    // lines of a pattern (a floor's planks laid out along the walls), not a
    // header's.
    let between = |p: [f64; 2], u: [f64; 2], h: f64, q: [f64; 2]| {
        let n = [-u[1], u[0]];
        let side = dot([q[0] - p[0], q[1] - p[1]], n);
        let corners = [p, q, [p[0] + u[0] * h, p[1] + u[1] * h], [q[0] + u[0] * h, q[1] + u[1] * h]];
        let lo = corners.iter().fold([f64::INFINITY; 2], |m, c| [m[0].min(c[0]), m[1].min(c[1])]);
        let hi = corners.iter().fold([f64::NEG_INFINITY; 2], |m, c| [m[0].max(c[0]), m[1].max(c[1])]);
        heads.near(lo, hi).any(|i| {
            let [ra, rb] = headers[i].map(|x| [x[0] - p[0], x[1] - p[1]]);
            let (oa, ob) = (dot(ra, n) / side, dot(rb, n) / side);
            let (s, e) = (dot(ra, u).min(dot(rb, u)).max(0.0), dot(ra, u).max(dot(rb, u)).min(h));
            (0.1..=0.9).contains(&oa) && (0.1..=0.9).contains(&ob) && e > s + tol
        })
    };
    // Each end of a line that header lines run on from, as far as the first
    // wall across their way: the end, its way and how far.
    let mut ends: Vec<([f64; 2], [f64; 2], f64)> = Vec::new();
    for &[a, b] in lines {
        let len = super::dist(a, b);
        if len <= tol {
            continue;
        }
        for (p, q) in [(b, a), (a, b)] {
            let u = [(p[0] - q[0]) / len, (p[1] - q[1]) / len];
            // Header lines are few: look for one setting off from here first.
            if along(p, u, wall).is_empty() {
                continue;
            }
            // A line carrying on from here: the wall does too.
            let n = [-u[1], u[0]];
            let carries_on = grid.around(p, tol).any(|i| {
                let [rc, re] = lines[i].map(|x| [x[0] - p[0], x[1] - p[1]]);
                dot(rc, n).abs() <= tol
                    && dot(re, n).abs() <= tol
                    && dot(rc, u).min(dot(re, u)) <= tol
                    && dot(rc, u).max(dot(re, u)) > tol
            });
            if carries_on {
                continue;
            }
            if let Some(h) = grid.ray(lines, p, u, max, tol)
                && h > join
                && marked(p, u, h) >= 0.75 * h
            {
                ends.push((p, u, h));
            }
        }
    }
    // Both faces of a wall's end: level, a wall's thickness apart, header
    // lines along each as far, and the end drawn across from one to the
    // other. A wall stepping back turns at a corner: no end.
    let mut out = Vec::new();
    for (k, &(p, u, h)) in ends.iter().enumerate() {
        let n = [-u[1], u[0]];
        let paired = ends.iter().enumerate().any(|(m, &(q, v, g))| {
            let r = [q[0] - p[0], q[1] - p[1]];
            let apart = dot(r, n).abs();
            m != k
                && dot(u, v) > 1.0 - 1e-6
                && apart > 2.0 * tol
                && apart <= wall
                && dot(r, u).abs() <= join
                && (g - h).abs() <= join
                && grid.around(p, tol).any(|i| {
                    let [c, e] = lines[i];
                    let at = |x: [f64; 2], y: [f64; 2]| super::dist(x, y) <= tol;
                    (at(c, p) && at(e, q)) || (at(e, p) && at(c, q))
                })
                && !between(p, u, h, q)
        });
        if paired {
            out.push([p, [p[0] + u[0] * h, p[1] + u[1] * h]]);
        }
    }
    out
}

/// Lines whose directions differ by less than this (radians) are parallel.
const SAME_ANGLE: f64 = 1e-4;

/// A door's leaf is this wide, in metres.
pub(crate) const LEAF_M: [f64; 2] = [0.5, 1.6];

/// The lines of `loose` (single straight lines on layer "0") that are walls'
/// lines left on the default layer: longer than `tol`, shorter than
/// `longest` (a door's narrowest leaf), each end on an end of one of
/// `lines`, and one of the two a wall's end that nothing else meets (D03: a
/// partition's stub between a wall's face and a door's jamb, both its faces
/// on "0", joined the rooms either side through it). A line between two
/// corners already joined would only cut across them (a take-off's
/// outline), and is left. A line this short closes nothing anyone walks
/// through, so nothing listed as an opening to check goes silent. `max` is
/// the widest opening, as for [`close`]: the walls are looked up in cells
/// that size, no finer than the openings' own search, so no wall line is
/// left out of it and no finer index is built.
pub(crate) fn walls_on_zero(
    lines: &[[[f64; 2]; 2]],
    loose: &[[[f64; 2]; 2]],
    [tol, longest, max]: [f64; 3],
) -> Vec<[[f64; 2]; 2]> {
    let short: Vec<[[f64; 2]; 2]> =
        loose.iter().copied().filter(|&[a, b]| super::dist(a, b) > tol && super::dist(a, b) < longest).collect();
    if short.is_empty() || lines.is_empty() {
        return Vec::new();
    }
    let grid = Grid::new(lines, max.max(tol * 10.0));
    let meeting = |p: [f64; 2]| grid.around(p, tol).filter(move |&i| seg_dist(p, lines[i][0], lines[i][1]) <= tol);
    let at_end =
        |p: [f64; 2]| meeting(p).any(|i| super::dist(lines[i][0], p) <= tol || super::dist(lines[i][1], p) <= tol);
    let free = |p: [f64; 2]| meeting(p).count() == 1;
    short.into_iter().filter(|&[a, b]| at_end(a) && at_end(b) && (free(a) || free(b))).collect()
}

/// A swing's ends stand no further than this from the walls its door hangs
/// in, in metres: the depth of a frame.
const FRAME_M: f64 = 0.15;

/// `gaps`, the closing lines [`close`] found, set right by the doors drawn.
/// `metre` is a metre in drawing units; the rest as for [`close`].
///
/// A swing whose hinge and whose shutting end both stand at the walls hangs
/// in an opening. Only swings with their leaf drawn are read: the leaf says
/// which end of the arc the door shuts at ([`shuts_at`]). Two leaves that
/// shut on each other are one door, from hinge to hinge.
///
/// Where no closing line runs along the door yet, its opening is closed.
/// Where a wall ends at the door (a line no longer than the thickest wall,
/// the wall's faces running back from both its ends), a line is added from
/// each end of it, across the opening, to what stands on the far side. A
/// door between a wall's end and the face of another wall has no second piece
/// of line facing the first, so [`close`] never sees it. Where no wall ends
/// at the door, one line is added where it shuts, from wall to wall.
///
/// And a closing line that runs from a corner of one door's opening to a
/// corner of another's, across both doors, is taken away: the pieces it
/// joined are the two doors' jambs, in line with each other across the
/// corridor between them, not a wall's face.
pub(crate) fn at_doors(
    lines: &[[[f64; 2]; 2]],
    swings: &[Swing],
    mut gaps: Vec<[[f64; 2]; 2]>,
    [tol, join, max, wall, metre]: [f64; 5],
) -> Vec<[[f64; 2]; 2]> {
    if lines.is_empty() {
        return gaps;
    }
    let frame = FRAME_M * metre;
    let grid = Grid::new(lines, max.max(tol * 10.0));
    // Each leaf: its hinge, where it shuts, and how wide it is.
    let leaves: Vec<([f64; 2], [f64; 2], f64)> = swings
        .iter()
        .filter_map(|s| {
            let r = super::dist(s.hinge, s.ends[0]);
            let shut = shuts_at(lines, &grid, s, s.leaf?, frame);
            (LEAF_M[0] * metre..=LEAF_M[1] * metre).contains(&r).then_some((s.hinge, shut, r))
        })
        .collect();
    if leaves.is_empty() {
        return gaps;
    }
    let mut paired = vec![false; leaves.len()];
    let mut doors: Vec<[[f64; 2]; 2]> = Vec::new();
    for i in 0..leaves.len() {
        for j in i + 1..leaves.len() {
            if shut_on_each_other(leaves[i], leaves[j]) {
                (paired[i], paired[j]) = (true, true);
                doors.push([leaves[i].0, leaves[j].0]);
            }
        }
    }
    doors.extend(leaves.iter().zip(&paired).filter(|(_, p)| !**p).map(|(l, _)| [l.0, l.1]));

    // The lines closing each door, with the way the door runs; and the ones to add.
    let mut closing: Vec<([[f64; 2]; 2], [f64; 2])> = Vec::new();
    let mut new: Vec<[[f64; 2]; 2]> = Vec::new();
    for [p, q] in doors {
        let w = super::dist(p, q);
        let d = [(q[0] - p[0]) / w, (q[1] - p[1]) / w];
        // Closed already, where closing lines run along the door from side to side of it.
        let along_door = |g: &[[f64; 2]; 2]| runs_along(*g, [p, q], frame, wall);
        let mut found: Vec<[[f64; 2]; 2]> = gaps.iter().copied().filter(along_door).collect();
        if found.is_empty() {
            found = opening(lines, &grid, p, d, w, [tol, wall, frame]).unwrap_or_default();
            // Not where the wall's own outline runs on across the door.
            new.extend(found.iter().filter(|c| !grid.covers(lines, **c, tol)));
        }
        closing.extend(found.into_iter().map(|c| (c, d)));
    }
    gaps.retain(|g| {
        let len = super::dist(g[0], g[1]);
        if len <= join {
            return true;
        }
        let u = [(g[1][0] - g[0][0]) / len, (g[1][1] - g[0][1]) / len];
        // At a corner of a door's opening, and across that door.
        let at_jamb = |x: [f64; 2]| {
            closing.iter().any(|(c, d)| {
                (u[0] * d[1] - u[1] * d[0]).abs() > 0.5 && c.iter().any(|e| super::dist(*e, x) <= 2.0 * tol)
            })
        };
        !(at_jamb(g[0]) && at_jamb(g[1]))
    });
    for c in new {
        if !gaps.iter().any(|g| same(*g, c, tol)) {
            gaps.push(c);
        }
    }
    gaps
}

/// The spots where the closing lines rest on a guess, to show the user: the
/// lines closed with no door drawn, then the doors nothing closes.
///
/// A closing line is listed when a space lies on either side of it and no
/// door is drawn in it: it may be an archway, or it may be two walls' ends
/// that only happen to be in line, and then it cuts a room. A line on one
/// face of a wall looks through the opening for the space behind it. An
/// opening closed at both faces is listed once, small joins never.
///
/// A door is listed when it hangs at the walls and one space lies on both
/// sides of where it shuts, with no line drawn there: its opening was not
/// closed, and two rooms may be measured as one. Where the leaf is not drawn
/// either end of the swing may be where it shuts, and both must be so.
///
/// `space_at` names the space that holds a point, the first `rooms` of them
/// being the rooms. A spot with no room at it changes no room's measure and
/// is not listed.
pub(crate) fn doubts(
    lines: &[[[f64; 2]; 2]],
    swings: &[Swing],
    closures: &[[[f64; 2]; 2]],
    (space_at, rooms): (impl Fn([f64; 2]) -> Option<usize>, usize),
    [tol, join, max, wall, metre]: [f64; 5],
) -> [Vec<[[f64; 2]; 2]>; 2] {
    let grid = Grid::new(lines, max.max(tol * 10.0));
    let frame = FRAME_M * metre;
    let doors: Vec<&Swing> = swings
        .iter()
        .filter(|s| (LEAF_M[0] * metre..=LEAF_M[1] * metre).contains(&super::dist(s.hinge, s.ends[0])))
        .collect();
    // The spaces met going from `m` along `n`: as far as the thickest wall,
    // and no further than the first line drawn.
    let walk = |m: [f64; 2], n: [f64; 2]| -> Vec<Option<usize>> {
        let reach = grid.ray(lines, m, n, wall, tol).unwrap_or(wall);
        let at = |k: usize| (k as f64 + 0.5) * 0.1 * metre;
        (0..).map(at).take_while(|t| *t < reach).map(|t| space_at([m[0] + n[0] * t, m[1] + n[1] * t])).collect()
    };
    let across = |[a, b]: [[f64; 2]; 2]| {
        let len = super::dist(a, b);
        let (m, n) = ([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0], [-(b[1] - a[1]) / len, (b[0] - a[0]) / len]);
        [walk(m, n), walk(m, [-n[0], -n[1]])]
    };

    let mut no_door: Vec<[[f64; 2]; 2]> = Vec::new();
    for &c in closures {
        let len = super::dist(c[0], c[1]);
        // Too narrow to walk through: a gap in the drawing, rightly closed.
        if len <= join || len < LEAF_M[0] * metre {
            continue;
        }
        let [Some(a), Some(b)] = across(c).map(|side| side.into_iter().flatten().next()) else { continue };
        if a == b || a.min(b) >= rooms {
            continue;
        }
        // A door is drawn in it: it shuts along the closing line.
        let d = [(c[1][0] - c[0][0]) / len, (c[1][1] - c[0][1]) / len];
        let within = |p: [f64; 2]| {
            let v = [p[0] - c[0][0], p[1] - c[0][1]];
            let (t, off) = (v[0] * d[0] + v[1] * d[1], (v[0] * d[1] - v[1] * d[0]).abs());
            t >= -frame && t <= len + frame && off <= wall
        };
        let along = |h: [f64; 2], e: [f64; 2]| {
            within(e) && ((e[0] - h[0]) * d[0] + (e[1] - h[1]) * d[1]).abs() >= 0.95 * super::dist(h, e)
        };
        // Listed already at the wall's other face: a line beside this one.
        let beside = |o: &[[f64; 2]; 2]| {
            let m = [(o[0][0] + o[1][0]) / 2.0, (o[0][1] + o[1][1]) / 2.0];
            within(m)
                && ((o[1][0] - o[0][0]) * d[0] + (o[1][1] - o[0][1]) * d[1]).abs() >= 0.95 * super::dist(o[0], o[1])
        };
        // Hung in this opening: hinged on the closing line, or within the
        // wall's thickness, no space between the line and the hinge (a
        // doorway inside a wall is too small for one).
        let hung_in = |h: [f64; 2]| {
            let off = (h[0] - c[0][0]) * d[1] - (h[1] - c[0][1]) * d[0];
            off.abs() <= frame || space_at([h[0] - d[1] * off / 2.0, h[1] + d[0] * off / 2.0]).is_none()
        };
        let shuts_along = |s: &Swing| match s.leaf {
            Some(leaf) => {
                let shut = shuts_at(lines, &grid, s, leaf, frame);
                // A door wider than the opening its walls leave shuts past the
                // far jamb (D03: a 0.95 m leaf in a 0.75 m opening). Hung in
                // the opening, it is the door there when the line runs along
                // it, as [`at_doors`] takes it.
                along(s.hinge, shut) || (hung_in(s.hinge) && runs_along(c, [s.hinge, shut], frame, wall))
            }
            None => s.ends.iter().any(|e| along(s.hinge, *e)),
        };
        if !no_door.iter().any(beside) && !doors.iter().any(|s| within(s.hinge) && shuts_along(s)) {
            no_door.push(c);
        }
    }

    // What lies either side of a line a door may shut on: one room and no
    // line drawn (open), a line drawn right along it, or a way out of the room.
    #[derive(PartialEq)]
    enum Side {
        Open,
        Drawn,
        Closed,
    }
    let state = |line: [[f64; 2]; 2]| {
        let sides = across(line);
        // The room on the first side walked into: a line drawn right along
        // it on either side is the same.
        let first = sides.iter().flatten().next().copied().flatten();
        if sides.iter().flatten().any(|s| *s != first || s.is_none_or(|s| s >= rooms)) {
            Side::Closed
        } else if sides.iter().any(|s| s.is_empty()) {
            Side::Drawn
        } else {
            Side::Open
        }
    };
    let at_a_line = |p: [f64; 2]| grid.around(p, frame).any(|i| seg_dist(p, lines[i][0], lines[i][1]) <= frame);
    let mut door_open: Vec<[[f64; 2]; 2]> = Vec::new();
    for s in doors {
        if !at_a_line(s.hinge) {
            continue;
        }
        let open = match s.leaf {
            Some(leaf) => {
                let shut = shuts_at(lines, &grid, s, leaf, frame);
                at_a_line(shut)
                    && state([s.hinge, shut]) == Side::Open
                    && state([s.hinge, s.ends[leaf]]) != Side::Closed
            }
            None => s.ends.iter().any(|e| at_a_line(*e)) && s.ends.iter().all(|e| state([s.hinge, *e]) == Side::Open),
        };
        let at = [s.hinge, s.leaf.map_or(s.ends[0], |leaf| shuts_at(lines, &grid, s, leaf, frame))];
        // The two leaves of one door are one spot, and so is a door drawn
        // twice; doors side by side are spots of their own.
        let leaf = |[h, shut]: [[f64; 2]; 2]| (h, shut, super::dist(h, shut));
        let listed = |o: &[[f64; 2]; 2]| {
            shut_on_each_other(leaf(*o), leaf(at))
                || (super::dist(o[0], at[0]) <= frame && super::dist(o[1], at[1]) <= frame)
        };
        if open && !door_open.iter().any(listed) {
            door_open.push(at);
        }
    }
    [no_door, door_open]
}

/// Whether closing line `g` runs along the door from `p` to `q`, from side to
/// side of it: at least half as long as the door, in line with it, its ends
/// within a frame's depth of the door's ends and a wall's thickness of its
/// line.
fn runs_along(g: [[f64; 2]; 2], [p, q]: [[f64; 2]; 2], frame: f64, wall: f64) -> bool {
    let w = super::dist(p, q);
    let d = [(q[0] - p[0]) / w, (q[1] - p[1]) / w];
    let len = super::dist(g[0], g[1]);
    len >= 0.5 * w
        && ((g[1][0] - g[0][0]) * d[0] + (g[1][1] - g[0][1]) * d[1]).abs() >= 0.95 * len
        && g.iter().all(|e| {
            let v = [e[0] - p[0], e[1] - p[1]];
            let (t, off) = (v[0] * d[0] + v[1] * d[1], (v[0] * d[1] - v[1] * d[0]).abs());
            t >= -frame && t <= w + frame && off <= wall
        })
}

/// Whether two leaves, each its hinge, where it shuts and its width, are the
/// two leaves of one door: they shut on each other, in line.
fn shut_on_each_other((h, s, r): ([f64; 2], [f64; 2], f64), (h2, s2, r2): ([f64; 2], [f64; 2], f64)) -> bool {
    super::dist(s, s2) <= 0.1 * (r + r2)
        && ((s[0] - h[0]) * (h2[0] - s2[0]) + (s[1] - h[1]) * (h2[1] - s2[1])) / (r * r2) >= 0.95
}

/// Where a door shuts whose leaf is drawn at end `leaf` of its swing: at the
/// other end of the arc. Some draw the leaf wide open and only a part of its
/// swing, so where that end stands clear of every line, and a quarter turn
/// from the leaf does not, the door shuts there.
fn shuts_at(lines: &[[[f64; 2]; 2]], grid: &Grid, s: &Swing, leaf: usize, frame: f64) -> [f64; 2] {
    let (h, open, end) = (s.hinge, s.ends[leaf], s.ends[1 - leaf]);
    let at_a_line = |p: [f64; 2]| grid.around(p, frame).any(|i| seg_dist(p, lines[i][0], lines[i][1]) <= frame);
    let v = [open[0] - h[0], open[1] - h[1]];
    let side = (v[0] * (end[1] - h[1]) - v[1] * (end[0] - h[0])).signum();
    let turned = [h[0] - v[1] * side, h[1] + v[0] * side];
    if !at_a_line(end) && at_a_line(turned) { turned } else { end }
}

/// The same line, either way round.
fn same(a: [[f64; 2]; 2], b: [[f64; 2]; 2], tol: f64) -> bool {
    let near = |x: [f64; 2], y: [f64; 2]| super::dist(x, y) <= 2.0 * tol;
    (near(a[0], b[0]) && near(a[1], b[1])) || (near(a[0], b[1]) && near(a[1], b[0]))
}

/// A wall's end at a door: how far it stands from the door's end, and its two
/// corners, each with the way the wall's face runs back from it.
type WallEnd = (f64, [([f64; 2], [f64; 2]); 2]);

/// The lines that close the opening of a door hung at `p`, `w` wide along
/// `d`. `None` where it hangs in no opening: an end of it stands away from
/// the walls, or something stands in its way.
fn opening(
    lines: &[[[f64; 2]; 2]],
    grid: &Grid,
    p: [f64; 2],
    d: [f64; 2],
    w: f64,
    [tol, wall, frame]: [f64; 3],
) -> Option<Vec<[[f64; 2]; 2]>> {
    let q = [p[0] + d[0] * w, p[1] + d[1] * w];
    let mut out: Vec<[[f64; 2]; 2]> = Vec::new();
    // At each end, `away` is the way the wall runs back from the opening.
    for (x, away) in [(p, [-d[0], -d[1]]), (q, d)] {
        let mut jamb = false;
        // The wall's end nearest the door's end.
        let mut end: Option<WallEnd> = None;
        for i in grid.around(x, frame) {
            let [a, b] = lines[i];
            let len = super::dist(a, b);
            let off = seg_dist(x, a, b);
            // A wall's face taking up again from beside the door's end, with
            // no end drawn across it (D08: a glass panel beside the door,
            // drawn as lines along the wall): a jamb too.
            let resumes = [(a, b), (b, a)].iter().any(|&(e, o)| {
                let (v, r) = ([e[0] - x[0], e[1] - x[1]], [o[0] - e[0], o[1] - e[1]]);
                let across = (v[0] * d[1] - v[1] * d[0]).abs();
                len > tol
                    && (r[0] * d[1] - r[1] * d[0]).abs() <= 0.05 * len
                    && (v[0] * away[0] + v[1] * away[1]).abs() <= frame
                    && across <= wall
                    && r[0] * away[0] + r[1] * away[1] > 0.0
            });
            if resumes {
                jamb = true;
                continue;
            }
            if len <= tol || ((b[0] - a[0]) * d[1] - (b[1] - a[1]) * d[0]).abs() / len <= 0.5 || off > frame {
                continue;
            }
            jamb = true;
            // The way each face runs back from the opening, as drawn: the
            // door's own line may be a hair off the wall's.
            let faces = [a, b].map(|e| grid.face(lines, e, away, tol));
            if let (true, [Some(fa), Some(fb)]) = (len <= wall && end.is_none_or(|(o, _)| off < o), faces) {
                end = Some((off, [(a, fa), (b, fb)]));
            }
        }
        if !jamb {
            return None;
        }
        let Some((_, corners)) = end else { continue };
        let reach = corners.map(|(e, back)| {
            let way = [-back[0], -back[1]];
            let across = grid.ray(lines, e, way, w + 2.0 * frame, tol);
            let face = grid.resumes(lines, e, way, w + 2.0 * frame, tol);
            across.into_iter().chain(face).min_by(f64::total_cmp)
        });
        if reach.iter().flatten().any(|t| *t < 0.5 * w) {
            return None;
        }
        // Across the opening stands one jamb or one face, as far from both
        // of the wall's faces. Not so from the side of a pier beside the
        // door, which is no wall's end: its far corner looks into the room.
        if let [Some(t0), Some(t1)] = reach
            && (t0 - t1).abs() > 4.0 * tol
        {
            continue;
        }
        for ((e, back), t) in corners.into_iter().zip(reach) {
            let Some(t) = t else { continue };
            let c = [e, [e[0] - back[0] * t, e[1] - back[1] * t]];
            if !out.iter().any(|o| same(*o, c, tol)) {
                out.push(c);
            }
        }
    }
    if !out.is_empty() {
        return Some(out);
    }
    // A line drawn from side to side of the door closes it already: a wall's
    // outline can run on across its door.
    let drawn_across = |i: usize| {
        let [a, b] = lines[i];
        let at = |e: [f64; 2]| {
            let v = [e[0] - p[0], e[1] - p[1]];
            (v[0] * d[0] + v[1] * d[1], (v[0] * d[1] - v[1] * d[0]).abs())
        };
        let ((ta, off_a), (tb, off_b)) = (at(a), at(b));
        off_a <= wall && off_b <= wall && ta.min(tb) <= frame && ta.max(tb) >= w - frame
    };
    if grid
        .near([p[0].min(q[0]) - wall, p[1].min(q[1]) - wall], [p[0].max(q[0]) + wall, p[1].max(q[1]) + wall])
        .any(drawn_across)
    {
        return Some(Vec::new());
    }
    // No wall ends here: the door shuts from one wall's face to another's.
    let m = [p[0] + d[0] * w / 2.0, p[1] + d[1] * w / 2.0];
    let reach = w / 2.0 + frame;
    let back = grid.ray(lines, m, [-d[0], -d[1]], reach, tol)?;
    let on = grid.ray(lines, m, d, reach, tol)?;
    let least = w / 2.0 - frame;
    (back >= least && on >= least)
        .then(|| vec![[[m[0] - d[0] * back, m[1] - d[1] * back], [m[0] + d[0] * on, m[1] + d[1] * on]]])
}

/// How much of a gap in one face of a wall the gap in the other face covers,
/// at least, where the two are an opening through the wall. Jambs may be
/// rebated, splayed or askew, so not all of it; but a gap facing a face drawn
/// solid along a third of it or more leads into that face, not through a
/// wall: two columns' edges level across a room, a little before its end wall
/// with a door or a window in it (D01's G-19, G-21 and a bedroom).
const OPEN: f64 = 2.0 / 3.0;

/// A line in a parallel group: its offset across, where it starts and ends
/// along, and its drawn ends at the start and at the end.
type Span = (f64, f64, f64, [f64; 2], [f64; 2]);

/// A gap in a straight line: its offset, from and to along, the longer of
/// the two pieces of the line beside it, the pieces' ends either side,
/// whether each piece has another gap beyond it, open (one of a row of
/// posts), where each piece runs along, its far ends, and where the face
/// beside each end starts, through drafting breaks.
type Gap = (f64, f64, f64, f64, [[f64; 2]; 2], [bool; 2], [(f64, f64); 2], [[f64; 2]; 2], [[f64; 2]; 2]);

/// The end of a piece of line a few centimetres short of a line across its
/// way: the line's offset, the end's place along it, whether the piece runs
/// out forward, the end, and where its way meets the line across.
type ShortEnd = (f64, f64, bool, [f64; 2], [f64; 2]);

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
    let mut solid: Vec<(f64, f64, f64)> = Vec::new();
    let mut short: Vec<ShortEnd> = Vec::new();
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
        solid.extend(pieces.iter().map(|p| (offset, p.0, p.1)));
        for &(s, e, start, end) in &pieces {
            for (t, on, p) in [(s, false, start), (e, true, end)] {
                let way = if on { d } else { [-d[0], -d[1]] };
                if let Some(h) = grid.ray(lines, p, way, join, tol) {
                    short.push((offset, t, on, p, [p[0] + way[0] * h, p[1] + way[1] * h]));
                }
            }
        }
        let gap_after = |k: usize| k + 1 < pieces.len() && pieces[k + 1].0 - pieces[k].1 <= max;
        // A gap a wall runs across is no gap between the posts of a screen:
        // a party wall between two columns, one in each room. A line that
        // only meets the gap's end, a post's own edge drawn a hair past the
        // face (D07: 0.4 mm on one copy of a floor, short on the other),
        // runs across nothing.
        let at = |t: f64| [d[0] * t + n[0] * offset, d[1] * t + n[1] * offset];
        let open = |k: usize| {
            let (p, q) = (at(pieces[k].1 + tol), at(pieces[k + 1].0 - tol));
            let (lo, hi) = ([p[0].min(q[0]), p[1].min(q[1])], [p[0].max(q[0]), p[1].max(q[1])]);
            !grid.near(lo, hi).any(|i| proper_cross(p, q, lines[i][0], lines[i][1]))
        };
        let posts = |k: usize| gap_after(k) && open(k);
        // Where the face beside a gap starts, through drafting breaks.
        let run_from = |mut j: usize| {
            while j > 0 && pieces[j].0 - pieces[j - 1].1 <= join {
                j -= 1;
            }
            pieces[j].2
        };
        let run_to = |mut j: usize| {
            while j + 1 < pieces.len() && pieces[j + 1].0 - pieces[j].1 <= join {
                j += 1;
            }
            pieces[j].3
        };
        for (k, w) in pieces.windows(2).enumerate() {
            if gap_after(k) {
                let row = [k > 0 && posts(k - 1), posts(k + 1)];
                let spans = [(w[0].0, w[0].1), (w[1].0, w[1].1)];
                gaps.push((
                    offset,
                    w[0].1,
                    w[1].0,
                    (w[0].1 - w[0].0).max(w[1].1 - w[1].0),
                    [w[0].3, w[1].2],
                    row,
                    spans,
                    [w[0].2, w[1].3],
                    [run_from(k), run_to(k + 1)],
                ));
            }
        }
        i = j;
    }

    // Gaps sorted by offset, so a wall's other face is a short search away.
    let drawn: &[Span] = &spans;
    for (k, &(offset, from, to, piece, ends, row, spans, far, run)) in gaps.iter().enumerate() {
        let width = to - from;
        if width <= join {
            out.push(ends);
            continue;
        }
        // A column standing on its own, from one face to the other, is no
        // wall's end: lined up with a column in a wall, it leaves no opening
        // between (D02's stair landing). Posts in a row are a screen's or a
        // colonnade's, and the gaps between them are openings still (D02's
        // glass screen). How far across each such column reaches:
        let free: Vec<(f64, f64)> = (0..2)
            .filter(|&i| !row[i])
            .filter_map(|i| grid.standing_free(lines, ends[i], wall, tol))
            .map(|pts| pts.iter().fold((f64::MAX, f64::MIN), |(lo, hi), &p| (lo.min(dot(p, n)), hi.max(dot(p, n)))))
            .collect();
        let paired = gaps.iter().enumerate().filter(|&(m, &(o, f, t, _, _, _, other, _, _))| {
            let apart = (o - offset).abs();
            let overlap = to.min(t) - from.max(f);
            // How far the pieces beside each end run along each other on the
            // two faces: a wall carried on past that end has both.
            let facing = [0, 1].map(|i| spans[i].1.min(other[i].1) - spans[i].0.max(other[i].0));
            // A wall's face between the two, drawn as one line along both
            // gaps and on past them further than a wall is thick: the gaps
            // lead into that wall from either side, not through one wall
            // (D03: a nib beside a wash room's door and a wall's end on the
            // living room's side, 0.4 m apart; columns standing proud of a
            // double wall's two faces). Glass in a window runs jamb to jamb,
            // and drawn in line with a wall's line it is still a line of its
            // own (D01). The lines are in order of offset, so only those
            // between are read.
            let walled = || {
                let (lo, hi) = (from.max(f), to.min(t));
                drawn[drawn.partition_point(|x| x.0 <= offset.min(o))..]
                    .iter()
                    .take_while(|x| x.0 < offset.max(o))
                    .any(|&(_, s, e, _, _)| s <= lo + tol && e >= hi - tol && (lo - s).max(e - hi) > wall)
            };
            m != k
                && apart > 2.0 * tol
                && apart <= wall
                && overlap >= OPEN * width
                && !walled()
                && !free.iter().any(|&(lo, hi)| lo <= offset.min(o) + join && hi >= offset.max(o) - join)
                && !across_a_room(
                    grid,
                    lines,
                    [ends, far, run],
                    [n[0] * (o - offset).signum(), n[1] * (o - offset).signum()],
                    facing,
                    [piece, apart, wall, join, tol],
                )
        });
        // The wall's other face: the nearest one with a gap there.
        let other = paired.map(|(_, g)| g.0).min_by(|a, b| (a - offset).abs().total_cmp(&(b - offset).abs()));
        let Some(other) = other else {
            // A face with a hole and no jamb at either end, and the wall's
            // other face drawn solid behind it: the line was cut where
            // something is drawn over the wall (D01: a stair's handrail,
            // drawn as a fill). Mend it, or the room runs on inside the wall.
            let [p, q] = ends;
            let behind = solid.iter().any(|&(o, s, e)| {
                let apart = (o - offset).abs();
                apart > 2.0 * tol && apart <= wall && s <= from + tol && e >= to - tol
            });
            if behind
                && !grid.turns_off(lines, p, d, tol)
                && !grid.turns_off(lines, q, d, tol)
                && !grid.crosses(lines, p, q, tol)
            {
                out.push([p, q]);
            }
            continue;
        };
        let [p, q] = ends;
        let toward = [n[0] * (other - offset).signum(), n[1] * (other - offset).signum()];
        // Each end's jamb: none to draw in, the part to draw in, or no jamb.
        let jamb = |e: [f64; 2]| {
            if grid.turns_off(lines, e, d, tol) {
                Some(None)
            } else {
                grid.jamb_part_way(lines, e, d, toward, (other - offset).abs(), tol).map(|m| Some([e, m]))
            }
        };
        if let (Some(at_p), Some(at_q)) = (jamb(p), jamb(q))
            && !grid.crosses(lines, p, q, tol)
        {
            out.push([p, q]);
            out.extend(at_p.into_iter().chain(at_q));
        }
    }

    // A wall that stops a few centimetres short of another wall's face meets
    // it: its two faces end level and short of one line drawn across both
    // their ends (D29: a partition between two cubicles drawn 47 mm short of
    // the outer wall, which joined the two through the slot and lost both).
    // The faces are further apart than three quarters of `join` and no
    // further than the thickest wall: thinner is a door's leaf or a frame,
    // which stops short of its swing's arc. The line across is a wall's face:
    // as long as the thickest wall is thick and running on past both faces.
    // A line on its own stopping short (a step's edge, say) is left as drawn.
    let face_across = |a: [f64; 2], b: [f64; 2], apart: f64| {
        grid.near(a, b).any(|i| {
            let [c, e] = lines[i];
            let len = super::dist(c, e);
            let u = [(e[0] - c[0]) / len, (e[1] - c[1]) / len];
            let along = |x: [f64; 2]| (x[0] - c[0]) * u[0] + (x[1] - c[1]) * u[1];
            let (lo, hi) = (along(a).min(along(b)), along(a).max(along(b)));
            len >= wall && seg_dist(a, c, e) <= tol && seg_dist(b, c, e) <= tol && lo > apart && len - hi > apart
        })
    };
    for &(offset, t, on, p, hit) in &short {
        let from = short.partition_point(|s| s.0 < offset - wall);
        let meets = short[from..].iter().take_while(|s| s.0 <= offset + wall).any(|&(o, u, way, _, at)| {
            let apart = (o - offset).abs();
            way == on && apart > 0.75 * join && (u - t).abs() <= join && face_across(hit, at, apart)
        });
        if meets {
            out.push([p, hit]);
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
///
/// Or at both ends a line runs through: back and on past that face, further
/// than lines are joined across (`join`), and one of the two ways further
/// than the thickest wall. A jamb stops at its wall's faces, so those lines
/// are the room's two sides again, with nothing standing out of them: the
/// short pieces lie inside the walls, as the edges of two columns set flush
/// in opposite walls do (D01's bedrooms). "On past that face" is measured
/// from the face too, where nothing is drawn between the two.
///
/// Not so where a line runs through at one end, with nothing of a wall
/// carried on past it on both faces (the pieces beside that end don't run
/// along each other, `facing`), and nothing runs back at the other end: two
/// ends lined up by chance across one open floor (D22: a window's pier, the
/// short piece inside the wall it stands in, lined up with a lift's corner
/// 5 m off across the living space).
///
/// Nor where an end is a doorway: the wall the gap runs up to has an
/// opening the band's width through both its faces there (to the pieces'
/// `far` ends), and the short pieces are its jambs' returns. At the other
/// end a line runs through, or it is a doorway too (D04's lift: its door's
/// jambs level with a column's edges in the wall across the shaft).
///
/// Nor where at both ends a line runs back, away from the face it pairs
/// with, further than the face beside that end runs (through drafting
/// breaks, `run`), and none runs toward that face, at the end or where that
/// face starts: the pieces are the edges of walls turning away, the lines
/// running back their faces, and no wall's end stands there. Two walls of a
/// corridor whose doors' jambs line up across it, a wall's thickness from
/// another wall's door (D09: a lobby between three doors, cut out of the
/// living room). A short wall's own end turns off shorter than the wall
/// runs, and still ends an opening (D04: a lobby's doorway from a stub);
/// a nib standing out less than it is thick starts where its wall's face
/// runs on toward the face it pairs with, and ends one too.
///
/// And where the faces are no further apart than `join`, long lines beside
/// the gap are no wall's faces but an expansion joint's: two lines a few
/// centimetres apart through the building, which the room's walls stop at
/// and run on past. With lines running through at both ends, the gap is a
/// room crossing the joint (D02's corridor).
fn across_a_room(
    grid: &Grid,
    lines: &[[[f64; 2]; 2]],
    [ends, far, run]: [[[f64; 2]; 2]; 3],
    toward: [f64; 2],
    facing: [f64; 2],
    [piece, apart, wall, join, tol]: [f64; 5],
) -> bool {
    // Faces no further apart than `join` are no wall: an expansion joint,
    // two lines a few centimetres apart through the building's depth.
    if piece > wall && apart > join {
        return false;
    }
    // How far a line runs on past the paired face, measured from that face
    // too: at an expansion joint the room's side walls stop at both of the
    // joint's faces, with nothing drawn between them.
    let reach = |e: [f64; 2]| {
        let (back, on) = grid.reach(lines, e, toward, tol);
        let past = [e[0] + toward[0] * apart, e[1] + toward[1] * apart];
        (back, (on - apart).max(grid.reach(lines, past, toward, tol).1))
    };
    let [(back0, on0), (back1, on1)] = ends.map(reach);
    let through = |back: f64, on: f64| back.min(on) > join && back.max(on) > wall;
    // A joint: the room's walls run on past it on both sides.
    if piece > wall {
        return through(back0, on0) && through(back1, on1);
    }
    let (t0, t1) = (through(back0, on0), through(back1, on1));
    let turns_away = |i: usize, back: f64| {
        back > join.max(super::dist(ends[i], run[i]))
            && grid.reach(lines, ends[i], toward, tol).1 <= tol
            && grid.reach(lines, run[i], toward, tol).1 <= tol
    };
    if turns_away(0, back0) && turns_away(1, back1) {
        return true;
    }
    let hole = |e: [f64; 2]| {
        let past = [e[0] + toward[0] * apart, e[1] + toward[1] * apart];
        let ((back, on), (back_p, on_p)) = (grid.reach(lines, e, toward, tol), grid.reach(lines, past, toward, tol));
        on <= tol
            && back_p <= tol
            && back > 4.0 * tol
            && on_p > 4.0 * tol
            && grid.resumes(lines, e, toward, apart - tol, tol).is_none()
    };
    let doorway = |i: usize| hole(ends[i]) && hole(far[i]);
    let at_doorway = apart > join && super::dist(ends[0], ends[1]) > 2.0 * join && {
        let (d0, d1) = (doorway(0), doorway(1));
        (d0 && (d1 || back1.min(on1) > join)) || (d1 && (d0 || back0.min(on0) > join))
    };
    at_doorway
        || (back0 > wall && on1 > wall)
        || (back1 > wall && on0 > wall)
        || (t0 && t1)
        || (t0 && back1 <= tol && facing[0] <= tol)
        || (t1 && back0 <= tol && facing[1] <= tol)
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

    /// The ends of the lines at `p`, when they, with every line that meets
    /// or crosses them and so on, make an outline no more than `size` across
    /// either way: a column standing on its own, where a wall's end would run
    /// on into the wall.
    fn standing_free(&self, lines: &[[[f64; 2]; 2]], p: [f64; 2], size: f64, tol: f64) -> Option<Vec<[f64; 2]>> {
        let mut seen: Vec<usize> =
            self.around(p, tol).filter(|&i| seg_dist(p, lines[i][0], lines[i][1]) <= tol).collect();
        if seen.is_empty() {
            return None;
        }
        let (mut lo, mut hi) = (p, p);
        let mut k = 0;
        while k < seen.len() {
            let [a, b] = lines[seen[k]];
            for e in [a, b] {
                (lo, hi) = ([lo[0].min(e[0]), lo[1].min(e[1])], [hi[0].max(e[0]), hi[1].max(e[1])]);
            }
            if hi[0] - lo[0] > size || hi[1] - lo[1] > size || seen.len() > 64 {
                return None;
            }
            let meets = |[c, e]: [[f64; 2]; 2]| {
                seg_dist(c, a, b) <= tol
                    || seg_dist(e, a, b) <= tol
                    || seg_dist(a, c, e) <= tol
                    || seg_dist(b, c, e) <= tol
            };
            let box_ = ([a[0].min(b[0]) - tol, a[1].min(b[1]) - tol], [a[0].max(b[0]) + tol, a[1].max(b[1]) + tol]);
            for j in self.near(box_.0, box_.1) {
                if !seen.contains(&j) && (meets(lines[j]) || proper_cross(a, b, lines[j][0], lines[j][1])) {
                    seen.push(j);
                }
            }
            k += 1;
        }
        Some(seen.iter().flat_map(|&i| lines[i]).collect())
    }

    /// Where a jamb drawn only part of the way across the wall from `p`
    /// starts: a line not parallel to `d`, in line with `p`, and between the
    /// face and the other face, `depth` away `toward` it. D25, and two copies of the same plan in
    /// D01, draw the sides of the two columns beside an opening from 0.4 and
    /// 0.52 m in, of 0.7; D01's other copies draw them in full.
    fn jamb_part_way(
        &self,
        lines: &[[[f64; 2]; 2]],
        p: [f64; 2],
        d: [f64; 2],
        toward: [f64; 2],
        depth: f64,
        tol: f64,
    ) -> Option<[f64; 2]> {
        // A jamb at 30° to the face reaches less than twice the wall's depth along it.
        let r = 2.0 * depth + tol;
        let into = |e: [f64; 2]| (e[0] - p[0]) * toward[0] + (e[1] - p[1]) * toward[1];
        self.near([p[0] - r, p[1] - r], [p[0] + r, p[1] + r])
            .filter_map(|i| {
                let [a, b] = lines[i];
                let len = super::dist(a, b);
                if len <= 2.0 * tol {
                    return None;
                }
                let u = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
                let in_line = ((p[0] - a[0]) * u[1] - (p[1] - a[1]) * u[0]).abs() <= tol;
                let start = if into(a) <= into(b) { a } else { b };
                let (from, to) = (into(start), into(a).max(into(b)));
                ((u[0] * d[1] - u[1] * d[0]).abs() > 0.5 && in_line && to.min(depth) - from.max(0.0) > 2.0 * tol)
                    .then_some(start)
            })
            .min_by(|a, b| into(*a).total_cmp(&into(*b)))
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
    /// (against `n`) and on from it (along `n`). A line that carries on where
    /// another stops is the same line drawn in pieces, and is followed.
    fn reach(&self, lines: &[[[f64; 2]; 2]], p: [f64; 2], n: [f64; 2], tol: f64) -> (f64, f64) {
        let (mut back, mut on) = (0.0f64, 0.0f64);
        loop {
            let (was_back, was_on) = (back, on);
            for at in [-was_back, was_on] {
                let q = [p[0] + n[0] * at, p[1] + n[1] * at];
                for i in self.around(q, tol) {
                    let [a, b] = lines[i];
                    let len = super::dist(a, b);
                    let along = ((b[0] - a[0]) * n[0] + (b[1] - a[1]) * n[1]).abs() / len.max(f64::MIN_POSITIVE);
                    if len <= tol || along < 0.9 || seg_dist(q, a, b) > tol {
                        continue;
                    }
                    for e in [a, b] {
                        let t = (e[0] - p[0]) * n[0] + (e[1] - p[1]) * n[1];
                        back = back.max(-t);
                        on = on.max(t);
                    }
                }
            }
            if back <= was_back + tol && on <= was_on + tol {
                return (back, on);
            }
        }
    }

    /// The way the longest line through `p` runs on from it, among the lines
    /// that run about along `n`: a wall's face running back from its end.
    /// `None` where no line runs on from `p` that way.
    fn face(&self, lines: &[[[f64; 2]; 2]], p: [f64; 2], n: [f64; 2], tol: f64) -> Option<[f64; 2]> {
        let mut best: Option<(f64, [f64; 2])> = None;
        for i in self.around(p, tol) {
            let [a, b] = lines[i];
            let len = super::dist(a, b);
            if len <= tol || seg_dist(p, a, b) > tol {
                continue;
            }
            let mut u = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
            if u[0] * n[0] + u[1] * n[1] < 0.0 {
                u = [-u[0], -u[1]];
            }
            // How far the line runs on from `p` that way.
            let on = [a, b].iter().map(|e| (e[0] - p[0]) * u[0] + (e[1] - p[1]) * u[1]).fold(0.0, f64::max);
            if u[0] * n[0] + u[1] * n[1] >= 0.9 && on > 4.0 * tol && best.is_none_or(|(o, _)| on > o) {
                best = Some((on, u));
            }
        }
        best.map(|(_, u)| u)
    }

    /// A line is drawn all the way along `c`.
    fn covers(&self, lines: &[[[f64; 2]; 2]], c: [[f64; 2]; 2], tol: f64) -> bool {
        self.near(c[0], c[1]).any(|i| {
            let [a, b] = lines[i];
            seg_dist(c[0], a, b) <= tol && seg_dist(c[1], a, b) <= tol
        })
    }

    /// How far from `p`, going along `e`, the first line across that way
    /// lies, when one lies within `max`. Lines through `p` don't count.
    fn ray(&self, lines: &[[[f64; 2]; 2]], p: [f64; 2], e: [f64; 2], max: f64, tol: f64) -> Option<f64> {
        let q = [p[0] + e[0] * max, p[1] + e[1] * max];
        let cross = |a: [f64; 2], b: [f64; 2]| a[0] * b[1] - a[1] * b[0];
        self.near([p[0].min(q[0]) - tol, p[1].min(q[1]) - tol], [p[0].max(q[0]) + tol, p[1].max(q[1]) + tol])
            .filter_map(|i| {
                let [a, b] = lines[i];
                let ab = [b[0] - a[0], b[1] - a[1]];
                let len = ab[0].hypot(ab[1]);
                let den = cross(e, ab);
                // A line along the ray is not across it.
                if len <= tol || den.abs() <= 0.2 * len {
                    return None;
                }
                let ap = [a[0] - p[0], a[1] - p[1]];
                let (t, s) = (cross(ap, ab) / den, cross(ap, e) / den * len);
                (t > tol && t <= max && s >= -tol && s <= len + tol).then_some(t)
            })
            .min_by(f64::total_cmp)
    }

    /// How far from `p` along `e`, no further than `max`, a line drawn in
    /// line with the way starts: where a wall's face takes up again.
    fn resumes(&self, lines: &[[[f64; 2]; 2]], p: [f64; 2], e: [f64; 2], max: f64, tol: f64) -> Option<f64> {
        let q = [p[0] + e[0] * max, p[1] + e[1] * max];
        self.near([p[0].min(q[0]) - tol, p[1].min(q[1]) - tol], [p[0].max(q[0]) + tol, p[1].max(q[1]) + tol])
            .filter_map(|i| {
                let [a, b] = lines[i];
                let at = |x: [f64; 2]| {
                    let v = [x[0] - p[0], x[1] - p[1]];
                    (v[0] * e[0] + v[1] * e[1], (v[0] * e[1] - v[1] * e[0]).abs())
                };
                let ((ta, oa), (tb, ob)) = (at(a), at(b));
                let t = ta.min(tb);
                (oa <= tol && ob <= tol && t > tol && t <= max).then_some(t)
            })
            .min_by(f64::total_cmp)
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
            // The bottom wall's face, which the side walls stand on.
            [[-0.2, 0.0], [4.2, 0.0]],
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

    /// A room 4 m wide and 5 long between 0.2 walls, with a column 0.2 by 0.6
    /// in each side wall, 0.4 below the top wall. The columns stand `out` of
    /// the walls' faces into the room. Flush (`out` 0), the left wall's face
    /// is drawn in pieces that stop at the column, the right one as one line.
    fn columns_in_opposite_walls(out: f64) -> Vec<[[f64; 2]; 2]> {
        let mut lines = vec![
            // Outer faces, then the top and bottom walls' inner ones.
            [[-0.2, -0.2], [-0.2, 5.2]],
            [[4.2, -0.2], [4.2, 5.2]],
            [[-0.2, -0.2], [4.2, -0.2]],
            [[-0.2, 5.2], [4.2, 5.2]],
            [[0.0, 0.0], [4.0, 0.0]],
            [[0.0, 5.0], [4.0, 5.0]],
            // The left wall's inner face, below and above the column.
            [[0.0, 0.0], [0.0, 3.999]],
            [[0.0, 4.601], [0.0, 5.0]],
        ];
        if out > 0.0 {
            lines.extend([[[4.0, 0.0], [4.0, 4.0]], [[4.0, 4.6], [4.0, 5.0]]]);
        } else {
            lines.push([[4.0, 0.0], [4.0, 5.0]]);
        }
        // The columns: two edges across the wall and the one facing the room.
        for y in [4.0, 4.6] {
            lines.extend([[[-0.2, y], [out, y]], [[4.0 - out, y], [4.2, y]]]);
        }
        lines.extend([[[out, 4.0], [out, 4.6]], [[4.0 - out, 4.0], [4.0 - out, 4.6]]]);
        lines
    }

    #[test]
    fn columns_flush_in_opposite_walls_do_not_cut_the_room() {
        let across =
            |out: &[[[f64; 2]; 2]]| out.iter().any(|&[p, q]| (p[1] - q[1]).abs() < 1e-9 && (p[0] - q[0]).abs() > 3.0);
        let flush = close(&columns_in_opposite_walls(0.0), 0.002, 0.1, 6.0, 1.0);
        assert!(!across(&flush), "{flush:?}");
        // Standing out of the walls, they are an opening's two sides.
        let nibs = close(&columns_in_opposite_walls(0.15), 0.002, 0.1, 6.0, 1.0);
        assert!(nibs.iter().any(|&l| near(l, [[0.15, 4.0], [3.85, 4.0]])), "{nibs:?}");
        assert!(nibs.iter().any(|&l| near(l, [[0.15, 4.6], [3.85, 4.6]])), "{nibs:?}");
    }

    #[test]
    fn a_column_flush_in_one_wall_and_one_standing_out_are_still_closed_between() {
        // The left column flush with its wall's face, the right one standing
        // 0.15 out: a line runs through at the left end and nothing runs back
        // at the right, but the column's edges carry on past the left end on
        // both faces, so these are no ends lined up by chance.
        let lines: Vec<[[f64; 2]; 2]> = columns_in_opposite_walls(0.15)
            .into_iter()
            .map(|l| l.map(|p| if p[0] == 0.15 && (4.0..=4.6).contains(&p[1]) { [0.0, p[1]] } else { p }))
            .collect();
        let out = close(&lines, 0.002, 0.1, 6.0, 1.0);
        for y in [4.0, 4.6] {
            assert!(
                out.iter()
                    .any(|&[p, q]| (p[1] - y).abs() < 1e-9 && (q[1] - y).abs() < 1e-9 && (p[0] - q[0]).abs() > 3.0),
                "{out:?}"
            );
        }
    }

    /// A room's left wall, 0.2 thick (faces x = 0.1 and 0.3, y = 0.15 to 6),
    /// with a bottom wall crossing it and standing out 0.1 either side (x = 0
    /// to 0.4, y = 0 to 0.15), a nib at y = 1.95 to 2.1 out to a door's jamb
    /// at x = 0.4, and another wall's end at x = 0 (y = 5.5 to 5.65) on the
    /// far side. Drawn mirrored in y with `flip` -1.
    fn nib_across_a_wall(flip: f64) -> Vec<[[f64; 2]; 2]> {
        let lines = vec![
            // Bottom wall, and its doorway's far jamb at x = 1.2.
            [[0.0, 0.0], [0.4, 0.0]],
            [[0.0, 0.15], [0.1, 0.15]],
            [[0.3, 0.15], [0.4, 0.15]],
            [[0.0, 0.0], [0.0, 0.15]],
            [[0.4, 0.0], [0.4, 0.15]],
            [[1.2, 0.0], [4.0, 0.0]],
            [[1.2, 0.15], [4.0, 0.15]],
            [[1.2, 0.0], [1.2, 0.15]],
            // The nib and the partition beyond its door.
            [[0.3, 1.95], [0.4, 1.95]],
            [[0.3, 2.1], [0.4, 2.1]],
            [[0.4, 1.95], [0.4, 2.1]],
            [[1.1, 1.95], [4.0, 1.95]],
            [[1.1, 2.1], [4.0, 2.1]],
            [[1.1, 1.95], [1.1, 2.1]],
            // The wall's end on the far side.
            [[0.0, 5.5], [0.1, 5.5]],
            [[0.0, 5.65], [0.1, 5.65]],
            [[0.0, 5.5], [0.0, 5.65]],
            // The room's other walls.
            [[4.0, 0.0], [4.0, 6.0]],
            [[0.1, 6.0], [4.0, 6.0]],
            // The wall between: its faces.
            [[0.1, 0.15], [0.1, 6.0]],
            [[0.3, 0.15], [0.3, 1.95]],
            [[0.3, 2.1], [0.3, 6.0]],
        ];
        lines.into_iter().map(|l| l.map(|[x, y]| [x, y * flip])).collect()
    }

    #[test]
    fn gaps_either_side_of_a_wall_are_no_opening_through_it() {
        let at = |x: f64| move |&[p, q]: &[[f64; 2]; 2]| (p[0] - x).abs() < 1e-9 && (q[0] - x).abs() < 1e-9;
        for flip in [1.0, -1.0] {
            let out = close(&nib_across_a_wall(flip), 0.002, 0.1, 6.0, 1.0);
            assert!(!out.iter().any(at(0.4)), "{flip}: {out:?}");
            assert!(!out.iter().any(at(0.0)), "{flip}: {out:?}");
            // The doorway at the bottom is closed on both faces still.
            for y in [0.0, 0.15] {
                assert!(out.iter().any(|&l| near(l, [[0.4, y * flip], [1.2, y * flip]])), "{flip}: {out:?}");
            }
        }
    }

    #[test]
    fn glass_between_a_windows_faces_leaves_it_an_opening() {
        // Glass jamb to jamb, or run 5 cm into the jambs as a frame is.
        for run in [0.0, 0.05] {
            let mut lines = wall_with_door();
            lines.extend([0.09, 0.11].map(|y| [[2.0 - run, y], [2.9 + run, y]]));
            // Walls either side, beyond the two faces, are not between them.
            lines.extend([-3.0, 3.0].map(|y| [[0.0, y], [6.0, y]]));
            let out = close(&lines, 0.002, 0.1, 6.0, 1.0);
            for y in [0.0, 0.2] {
                assert!(out.iter().any(|&l| near(l, [[2.0, y], [2.9, y]])), "{run}: {out:?}");
            }
        }
        // Nor glass drawn in line with a wall's middle line, the two meeting
        // at the jambs (D01: a window's glass and its wall's finish line).
        let mut lines = wall_with_door();
        lines.extend([[[0.0, 0.1], [2.0, 0.1]], [[2.0, 0.1], [2.9, 0.1]], [[2.9, 0.1], [6.0, 0.1]]]);
        let out = close(&lines, 0.002, 0.1, 6.0, 1.0);
        for y in [0.0, 0.2] {
            assert!(out.iter().any(|&l| near(l, [[2.0, y], [2.9, y]])), "{out:?}");
        }
        // Nor is a line between that runs on past one end of the gap but
        // stops part of the way along it.
        for line in [[[-3.0, 0.1], [2.5, 0.1]], [[2.4, 0.1], [9.0, 0.1]]] {
            let mut lines = wall_with_door();
            lines.push(line);
            let out = close(&lines, 0.002, 0.1, 6.0, 1.0);
            for y in [0.0, 0.2] {
                assert!(out.iter().any(|&l| near(l, [[2.0, y], [2.9, y]])), "{line:?}: {out:?}");
            }
        }
    }

    #[test]
    fn a_gap_facing_a_wall_drawn_solid_is_not_an_opening() {
        // A room 4 m wide whose top wall, 0.2 thick, has a door 1 m wide. A
        // column stands in each top corner, flush with the side walls, and
        // its lower edge is drawn 0.3 below the top wall's face.
        let mut lines = vec![
            [[0.0, 0.0], [0.0, 5.0]],
            [[4.0, 0.0], [4.0, 5.0]],
            [[0.0, 0.0], [4.0, 0.0]],
            // The top wall's two faces, left and right of the door.
            [[0.0, 5.0], [2.5, 5.0]],
            [[3.5, 5.0], [4.0, 5.0]],
            [[-0.2, 5.2], [2.5, 5.2]],
            [[3.5, 5.2], [4.2, 5.2]],
            // The columns' lower edges, inside the side walls.
            [[-0.2, 4.7], [0.0, 4.7]],
            [[4.0, 4.7], [4.2, 4.7]],
        ];
        for x in [2.5, 3.5] {
            lines.push([[x, 5.0], [x, 5.2]]);
        }
        let out = close(&lines, 0.002, 0.1, 6.0, 1.0);
        assert!(!out.iter().any(|&[p, q]| (p[1] - 4.7).abs() < 1e-9 && (q[1] - 4.7).abs() < 1e-9), "{out:?}");
        for y in [5.0, 5.2] {
            assert!(out.iter().any(|&l| near(l, [[2.5, y], [3.5, y]])), "{out:?}");
        }
    }

    /// A room 4 m wide whose right wall is two faces 0.2 apart, x = 4 and
    /// 4.2, from y = 0 to 6. The room's face has a hole from y = 2 to 3, cut
    /// where a handrail is drawn over it; `jambs` draws a line across the
    /// wall at each of the hole's ends.
    fn wall_face_with_a_hole(jambs: bool, behind: bool) -> Vec<[[f64; 2]; 2]> {
        let mut lines = vec![
            [[0.0, 0.0], [4.0, 0.0]],
            [[0.0, 6.0], [4.0, 6.0]],
            [[0.0, 0.0], [0.0, 6.0]],
            [[4.0, 0.0], [4.0, 2.0]],
            [[4.0, 3.0], [4.0, 6.0]],
        ];
        if behind {
            lines.push([[4.2, -0.2], [4.2, 6.2]]);
        }
        if jambs {
            lines.extend([[[4.0, 2.0], [4.2, 2.0]], [[4.0, 3.0], [4.2, 3.0]]]);
        }
        lines
    }

    #[test]
    fn a_hole_cut_in_a_wall_face_is_mended() {
        let out = close(&wall_face_with_a_hole(false, true), 0.002, 0.1, 6.0, 1.0);
        assert!(out.iter().any(|&l| near(l, [[4.0, 2.0], [4.0, 3.0]])), "{out:?}");
        // With jambs it is a niche, part of the room; with nothing behind,
        // a way through. Neither is closed by this.
        for (jambs, behind) in [(true, true), (false, false)] {
            let out = close(&wall_face_with_a_hole(jambs, behind), 0.002, 0.1, 6.0, 1.0);
            assert!(!out.iter().any(|&l| near(l, [[4.0, 2.0], [4.0, 3.0]])), "{jambs} {behind}: {out:?}");
        }
    }

    /// A corridor 2.4 m wide, y = 0 to 2.4, crossing an expansion joint: two
    /// lines 0.05 apart, x = 5 and 5.05, through the building below and above
    /// it. The corridor's faces stop at the joint's lines; the top one is
    /// drawn across the joint, the bottom one is not. With `wall`, the joint
    /// is instead a cross wall 0.2 thick with a corridor-wide opening.
    fn corridor_across_a_joint(wide: f64) -> Vec<[[f64; 2]; 2]> {
        let (a, b) = (5.0, 5.0 + wide);
        vec![
            [[0.0, 0.0], [a, 0.0]],
            [[b, 0.0], [10.0, 0.0]],
            [[0.0, 2.4], [10.0, 2.4]],
            [[a, -10.0], [a, 0.0]],
            [[b, -10.0], [b, 0.0]],
            [[a, 2.4], [a, 2.6]],
            [[b, 2.4], [b, 2.6]],
        ]
    }

    #[test]
    fn a_room_crossing_an_expansion_joint_is_not_cut() {
        let out = close(&corridor_across_a_joint(0.05), 0.005, 0.1, 6.0, 1.0);
        assert!(!out.iter().any(|l| super::super::dist(l[0], l[1]) > 2.0), "{out:?}");
        // A wall's two faces 0.2 apart with an opening as wide as the
        // corridor: closed, as before.
        let out = close(&corridor_across_a_joint(0.2), 0.005, 0.1, 6.0, 1.0);
        assert!(out.iter().any(|&l| near(l, [[5.0, 0.0], [5.0, 2.4]])), "{out:?}");
    }

    /// A room's side wall 0.2 thick at x = 4 with a column flush in it from
    /// y = 0 to 0.8, and a column 0.2 by 0.8 at x = 0 level with it: standing
    /// free, or as the end of a wall 0.8 thick that runs on to the left.
    fn column_level_with_a_wall_column(free: bool) -> Vec<[[f64; 2]; 2]> {
        let mut lines = vec![
            [[4.0, -5.0], [4.0, 5.0]],
            [[4.2, -5.0], [4.2, 5.0]],
            [[4.0, 0.0], [4.2, 0.0]],
            [[4.0, 0.8], [4.2, 0.8]],
            [[0.2, 0.0], [0.2, 0.8]],
        ];
        if free {
            lines.extend([[[0.0, 0.0], [0.2, 0.0]], [[0.0, 0.8], [0.2, 0.8]], [[0.0, 0.0], [0.0, 0.8]]]);
        } else {
            lines.extend([[[-5.0, 0.0], [0.2, 0.0]], [[-5.0, 0.8], [0.2, 0.8]]]);
        }
        lines
    }

    #[test]
    fn a_column_standing_free_is_no_end_of_a_wall() {
        let across = |out: &[[[f64; 2]; 2]]| {
            out.iter().any(|l| (l[0][1] - l[1][1]).abs() < 1e-9 && (l[0][0] - l[1][0]).abs() > 3.0)
        };
        let out = close(&column_level_with_a_wall_column(true), 0.002, 0.1, 6.0, 1.0);
        assert!(!across(&out), "{out:?}");
        // The end of a wall 0.8 thick: an opening 3.8 wide, closed.
        let out = close(&column_level_with_a_wall_column(false), 0.002, 0.1, 6.0, 1.0);
        assert!(across(&out), "{out:?}");
    }

    #[test]
    fn a_jamb_drawn_part_of_the_way_still_ends_an_opening() {
        // A wall 0.7 thick along y = 0 to -0.7 with an opening from x = 0
        // to 1.8. The jamb at x = 1.8 is drawn in full, the one at x = 0
        // from 0.4 in.
        let wall = |jamb: [[f64; 2]; 2]| {
            vec![
                [[-5.0, 0.0], [0.0, 0.0]],
                [[1.8, 0.0], [6.0, 0.0]],
                [[-5.0, -0.7], [0.0, -0.7]],
                [[1.8, -0.7], [6.0, -0.7]],
                [[1.8, 0.0], [1.8, -0.7]],
                jamb,
            ]
        };
        let out = close(&wall([[0.0, -0.4], [0.0, -0.7]]), 0.002, 0.1, 6.0, 1.0);
        assert!(out.iter().any(|&l| near(l, [[0.0, 0.0], [1.8, 0.0]])), "{out:?}");
        // The rest of the jamb is drawn in: the wall is closed.
        assert!(out.iter().any(|&l| near(l, [[0.0, 0.0], [0.0, -0.4]])), "{out:?}");
        // A line in line with the end but out in the room is no jamb.
        let out = close(&wall([[0.0, 0.4], [0.0, 1.0]]), 0.002, 0.1, 6.0, 1.0);
        assert!(!out.iter().any(|&l| near(l, [[0.0, 0.0], [1.8, 0.0]])), "{out:?}");
    }

    #[test]
    fn a_column_inside_a_walls_end_keeps_its_opening() {
        // A wall 0.15 thick at x = 0 with an opening from y = 1 to 2. Below
        // it the wall turns along y = 1, and a column drawn clear of the
        // wall's lines stands in its mass, its side in line with the face.
        let lines = vec![
            [[0.0, -3.0], [0.0, 1.0]],
            [[0.0, 2.0], [0.0, 5.0]],
            [[0.15, 2.0], [0.15, 5.0]],
            [[0.0, 2.0], [0.15, 2.0]],
            [[0.0, 1.0], [0.15, 1.0]],
            [[0.15, 1.0], [3.0, 1.0]],
            [[0.15, 0.0], [0.15, 0.9]],
            [[0.15, 0.9], [0.4, 0.9]],
            [[0.4, 0.9], [0.4, 0.0]],
            [[0.4, 0.0], [0.15, 0.0]],
        ];
        let out = close(&lines, 0.002, 0.1, 6.0, 1.0);
        assert!(out.iter().any(|&l| near(l, [[0.15, 0.9], [0.15, 2.0]])), "{out:?}");
    }

    #[test]
    fn posts_in_a_row_are_a_screen_with_openings() {
        // A screen 0.15 thick between two walls' ends: posts 0.05 wide at
        // x = 1, 2 and 3, each standing free, a metre apart.
        let mut lines = vec![
            [[-5.0, 0.0], [0.0, 0.0]],
            [[-5.0, 0.15], [0.0, 0.15]],
            [[0.0, 0.0], [0.0, 0.15]],
            [[4.0, 0.0], [9.0, 0.0]],
            [[4.0, 0.15], [9.0, 0.15]],
            [[4.0, 0.0], [4.0, 0.15]],
        ];
        for x in [1.0, 2.0, 3.0] {
            lines.extend([
                [[x, 0.0], [x + 0.05, 0.0]],
                [[x, 0.15], [x + 0.05, 0.15]],
                [[x, 0.0], [x, 0.15]],
                [[x + 0.05, 0.0], [x + 0.05, 0.15]],
            ]);
        }
        let out = close(&lines, 0.002, 0.1, 6.0, 1.0);
        for x in [0.0, 1.05, 2.05, 3.05] {
            let to = if x == 0.0 { 1.0 } else { x + 0.95 };
            assert!(out.iter().any(|&l| near(l, [[x, 0.0], [to, 0.0]])), "{x}: {out:?}");
        }
    }

    #[test]
    fn columns_either_side_of_a_party_wall_are_no_row_of_posts() {
        // Two rooms side by side, a party wall between them at x = 7.5. In
        // each a column 0.2 by 0.8 m stands free, level with a column set in
        // its outer wall: four column ends in a line, 5 m apart.
        let mut lines = Vec::new();
        for (wall, face) in [(-0.2, 0.0), (15.4, 15.2)] {
            lines.extend([[[wall, -5.0], [wall, 5.0]], [[face, -5.0], [face, 0.0]], [[face, 0.8], [face, 5.0]]]);
        }
        for x in [-0.2, 5.0, 10.0, 15.2] {
            lines.extend([[[x, 0.0], [x + 0.2, 0.0]], [[x, 0.8], [x + 0.2, 0.8]]]);
            lines.extend([[[x, 0.0], [x, 0.8]], [[x + 0.2, 0.0], [x + 0.2, 0.8]]]);
        }
        lines.extend([[[7.5, -5.0], [7.5, 5.0]], [[7.7, -5.0], [7.7, 5.0]]]);
        let out = close(&lines, 0.002, 0.1, 6.0, 1.0);
        let across = |l: &[[f64; 2]; 2]| (l[0][1] - l[1][1]).abs() < 1e-9 && (l[0][0] - l[1][0]).abs() > 1.0;
        assert!(!out.iter().any(across), "{out:?}");
    }

    #[test]
    fn a_posts_edge_drawn_a_hair_past_the_face_runs_across_no_gap() {
        // A wall 0.25 thick with a door 1 m wide, then a pier 0.7 long that
        // stands out 0.1 behind the wall, then an opening 4 m wide. The
        // pier's edge facing the opening is drawn 0.4 mm past the wall's face,
        // a hair off square, so it meets the face just inside the opening.
        let lines = vec![
            [[0.0, -3.1], [0.0, 0.0]],
            [[0.0, 0.0], [0.25, 0.0]],
            [[0.25, -1.3], [0.25, 0.0]],
            [[0.0, 1.0], [0.25, 1.0]],
            [[0.0, 1.0], [0.0, 1.7]],
            [[0.25, 1.0], [0.25, 1.5]],
            [[0.25, 1.5], [0.35, 1.5]],
            [[0.35, 1.5], [0.35, 1.7]],
            [[0.35, 1.7], [-0.0004, 1.700001]],
            [[0.0, 5.7], [0.0, 6.4]],
            [[0.25, 5.7], [0.25, 6.4]],
            [[0.0, 5.7], [0.25, 5.7]],
        ];
        let out = close(&lines, 0.002, 0.1, 6.0, 1.0);
        // The door is closed: the pier is one of a row of posts, not a
        // column standing alone in front of nothing.
        assert!(has(&out, [[0.0, 0.0], [0.0, 1.0]]), "{out:?}");
    }

    #[test]
    fn jambs_lined_up_across_a_corridor_are_no_wall() {
        // A corridor 1.2 wide runs east from a bedroom's door. A door in each
        // of its walls, one to a bath, one to a roof, both with their east
        // jambs at x = 1, a metre from the bedroom wall's face; the corridor
        // goes on past them.
        let lines = vec![
            // The bedroom's wall, 0.2 thick, its door from 0.1 to 1.1.
            [[-0.2, 0.0], [-0.2, 0.1]],
            [[-0.2, 1.1], [-0.2, 3.95]],
            [[0.0, -0.3], [0.0, 0.1]],
            [[0.0, 1.1], [0.0, 1.2]],
            [[0.0, 1.4], [0.0, 3.95]],
            [[-0.2, 0.1], [0.0, 0.1]],
            [[-0.2, 1.1], [0.0, 1.1]],
            // The south wall, 0.3 thick, the roof's door from 0 to 1.
            [[-0.65, 0.0], [-0.2, 0.0]],
            [[-0.65, -0.3], [0.0, -0.3]],
            [[1.0, 0.0], [2.45, 0.0]],
            [[1.0, -0.3], [2.15, -0.3]],
            [[1.0, -0.3], [1.0, 0.0]],
            [[2.15, -0.9], [2.15, -0.3]],
            [[2.45, -0.9], [2.45, 0.0]],
            // The north wall, 0.2 thick, the bath's door from 0.2 to 1.
            [[0.0, 1.2], [0.2, 1.2]],
            [[0.0, 1.4], [0.2, 1.4]],
            [[0.2, 1.2], [0.2, 1.4]],
            [[1.0, 1.2], [2.0, 1.2]],
            [[1.0, 1.4], [1.8, 1.4]],
            [[1.0, 1.2], [1.0, 1.4]],
            [[1.8, 1.4], [1.8, 3.95]],
            [[2.0, 1.2], [2.0, 3.95]],
        ];
        let out = close(&lines, 0.002, 0.1, 6.0, 1.0);
        assert!(
            !out.iter().any(|l| (l[0][0] - 1.0).abs() < 1e-6
                && (l[1][0] - 1.0).abs() < 1e-6
                && (l[0][1] - l[1][1]).abs() > 1.0),
            "{out:?}"
        );
        // The bedroom's door is still closed.
        assert!(has(&out, [[0.0, 0.1], [0.0, 1.1]]) || has(&out, [[-0.2, 0.1], [-0.2, 1.1]]), "{out:?}");
    }

    #[test]
    fn a_doorway_from_a_short_walls_end_is_closed() {
        // A lobby 1.4 deep: a stub 0.2 thick stands 0.4 out of its floor's
        // edge at x = 1, and the lobby opens from the stub's end to the wall
        // across, 1 m. That wall has a door from x = 0 to 1, and a metre
        // back from the stub a wall's jambs are level with x = 0.
        let lines = vec![
            [[-1.65, 0.0], [1.0, 0.0]],
            [[1.0, 0.0], [1.0, 0.404]],
            [[1.0, 0.404], [1.2, 0.404]],
            [[1.2, -0.2], [1.2, 0.404]],
            [[-1.65, 1.404], [0.0, 1.404]],
            [[1.0, 1.404], [3.583, 1.404]],
            [[-1.65, 1.604], [0.0, 1.604]],
            [[1.0, 1.604], [3.583, 1.604]],
            [[0.0, 1.404], [0.0, 1.604]],
            [[1.0, 1.404], [1.0, 1.604]],
            [[-1.65, -0.2], [0.0, -0.2]],
            [[0.2, -0.2], [1.2, -0.2]],
            [[0.0, -0.4], [0.0, -0.2]],
            [[0.2, -0.4], [0.2, -0.2]],
        ];
        let out = close(&lines, 0.002, 0.1, 6.0, 1.0);
        assert!(has(&out, [[1.0, 0.404], [1.0, 1.404]]), "{out:?}");
        // The same from a nib standing out less than it is thick, and from
        // the stub with its face drawn in two with a drafting break.
        let stub = |long: f64, face: Vec<[[f64; 2]; 2]>, edge: bool| {
            let (a, b) = (long + 1.0, long + 1.2);
            let mut lines = vec![
                [[1.0, long], [1.2, long]],
                [[1.2, -0.2], [1.2, long]],
                [[-1.65, a], [0.0, a]],
                [[1.0, a], [3.583, a]],
                [[-1.65, b], [0.0, b]],
                [[1.0, b], [3.583, b]],
                [[0.0, a], [0.0, b]],
                [[1.0, a], [1.0, b]],
                [[-1.65, -0.2], [0.0, -0.2]],
                [[0.2, -0.2], [1.2, -0.2]],
                [[0.0, -0.4], [0.0, -0.2]],
                [[0.2, -0.4], [0.2, -0.2]],
            ];
            lines.extend(face);
            if edge {
                lines.push([[-1.65, 0.0], [1.0, 0.0]]);
            }
            close(&lines, 0.005, 0.1, 6.0, 1.0)
        };
        for long in [0.15, 0.1] {
            let out = stub(long, vec![[[1.0, 0.0], [1.0, long]]], true);
            assert!(has(&out, [[1.0, long], [1.0, long + 1.0]]), "{long}: {out:?}");
        }
        // With the floor's edge, and without it: the stub's length counts
        // through the break.
        for edge in [true, false] {
            let out = stub(0.404, vec![[[1.0, 0.0], [1.0, 0.25]], [[1.0, 0.27], [1.0, 0.404]]], edge);
            assert!(has(&out, [[1.0, 0.404], [1.0, 1.404]]), "{edge}: {out:?}");
        }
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

    /// A door hinged at `hinge` that shuts at `shut`, its leaf drawn open at `open`.
    fn swing(hinge: [f64; 2], shut: [f64; 2], open: [f64; 2]) -> Swing {
        Swing { hinge, ends: [shut, open], leaf: Some(1) }
    }

    /// The closing lines with the doors read, in metres.
    fn closed(lines: &[[[f64; 2]; 2]], swings: &[Swing]) -> Vec<[[f64; 2]; 2]> {
        at_doors(lines, swings, close(lines, 0.005, 0.1, 6.0, 1.0), [0.005, 0.1, 6.0, 1.0, 1.0])
    }

    #[test]
    fn a_door_beside_a_glass_panel_is_closed_where_the_panel_starts() {
        // A wall 0.2 thick, ended at x = 0; a door 1.1 wide; then a glass
        // panel 0.2 wide drawn as lines along the wall, with nothing drawn
        // across its end at x = 1.2; then the wall again from x = 1.4.
        let mut lines = vec![
            [[-3.0, 0.0], [0.0, 0.0]],
            [[-3.0, 0.2], [0.0, 0.2]],
            [[0.0, 0.0], [0.0, 0.2]],
            [[1.4, 0.0], [1.4, 0.2]],
            [[1.4, 0.0], [4.0, 0.0]],
            [[1.4, 0.2], [4.0, 0.2]],
        ];
        lines.extend([0.0, 0.05, 0.1, 0.2].map(|y| [[1.2, y], [1.4, y]]));
        let door = swing([0.05, 0.1], [1.15, 0.1], [0.05, -1.0]);
        let out = closed(&lines, &[door]);
        for y in [0.0, 0.2] {
            assert!(out.iter().any(|&c| near(c, [[0.0, y], [1.2, y]])), "{out:?}");
        }
        // With no door drawn, the panel's end is no jamb: the gap stays open.
        assert!(!closed(&lines, &[]).iter().any(|&c| near(c, [[0.0, 0.0], [1.2, 0.0]])));
    }

    fn has(found: &[[[f64; 2]; 2]], line: [[f64; 2]; 2]) -> bool {
        found.iter().any(|f| near(*f, line))
    }

    #[test]
    fn a_door_between_a_walls_end_and_a_walls_face_is_closed() {
        // A corridor 2 m wide; a partition comes 1 m into it from the south
        // wall, and a door hangs between its end and the north wall's face.
        let lines = vec![
            [[0.0, 2.0], [10.0, 2.0]],
            [[0.0, 0.0], [10.0, 0.0]],
            [[5.0, 0.0], [5.0, 1.0]],
            [[5.2, 0.0], [5.2, 1.0]],
            [[5.0, 1.0], [5.2, 1.0]],
        ];
        // No second piece of line faces the partition's faces: nothing to pair.
        assert!(close(&lines, 0.005, 0.1, 6.0, 1.0).is_empty());
        let found = closed(&lines, &[swing([5.2, 2.0], [5.2, 1.0], [6.2, 2.0])]);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(has(&found, [[5.0, 1.0], [5.0, 2.0]]) && has(&found, [[5.2, 1.0], [5.2, 2.0]]), "{found:?}");
        // Hinged on the partition instead, shutting against the wall's face.
        let found = closed(&lines, &[swing([5.0, 1.0], [5.0, 2.0], [4.0, 1.0])]);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(has(&found, [[5.0, 1.0], [5.0, 2.0]]) && has(&found, [[5.2, 1.0], [5.2, 2.0]]), "{found:?}");
    }

    #[test]
    fn a_leaf_drawn_wide_open_with_part_of_its_swing_shuts_a_quarter_turn_on() {
        // The door of the test above, its leaf along the north wall and its
        // arc drawn for 60 degrees only: the arc ends in the corridor.
        let lines = vec![
            [[0.0, 2.0], [10.0, 2.0]],
            [[0.0, 0.0], [10.0, 0.0]],
            [[5.0, 0.0], [5.0, 1.0]],
            [[5.2, 0.0], [5.2, 1.0]],
            [[5.0, 1.0], [5.2, 1.0]],
        ];
        let part = Swing { hinge: [5.2, 2.0], ends: [[5.7, 2.0 - 0.75_f64.sqrt()], [6.2, 2.0]], leaf: Some(1) };
        let found = closed(&lines, &[part]);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(has(&found, [[5.0, 1.0], [5.0, 2.0]]) && has(&found, [[5.2, 1.0], [5.2, 2.0]]), "{found:?}");
    }

    /// Two rooms 3 m deep either side of a wall 0.2 m thick, an opening 1 m
    /// wide in it.
    fn two_rooms_and_an_opening() -> Vec<[[f64; 2]; 2]> {
        let mut lines = vec![
            [[0.0, 0.0], [10.0, 0.0]],
            [[0.0, 3.0], [10.0, 3.0]],
            [[0.0, 0.0], [0.0, 3.0]],
            [[10.0, 0.0], [10.0, 3.0]],
        ];
        for x in [5.0, 5.2] {
            lines.push([[x, 0.0], [x, 1.0]]);
            lines.push([[x, 2.0], [x, 3.0]]);
        }
        lines.push([[5.0, 1.0], [5.2, 1.0]]);
        lines.push([[5.0, 2.0], [5.2, 2.0]]);
        lines
    }

    /// The room either side of that wall, none within it.
    fn side(p: [f64; 2]) -> Option<usize> {
        if p[0] < 5.0 {
            Some(0)
        } else if p[0] > 5.2 {
            Some(1)
        } else {
            None
        }
    }

    const LIMITS: [f64; 5] = [0.005, 0.1, 6.0, 1.0, 1.0];
    const NOTHING: [Vec<[[f64; 2]; 2]>; 2] = [Vec::new(), Vec::new()];

    #[test]
    fn an_opening_closed_with_no_door_in_it_is_a_spot_to_look_at() {
        let lines = two_rooms_and_an_opening();
        let closures = close(&lines, 0.005, 0.1, 6.0, 1.0);
        assert_eq!(closures.len(), 2, "{closures:?}");
        // Closed at both faces of the wall, listed once.
        let [no_door, door_open] = doubts(&lines, &[], &closures, (side, 2), LIMITS);
        assert_eq!(no_door.len(), 1, "{no_door:?}");
        assert!(door_open.is_empty(), "{door_open:?}");
        // A door drawn in it, with its leaf or without: nothing to look at.
        let door = swing([5.0, 1.0], [5.0, 2.0], [4.0, 1.0]);
        for door in [door.clone(), Swing { leaf: None, ..door }] {
            assert_eq!(doubts(&lines, &[door], &closures, (side, 2), LIMITS), NOTHING);
        }
        // Not the open leaf of some other door lying along it.
        let other = swing([4.8, 1.0], [3.8, 1.0], [4.8, 2.0]);
        assert_eq!(doubts(&lines, &[other], &closures, (side, 2), LIMITS)[0].len(), 1);
        // The outside behind it, as at a window, or no room either side:
        // no room's measure hangs on it.
        let inside_only = |p: [f64; 2]| side(p).filter(|s| *s == 0);
        assert_eq!(doubts(&lines, &[], &closures, (inside_only, 2), LIMITS), NOTHING);
        assert_eq!(doubts(&lines, &[], &closures, (side, 0), LIMITS), NOTHING);
    }

    #[test]
    fn a_door_wider_than_its_opening_is_the_door_drawn_in_it() {
        // The door's leaf is 1.3 m, the opening in the walls 1 m; hinged at
        // one jamb, it shuts 0.35 m past the other.
        let lines = two_rooms_and_an_opening();
        let closures = close(&lines, 0.005, 0.1, 6.0, 1.0);
        let door = swing([5.05, 1.05], [5.05, 2.35], [3.75, 1.05]);
        // The opening's two lines are taken as this door's: none is added.
        let door = [door];
        assert_eq!(closed(&lines, &door).len(), 2);
        assert_eq!(doubts(&lines, &door, &closures, (side, 2), LIMITS), NOTHING);
    }

    #[test]
    fn a_wide_door_hides_no_doorless_opening_beside_it_or_across_from_it() {
        // One wall 0.2 thick with two openings 0.2 apart: y 1..2 with no
        // door, y 2.2..3.1 with a 1.2 m door hinged at its lower jamb,
        // shutting past the upper.
        let mut lines = vec![
            [[0.0, 0.0], [10.0, 0.0]],
            [[0.0, 6.0], [10.0, 6.0]],
            [[0.0, 0.0], [0.0, 6.0]],
            [[10.0, 0.0], [10.0, 6.0]],
        ];
        for x in [5.0, 5.2] {
            for [a, b] in [[0.0, 1.0], [2.0, 2.2], [3.1, 6.0]] {
                lines.push([[x, a], [x, b]]);
            }
        }
        for y in [1.0, 2.0, 2.2, 3.1] {
            lines.push([[5.0, y], [5.2, y]]);
        }
        let closures: Vec<[[f64; 2]; 2]> =
            [[1.0, 2.0], [2.2, 3.1]].iter().flat_map(|&[a, b]| [5.0, 5.2].map(|x| [[x, a], [x, b]])).collect();
        let door = swing([5.05, 2.25], [5.05, 3.45], [3.85, 2.25]);
        let [no_door, door_open] = doubts(&lines, &[door], &closures, (side, 2), LIMITS);
        assert_eq!(no_door, [[[5.0, 1.0], [5.0, 2.0]]]);
        assert!(door_open.is_empty(), "{door_open:?}");

        // Across a corridor 0.7 wide: a door 0.95 wide hinged in the middle
        // of its wall, and facing it a partition 0.1 thick with an opening
        // 0.7 wide and no door. Both of the partition's faces lie within a
        // wall's thickness of the hinge, yet the door hangs in neither.
        let mut lines = vec![
            [[0.0, 0.0], [10.0, 0.0]],
            [[0.0, 6.0], [10.0, 6.0]],
            [[0.0, 0.0], [0.0, 6.0]],
            [[10.0, 0.0], [10.0, 6.0]],
        ];
        for (x, top) in [(5.0, 1.95), (5.2, 1.95), (5.9, 1.7), (6.0, 1.7)] {
            lines.extend([[[x, 0.0], [x, 1.0]], [[x, top], [x, 6.0]]]);
        }
        lines.extend([[[5.0, 1.0], [5.2, 1.0]], [[5.0, 1.95], [5.2, 1.95]]]);
        lines.extend([[[5.9, 1.0], [6.0, 1.0]], [[5.9, 1.7], [6.0, 1.7]]]);
        let closures: Vec<[[f64; 2]; 2]> =
            [(5.0, 1.95), (5.2, 1.95), (5.9, 1.7), (6.0, 1.7)].map(|(x, top)| [[x, 1.0], [x, top]]).to_vec();
        let three = |p: [f64; 2]| match p[0] {
            x if x < 5.0 => Some(0),
            x if x > 5.2 && x < 5.9 => Some(1),
            x if x > 6.0 => Some(2),
            _ => None,
        };
        let door = swing([5.1, 1.0], [5.1, 1.95], [4.15, 1.0]);
        let [no_door, _] = doubts(&lines, &[door], &closures, (three, 3), LIMITS);
        assert_eq!(no_door, [[[5.9, 1.0], [5.9, 1.7]]]);
    }

    #[test]
    fn a_door_with_one_room_on_both_sides_is_a_spot_to_look_at() {
        // The opening was not closed: one room runs through it.
        let lines = two_rooms_and_an_opening();
        let one = |_: [f64; 2]| Some(0);
        let door = [swing([5.0, 1.0], [5.0, 2.0], [4.0, 1.0])];
        let [no_door, door_open] = doubts(&lines, &door, &[], (one, 1), LIMITS);
        assert!(no_door.is_empty(), "{no_door:?}");
        assert_eq!(door_open, [[[5.0, 1.0], [5.0, 2.0]]]);
        // Without its leaf it may shut at either end: one room both ways.
        let bare = [Swing { leaf: None, ..door[0].clone() }];
        assert_eq!(doubts(&lines, &bare, &[], (one, 1), LIMITS)[1].len(), 1);
        // Closed, with a room on each side: nothing to look at.
        let closures = close(&lines, 0.005, 0.1, 6.0, 1.0);
        assert_eq!(doubts(&lines, &door, &closures, (side, 2), LIMITS), NOTHING);
        // A space with no tag is no room: nothing is measured there.
        assert_eq!(doubts(&lines, &door, &[], (one, 0), LIMITS), NOTHING);
        // A swing drawn away from the walls is no door.
        let loose = swing([2.0, 1.0], [2.0, 2.0], [1.0, 1.0]);
        assert_eq!(doubts(&lines, &[loose], &[], (one, 1), LIMITS), NOTHING);
        // A line drawn right along its leaf, on either side of it.
        for y in [0.98, 1.02] {
            let mut along = lines.clone();
            along.push([[4.0, y], [4.9, y]]);
            assert_eq!(doubts(&along, &door, &[], (one, 1), LIMITS)[1].len(), 1, "{y}");
        }
    }

    #[test]
    fn doors_side_by_side_are_spots_of_their_own() {
        // A wall 0.2 thick with two openings 0.8 wide, 0.2 apart, neither
        // closed: one room runs through both.
        let room = vec![
            [[0.0, 0.0], [10.0, 0.0]],
            [[0.0, 4.0], [10.0, 4.0]],
            [[0.0, 0.0], [0.0, 4.0]],
            [[10.0, 0.0], [10.0, 4.0]],
        ];
        let wall = |pieces: &[[f64; 2]], caps: &[f64]| {
            let mut lines = room.clone();
            for x in [5.0, 5.2] {
                lines.extend(pieces.iter().map(|&[a, b]| [[x, a], [x, b]]));
            }
            lines.extend(caps.iter().map(|&y| [[5.0, y], [5.2, y]]));
            lines
        };
        let lines = wall(&[[0.0, 1.0], [1.8, 2.0], [2.8, 4.0]], &[1.0, 1.8, 2.0, 2.8]);
        let one = |_: [f64; 2]| Some(0);
        let doors = [swing([5.0, 1.0], [5.0, 1.8], [4.2, 1.0]), swing([5.0, 2.0], [5.0, 2.8], [4.2, 2.0])];
        let [_, door_open] = doubts(&lines, &doors, &[], (one, 1), LIMITS);
        assert_eq!(door_open, [[[5.0, 1.0], [5.0, 1.8]], [[5.0, 2.0], [5.0, 2.8]]]);
        // A door drawn twice is one spot.
        let twice = [doors[0].clone(), doors[0].clone()];
        assert_eq!(doubts(&lines, &twice, &[], (one, 1), LIMITS)[1].len(), 1);
        // So are the two leaves of one door: an opening 1.6 wide, a stop
        // drawn where they meet.
        let lines = wall(&[[0.0, 1.0], [2.6, 4.0]], &[1.0, 1.8, 2.6]);
        let leaves = [swing([5.0, 1.0], [5.0, 1.8], [4.2, 1.0]), swing([5.0, 2.6], [5.0, 1.8], [4.2, 2.6])];
        assert_eq!(doubts(&lines, &leaves, &[], (one, 1), LIMITS)[1], [[[5.0, 1.0], [5.0, 1.8]]]);
        // Two doors shutting at a room's corner, at right angles: two doors.
        let leaf = |h: [f64; 2], s: [f64; 2]| (h, s, crate::dist(h, s));
        assert!(shut_on_each_other(leaf([5.0, 1.0], [5.0, 1.8]), leaf([5.0, 2.6], [5.0, 1.8])));
        assert!(!shut_on_each_other(leaf([5.0, 1.0], [5.0, 1.8]), leaf([5.8, 1.8], [5.0, 1.8])));
    }

    /// A corridor 2 m wide between two walls 0.2 m thick, a door 1 m wide in
    /// each, facing each other.
    fn corridor_with_facing_doors() -> Vec<[[f64; 2]; 2]> {
        let mut lines = Vec::new();
        for y in [-0.2, 0.0, 2.0, 2.2] {
            lines.push([[0.0, y], [4.0, y]]);
            lines.push([[5.0, y], [10.0, y]]);
        }
        for x in [4.0, 5.0] {
            lines.push([[x, -0.2], [x, 0.0]]);
            lines.push([[x, 2.0], [x, 2.2]]);
        }
        lines
    }

    #[test]
    fn doors_facing_each_other_across_a_corridor_do_not_cut_it() {
        let lines = corridor_with_facing_doors();
        // By the lines alone, the two doors' jambs could read as a wall 1 m
        // thick with an opening 2 m wide. They don't: the corridor's walls
        // run on past both jambs, measured from each (`across_a_room`), so
        // the corridor stays whole and each door is closed on both faces.
        let bare = close(&lines, 0.005, 0.1, 6.0, 1.0);
        assert_eq!(bare.len(), 4, "{bare:?}");
        for y in [-0.2, 0.0, 2.0, 2.2] {
            assert!(has(&bare, [[4.0, y], [5.0, y]]), "{bare:?}");
        }
        let doors = [swing([4.0, 2.2], [5.0, 2.2], [4.0, 3.2]), swing([4.0, -0.2], [5.0, -0.2], [4.0, -1.2])];
        let found = closed(&lines, &doors);
        assert_eq!(found.len(), 4, "{found:?}");
        for y in [-0.2, 0.0, 2.0, 2.2] {
            assert!(has(&found, [[4.0, y], [5.0, y]]), "{found:?}");
        }
        assert_eq!(closed(&lines, &doors[..1]).len(), 4);
    }

    #[test]
    fn a_door_with_the_walls_outline_drawn_across_it_adds_nothing() {
        // Two rows of cubicles face each other across an aisle 2 m wide. Each
        // front is 0.15 m thick with a door 0.8 m wide, and its outline is
        // drawn on across the door.
        let mut lines = Vec::new();
        for x in [0.0, 0.15, 2.15, 2.3] {
            lines.push([[x, -2.0], [x, 1.0]]);
            lines.push([[x, 1.0], [x, 1.8]]);
            lines.push([[x, 1.8], [x, 4.0]]);
        }
        for y in [1.0, 1.8] {
            lines.push([[0.0, y], [0.15, y]]);
            lines.push([[2.15, y], [2.3, y]]);
        }
        // The fronts' faces run on through the jambs' ends: the aisle's two
        // sides, so the gaps between the jambs are not closed across it.
        let bare = close(&lines, 0.005, 0.1, 6.0, 1.0);
        assert_eq!(bare, Vec::<[[f64; 2]; 2]>::new());
        let doors = [swing([0.0, 1.0], [0.0, 1.8], [-0.8, 1.0]), swing([2.3, 1.0], [2.3, 1.8], [3.1, 1.0])];
        assert_eq!(closed(&lines, &doors), Vec::<[[f64; 2]; 2]>::new());
    }

    #[test]
    fn a_pier_beside_a_door_is_not_the_walls_end() {
        // A closet 0.75 m wide behind a door 0.7 m wide. On the hinge side a
        // pier 0.6 m deep stands in line with the door; the wall on the other
        // side is 0.3 m thick, and the closet's side is 0.05 m further out.
        let lines = vec![
            [[-0.2, 0.0], [0.0, 0.0]],
            [[0.0, 0.0], [0.0, -0.6]],
            [[-0.2, -0.6], [0.0, -0.6]],
            [[0.7, 0.0], [2.0, 0.0]],
            [[0.7, 0.0], [0.7, -0.3]],
            [[0.7, -0.3], [0.75, -0.3]],
            [[0.75, -0.3], [0.75, -1.5]],
            [[0.0, -0.6], [0.0, -1.5]],
        ];
        let found = closed(&lines, &[swing([0.0, 0.0], [0.7, 0.0], [0.0, 0.7])]);
        // The door is closed at the wall's two faces, and nothing is drawn across the closet.
        assert!(has(&found, [[0.0, 0.0], [0.7, 0.0]]) && has(&found, [[0.0, -0.3], [0.7, -0.3]]), "{found:?}");
        assert_eq!(found.len(), 2, "{found:?}");
    }

    #[test]
    fn two_leaves_that_shut_on_each_other_are_one_door() {
        // A double door across a corridor, from one wall's face to the other's.
        let lines = vec![[[0.0, 0.0], [10.0, 0.0]], [[0.0, 2.0], [10.0, 2.0]]];
        let leaves = [swing([5.0, 0.0], [5.0, 1.0], [6.0, 0.0]), swing([5.0, 2.0], [5.0, 1.0], [6.0, 2.0])];
        let found = closed(&lines, &leaves);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(has(&found, [[5.0, 0.0], [5.0, 2.0]]), "{found:?}");
        // One leaf alone shuts in the middle of the corridor, on nothing.
        assert!(closed(&lines, &leaves[..1]).is_empty());
    }

    #[test]
    fn a_swing_away_from_the_walls_is_not_a_door() {
        let mut lines = wall_with_door();
        let before = close(&lines, 0.005, 0.1, 6.0, 1.0);
        // A quarter circle in the middle of a room, and one the size of a
        // cupboard's door at the wall.
        let found = closed(&lines, &[swing([5.0, 20.0], [6.0, 20.0], [5.0, 21.0])]);
        assert_eq!(found, before);
        lines.push([[0.0, 30.0], [10.0, 30.0]]);
        lines.push([[0.0, 30.4], [10.0, 30.4]]);
        assert_eq!(closed(&lines, &[swing([5.0, 30.0], [5.0, 30.4], [5.4, 30.0])]), before);
        // A leaf that is not known shuts nowhere.
        let unknown = Swing { hinge: [5.0, 30.0], ends: [[5.0, 30.4], [5.4, 30.0]], leaf: None };
        assert_eq!(closed(&wall_with_door(), &[unknown]), before);
    }

    #[test]
    fn something_standing_in_a_doors_way_means_it_is_not_one() {
        let mut lines = vec![
            [[0.0, 2.0], [10.0, 2.0]],
            [[0.0, 0.0], [10.0, 0.0]],
            [[5.0, 0.0], [5.0, 1.0]],
            [[5.2, 0.0], [5.2, 1.0]],
            [[5.0, 1.0], [5.2, 1.0]],
        ];
        // A line across the opening, 0.3 m from the partition's end.
        lines.push([[4.0, 1.3], [6.0, 1.3]]);
        assert!(closed(&lines, &[swing([5.2, 2.0], [5.2, 1.0], [6.2, 2.0])]).is_empty());
    }

    fn near_tol(a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> bool {
        let same = |p: [f64; 2], q: [f64; 2]| super::super::dist(p, q) < 1e-6;
        (same(a[0], b[0]) && same(a[1], b[1])) || (same(a[0], b[1]) && same(a[1], b[0]))
    }

    #[test]
    fn a_lift_is_not_cut_where_its_doors_jambs_line_up_across_it() {
        // A shaft 1.6 by 2.0 in walls 0.2 thick, its door 0.8 wide through
        // the left wall; the wall across has a column whose edges are level
        // with the door's jambs.
        let mut lines = vec![
            [[-0.2, -0.2], [1.8, -0.2]],
            [[-0.2, 2.2], [1.8, 2.2]],
            [[0.0, 0.0], [1.6, 0.0]],
            [[0.0, 2.0], [1.6, 2.0]],
            [[0.0, 0.0], [0.0, 0.6]],
            [[0.0, 1.4], [0.0, 2.0]],
            [[-0.2, -0.2], [-0.2, 0.6]],
            [[-0.2, 1.4], [-0.2, 2.2]],
            [[1.6, 0.0], [1.6, 2.0]],
            [[1.8, -0.2], [1.8, 2.2]],
        ];
        for y in [0.6, 1.4] {
            lines.extend([[[-0.2, y], [0.0, y]], [[1.6, y], [1.8, y]]]);
        }
        let out = close(&lines, 0.005, 0.1, 6.0, 1.0);
        let across = |c: &[[f64; 2]; 2]| (c[0][1] - c[1][1]).abs() < 1e-9 && (c[0][0] - c[1][0]).abs() > 1.0;
        assert!(!out.iter().any(across), "{out:?}");
        // The door is closed, on one face or both.
        assert!(out.iter().any(|c| (c[0][0] - c[1][0]).abs() < 1e-9 && (c[0][1] - c[1][1]).abs() > 0.7), "{out:?}");
    }

    #[test]
    fn ends_lined_up_by_chance_across_an_open_floor_are_not_closed() {
        // A window's pier (0.7 m of wall either side of the window's end) and,
        // 5 m off, a lift box's corner where its door opening starts.
        let lines = vec![
            [[-1.5, 0.0], [-0.8, 0.0]],
            [[0.0, 0.0], [0.7, 0.0]],
            [[-1.3, -0.2], [-0.8, -0.2]],
            [[0.0, -0.2], [0.5, -0.2]],
            [[-0.8, -0.2], [-0.8, 0.0]],
            [[0.0, -0.2], [0.0, 0.0]],
            [[-1.5, -2.0], [-1.5, 0.0]],
            [[-1.3, -2.0], [-1.3, -0.2]],
            [[0.5, -2.0], [0.5, -0.2]],
            [[0.7, -2.0], [0.7, 0.0]],
            [[-1.8, 5.0], [0.0, 5.0]],
            [[0.0, 5.0], [2.6, 5.0]],
            [[0.0, 5.0], [0.0, 5.3]],
            [[-1.8, 5.3], [0.0, 5.3]],
            [[0.0, 5.3], [0.6, 5.3]],
            [[0.5, 5.3], [0.5, 9.0]],
            [[0.8, 5.3], [0.8, 9.0]],
        ];
        let out = close(&lines, 0.005, 0.1, 6.0, 1.0);
        let crosses = |c: &[[f64; 2]; 2]| {
            (c[0][1] - c[1][1]).abs() > 4.0 && c[0][0].min(c[1][0]) > -0.1 && c[0][0].max(c[1][0]) < 0.1
        };
        assert!(!out.iter().any(crosses), "{out:?}");
    }

    #[test]
    fn header_lines_from_a_walls_end_to_a_face_across_close_a_doorway() {
        // A wall 0.15 thick ends 1.15 above the face of a wall turning off,
        // with no jamb across from it; dashed header lines run along both its
        // faces down to that face.
        let walls = vec![
            [[0.0, 1.15], [0.0, 4.0]],
            [[0.15, 1.15], [0.15, 4.0]],
            [[0.0, 1.15], [0.15, 1.15]],
            [[-3.0, 0.0], [0.15, 0.0]],
            [[0.15, 0.0], [0.15, -0.15]],
            [[-3.0, -0.15], [0.15, -0.15]],
        ];
        let dashes = |x: f64, to: f64| {
            let mut out = Vec::new();
            let mut y = 0.0;
            while y < to {
                out.push([[x, y], [x, (y + 0.38).min(to)]]);
                y += 0.57;
            }
            out
        };
        let limits = [0.005, 0.1, 6.0, 1.0];
        let both = [dashes(0.0, 0.96), dashes(0.15, 0.96)].concat();
        let out = headed(&walls, &both, limits);
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(out.iter().any(|&c| near(c, [[0.0, 1.15], [0.0, 0.0]])));
        assert!(out.iter().any(|&c| near(c, [[0.15, 1.15], [0.15, 0.0]])));
        // No header lines, or along one face only, or only part of the way:
        // the gap is left as drawn.
        assert!(headed(&walls, &[], limits).is_empty());
        // The faces with nothing drawn across their ends: no wall's end.
        let open: Vec<_> = walls.iter().copied().filter(|l| *l != [[0.0, 1.15], [0.15, 1.15]]).collect();
        assert!(headed(&open, &both, limits).is_empty());
        assert!(headed(&walls, &dashes(0.0, 0.96), limits).is_empty());
        assert!(headed(&walls, &[dashes(0.0, 0.4), dashes(0.15, 0.4)].concat(), limits).is_empty());
        // Header lines running on along a wall that carries on are no opening.
        let on = vec![[[0.0, 4.0], [0.0, 6.0]], [[0.15, 4.0], [0.15, 6.0]]];
        let along_wall = [dashes(0.0, 6.0), dashes(0.15, 6.0)].concat();
        let mut longer = walls.clone();
        longer.retain(|l| *l != [[0.0, 1.15], [0.15, 1.15]]);
        longer.extend([[[0.0, 1.15], [0.0, 0.0]], [[0.15, 1.15], [0.15, 0.0]]]);
        longer.extend(on);
        assert!(headed(&longer, &along_wall, limits).is_empty(), "{:?}", headed(&longer, &along_wall, limits));
    }

    #[test]
    fn a_header_line_shorter_than_its_pattern_comes_as_one_dash_and_still_marks_the_doorway() {
        // A stub 0.55 long, 0.2 thick, from an outer wall's face (x = 0); a
        // partition's face 1.25 across at x = 1.8, its end level with the
        // stub's lower face.
        let walls = vec![
            [[0.0, -0.3], [0.0, 0.0]],
            [[0.0, 0.2], [0.0, 2.2]],
            [[0.0, 0.0], [0.55, 0.0]],
            [[0.0, 0.2], [0.55, 0.2]],
            [[0.55, 0.2], [0.55, 0.0]],
            [[1.8, 0.0], [1.8, 2.2]],
            [[1.8, 0.0], [2.0, 0.0]],
            [[2.0, 0.0], [2.0, 4.2]],
        ];
        let limits = [0.005, 0.1, 6.0, 1.0];
        let pair = |from: f64, to: f64| vec![[[from, 0.0], [to, 0.0]], [[from, 0.2], [to, 0.2]]];
        // One fitted dash over two thirds of each line, drawn from the partition.
        let one = pair(1.8, 1.8 - 1.25 * 2.0 / 3.0);
        let out = headed(&walls, &one, limits);
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(out.iter().any(|&c| near(c, [[0.55, 0.0], [1.8, 0.0]])));
        assert!(out.iter().any(|&c| near(c, [[0.55, 0.2], [1.8, 0.2]])));
        // Under 0.6 of the way; two thirds touching neither end; or two
        // dashes joined: lines drawn part way, left as drawn.
        assert!(headed(&walls, &pair(1.8, 1.8 - 0.55 * 1.25), limits).is_empty());
        assert!(headed(&walls, &pair(1.7, 1.7 - 1.25 * 2.0 / 3.0), limits).is_empty());
        let two = [pair(1.8, 1.4), pair(1.35, 1.0)].concat();
        assert!(headed(&walls, &two, limits).is_empty());
        // A third line between the faces: a pattern's lines, not a header's.
        let planks = [one.clone(), vec![[[1.8, 0.1], [1.0, 0.1]]]].concat();
        assert!(headed(&walls, &planks, limits).is_empty());
    }

    #[test]
    fn a_wall_stopping_just_short_of_a_wall_face_meets_it() {
        // An outer wall's face along x = 0; a partition 0.15 thick, its end
        // left open, stops 47 mm short of it.
        let mut lines = vec![
            [[0.0, -2.0], [0.0, 2.0]],
            [[-0.2, -2.0], [-0.2, 2.0]],
            [[0.047, -0.075], [1.5, -0.075]],
            [[0.047, 0.075], [1.5, 0.075]],
        ];
        let out = close(&lines, 0.002, 0.1, 6.0, 1.0);
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(out.iter().any(|&l| near_tol(l, [[0.047, -0.075], [0.0, -0.075]])), "{out:?}");
        assert!(out.iter().any(|&l| near_tol(l, [[0.047, 0.075], [0.0, 0.075]])), "{out:?}");
        // Capped, the same.
        lines.push([[0.047, -0.075], [0.047, 0.075]]);
        assert_eq!(close(&lines, 0.002, 0.1, 6.0, 1.0).len(), 2);
        // A single line stopping short, or a wall stopping further off, is left as drawn.
        let single = vec![lines[0], lines[1], lines[2]];
        assert!(close(&single, 0.002, 0.1, 6.0, 1.0).is_empty());
        let far: Vec<_> =
            lines[..4].iter().map(|&[a, b]| if a[0] > 0.0 { [[0.15, a[1]], b] } else { [a, b] }).collect();
        assert!(close(&far, 0.002, 0.1, 6.0, 1.0).is_empty());
        // A door's leaf, 40 mm thick, stopping short of its swing's arc (drawn
        // in pieces), or anything stopping short of a line no longer than a
        // wall is thick, is left as drawn.
        let leaf = vec![lines[0], lines[1], [[0.047, -0.02], [0.9, -0.02]], [[0.047, 0.02], [0.9, 0.02]]];
        assert!(close(&leaf, 0.002, 0.1, 6.0, 1.0).is_empty());
        let stub = vec![[[0.0, -0.3], [0.0, 0.3]], lines[2], lines[3]];
        assert!(close(&stub, 0.002, 0.1, 6.0, 1.0).is_empty());
    }
}
