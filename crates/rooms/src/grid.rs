//! One grid for all of a plan's geometry, tied to the drawing.
//!
//! The geometry library works on integers. Given floats, each call fitted a
//! grid of its own to what it was given, so whatever else was in view moved
//! a room's corners by fractions of a micrometre, and where a wall ran into
//! a round column that decided whether a spike of no width, as long as the
//! fill, was left on the room's outline: 0.6 m more wall in one view than
//! the next. Here a drawing's points go on a micrometre lattice tied to its
//! origin, and the geometry runs on a nanometre grid. The same wall gives
//! the same integers whatever else is in view, a copy of a floor gives the
//! same shapes moved, and the library's rounding stays far below what is
//! measured. [`Grid::simplify`] takes off what lines' square ends and that
//! rounding still leave.

use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay::{IntOverlayOptions, Overlay, ShapeType};
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::core::solver::{Precision, Solver};
use i_overlay::i_float::int::angle::Angle;
use i_overlay::i_float::int::point::IntPoint;
use i_overlay::mesh::int::outline::offset::IntOutlineOffset;
use i_overlay::mesh::int::style::{IntLineJoin, IntOutlineStyle};
use i_overlay::string::slice::IntSlice;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::{Contour, signed_area};

/// Drawing points go on a lattice this fine, in metres. A copy of a floor
/// drawn a whole number of micrometres along lands on it the same way.
const LATTICE_M: f64 = 1e-6;
/// Lattice steps per grid step: the geometry runs a thousand times finer.
const STEPS: i64 = 1000;
/// A corner cutting off less than this goes before measuring, in square metres.
const CORNER_M2: f64 = 1e-6;
/// How near a point a crossing in a stroke snaps onto it, at first: the
/// library takes the radius squared as a power of two, so 2^11 grid steps,
/// about two lattice steps; it widens each round that still rounds a
/// crossing. From one grid step, the library's start, the same rooms took
/// two to three times as long.
const SNAP_START: usize = 22;
/// How far from the drawing's origin a point may lie, in grid steps: two
/// million kilometres, inside the geometry library's range (2^62) with room
/// for its rounding.
const ABSOLUTE: f64 = (1u64 << 61) as f64;
/// How far from where local coordinates start a point may lie, in grid
/// steps: 9,000 km, while floats still hold every step exactly.
const FURTHEST: f64 = (1u64 << 53) as f64;

type Ints = Vec<IntPoint<i64>>;

/// The grid, and local coordinates near the plan: points on the grid stay
/// on it through floats, as whole multiples of its step.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Grid {
    /// Drawing units per grid step.
    step: f64,
    /// Drawing units per lattice step.
    lattice: f64,
    /// [`CORNER_M2`] in square drawing units.
    corner: f64,
    /// Where local coordinates start, in grid steps from the drawing's origin.
    origin: [i64; 2],
}

impl Grid {
    /// The grid for a drawing in `unit_m`, with local coordinates starting near `near`.
    pub(crate) fn new(unit_m: f64, near: [f64; 2]) -> Grid {
        let lattice = LATTICE_M / unit_m;
        let corner = CORNER_M2 / (unit_m * unit_m);
        let mut grid = Grid { step: lattice / STEPS as f64, lattice, corner, origin: [0, 0] };
        if near.iter().all(|v| (v / grid.step).abs() < ABSOLUTE) {
            grid.origin = grid.on_lattice(near);
        }
        grid
    }

    /// `p` is on the grid: in the library's range, and near enough to where
    /// local coordinates start for floats to hold its every step.
    pub(crate) fn holds(&self, p: [f64; 2]) -> bool {
        p.iter().zip(self.origin).all(|(v, o)| {
            let steps = v / self.step;
            steps.abs() < ABSOLUTE && (steps - o as f64).abs() < FURTHEST
        })
    }

    /// A drawing point on the lattice, in local coordinates. Only for points
    /// the grid [`holds`](Self::holds).
    pub(crate) fn local(&self, p: [f64; 2]) -> [f64; 2] {
        let [x, y] = self.on_lattice(p);
        self.float(IntPoint::new(x, y))
    }

    /// A local point in the drawing.
    pub(crate) fn world(&self, p: [f64; 2]) -> [f64; 2] {
        let q = self.int(p);
        [q.x as f64 * self.step, q.y as f64 * self.step]
    }

    /// The segments of `paths` drawn `width` wide with square ends, merged
    /// into shapes; segments of no length draw nothing. A segment's corners
    /// are whole grid steps from its ends, so a wall gives the same integers
    /// whatever else is in view, and a copy of it the same moved.
    pub(crate) fn stroke(&self, paths: &[Contour], width: f64) -> Vec<Vec<Contour>> {
        let half = width / 2.0 / self.step;
        let solver = Solver::with_precision(Precision { start: SNAP_START, progression: 1 });
        let corners = 4 * paths.iter().map(|path| path.len().saturating_sub(1)).sum::<usize>();
        let mut merged = Overlay::new_custom(corners, IntOverlayOptions::default(), solver);
        for w in paths.iter().flat_map(|path| path.windows(2)) {
            let (a, b) = (self.int(w[0]), self.int(w[1]));
            let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
            let length = dx.hypot(dy);
            if length == 0.0 {
                continue;
            }
            // Half the width along the segment, and across it to the left.
            let along = [(dx / length * half).round() as i64, (dy / length * half).round() as i64];
            let left = [-along[1], along[0]];
            // `p` moved `s` halves along and `t` across.
            let at = |p: IntPoint<i64>, s: i64, t: i64| {
                IntPoint::new(p.x + s * along[0] + t * left[0], p.y + s * along[1] + t * left[1])
            };
            let corners = [at(a, -1, -1), at(b, 1, -1), at(b, 1, 1), at(a, -1, 1)];
            merged.add_path_iter(corners.into_iter(), ShapeType::Subject);
        }
        self.floats(merged.overlay(OverlayRule::Subject, FillRule::NonZero))
    }

    /// `contours` grown by `by`, or shrunk if it is negative. Growing keeps
    /// corners down to about 6° sharp, as shrinking brings them back.
    /// Shrinking keeps corners of a right angle or wider and cuts a sharper
    /// notch off one offset out, nearer what a round shrink would leave:
    /// growing a room round a column nearly as wide as the fill leaves a
    /// notch of 10° between the column's corners, and mitred to its point,
    /// shrinking it would draw a spike ten times the fill long into the room.
    pub(crate) fn outline(&self, contours: &[Contour], by: f64) -> Vec<Vec<Contour>> {
        let sharpest = if by < 0.0 { std::f64::consts::FRAC_PI_2 } else { 0.1 };
        let miter = Angle::from_radians(sharpest).expect("a finite angle");
        let style = IntOutlineStyle::new(self.len(by)).line_join(IntLineJoin::Miter(miter));
        self.floats(self.ints(contours).outline(&style).unwrap_or_default())
    }

    /// `subject` combined with `clip` by `rule`.
    pub(crate) fn overlay(
        &self,
        subject: &[Contour],
        clip: &[Contour],
        rule: OverlayRule,
        fill: FillRule,
    ) -> Vec<Vec<Contour>> {
        self.floats(Overlay::from_subj_and_clip(&self.ints(subject), &self.ints(clip)).overlay(rule, fill))
    }

    /// `shape` cut along `lines`.
    pub(crate) fn slice(&self, shape: &[Contour], lines: &[Contour]) -> Vec<Vec<Contour>> {
        self.floats(self.ints(shape).slice_by_paths(&self.ints(lines), FillRule::EvenOdd))
    }

    /// `c` without the corners that cut off less than a square millimetre,
    /// the smallest first (Visvalingam's method): a tooth where two lines'
    /// square ends overlap at an angle, a spike or a slit of no width that
    /// growing and shrinking a shape can leave, a point on a straight edge.
    /// Empty if what is left is that small.
    pub(crate) fn simplify(&self, c: &[[f64; 2]]) -> Contour {
        let n = c.len();
        if n < 3 {
            return Vec::new();
        }
        // What the corner at `b` cuts off: the triangle it makes with its
        // neighbours. At the tip of a spike or a slit of no width, its sides
        // at most two lattice steps apart where the shorter ends, it is the
        // spike's own area, not that of an edge it carries straight on from.
        let cut = |a: [f64; 2], b: [f64; 2], d: [f64; 2]| {
            let (u, v) = ([a[0] - b[0], a[1] - b[1]], [d[0] - b[0], d[1] - b[1]]);
            let twice = (u[0] * v[1] - u[1] * v[0]).abs();
            let (lu, lv) = (u[0].hypot(u[1]), v[0].hypot(v[1]));
            let (long, short) = (lu.max(lv), lu.min(lv));
            let spike = u[0] * v[0] + u[1] * v[1] > 0.0 && twice <= 2.0 * self.lattice * long;
            if spike { twice * short / long / 2.0 } else { twice / 2.0 }
        };
        let mut prev: Vec<usize> = (0..n).map(|i| (i + n - 1) % n).collect();
        let mut next: Vec<usize> = (0..n).map(|i| (i + 1) % n).collect();
        // A corner's entry is stale once a neighbour has gone.
        let mut version = vec![0u32; n];
        let mut alive = vec![true; n];
        // Areas are never negative, so their bits sort as they do.
        let mut heap: BinaryHeap<Reverse<(u64, usize, u32)>> =
            (0..n).map(|i| Reverse((cut(c[prev[i]], c[i], c[next[i]]).to_bits(), i, 0))).collect();
        let mut left = n;
        while let Some(Reverse((area, i, v))) = heap.pop() {
            if !alive[i] || v != version[i] {
                continue;
            }
            if f64::from_bits(area) >= self.corner || left == 3 {
                break;
            }
            alive[i] = false;
            left -= 1;
            let (p, q) = (prev[i], next[i]);
            next[p] = q;
            prev[q] = p;
            for j in [p, q] {
                version[j] += 1;
                heap.push(Reverse((cut(c[prev[j]], c[j], c[next[j]]).to_bits(), j, version[j])));
            }
        }
        let kept: Contour = (0..n).filter(|&i| alive[i]).map(|i| c[i]).collect();
        if signed_area(&kept).abs() < self.corner { Vec::new() } else { kept }
    }

    /// `shape`, its outside first, [`simplify`](Self::simplify)d; `None` if
    /// its outside is too small to keep.
    pub(crate) fn simplify_shape(&self, shape: &[Contour]) -> Option<Vec<Contour>> {
        let outside = self.simplify(shape.first()?);
        if outside.is_empty() {
            return None;
        }
        Some(
            std::iter::once(outside)
                .chain(shape[1..].iter().map(|c| self.simplify(c)).filter(|c| !c.is_empty()))
                .collect(),
        )
    }

    /// The lattice point nearest `p`, in grid steps from the drawing's origin.
    fn on_lattice(&self, p: [f64; 2]) -> [i64; 2] {
        p.map(|v| ((v / self.lattice).round() as i64).saturating_mul(STEPS))
    }

    /// A length in drawing units, in grid steps.
    fn len(&self, d: f64) -> i64 {
        (d / self.step).round() as i64
    }

    /// A local point in grid steps from the drawing's origin.
    fn int(&self, p: [f64; 2]) -> IntPoint<i64> {
        IntPoint::new(self.len(p[0]).saturating_add(self.origin[0]), self.len(p[1]).saturating_add(self.origin[1]))
    }

    fn float(&self, p: IntPoint<i64>) -> [f64; 2] {
        [p.x.saturating_sub(self.origin[0]) as f64 * self.step, p.y.saturating_sub(self.origin[1]) as f64 * self.step]
    }

    fn ints(&self, contours: &[Contour]) -> Vec<Ints> {
        contours.iter().map(|c| c.iter().map(|p| self.int(*p)).collect()).collect()
    }

    fn floats(&self, shapes: Vec<Vec<Ints>>) -> Vec<Vec<Contour>> {
        shapes
            .into_iter()
            .map(|s| s.into_iter().map(|c| c.into_iter().map(|p| self.float(p)).collect()).collect())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::perimeter;

    /// A unit square, anticlockwise, with `extra` inserted on its right side.
    fn square_with(g: &Grid, extra: &[[f64; 2]]) -> Contour {
        let mut c = vec![[0.0, 0.0], [1.0, 0.0]];
        c.extend(extra);
        c.extend([[1.0, 1.0], [0.0, 1.0]]);
        c.into_iter().map(|p| g.local(p)).collect()
    }

    #[test]
    fn what_cuts_off_less_than_a_square_millimetre_goes() {
        let g = Grid::new(1.0, [0.0, 0.0]);
        let plain = |c: &Contour| (perimeter(c) - 4.0).abs() < 1e-9 && (signed_area(c) - 1.0).abs() < 1e-9;
        // A spike 0.3 m long and 1 µm wide, as growing and shrinking can leave.
        let spike = square_with(&g, &[[1.0, 0.5], [1.3, 0.5], [1.3, 0.500001], [1.0, 0.500001]]);
        assert!(plain(&g.simplify(&spike)), "{:?}", g.simplify(&spike));
        // The same spike carrying straight on from an edge 3 m long: its
        // tip and the edge make a triangle of 1.65 mm², but the spike
        // itself is 0.15 mm², and goes.
        let on: Contour =
            [[0.0, 0.0], [3.3, 0.0], [3.0, 0.000001], [3.0, 3.0], [0.0, 3.0]].map(|p| g.local(p)).to_vec();
        let kept = g.simplify(&on);
        assert!(kept.len() == 4 && (perimeter(&kept) - 12.0).abs() < 1e-5, "{kept:?}");
        // A sharp corner beside a short edge is no spike: taking it off
        // would cut off 2,500 mm².
        let sharp: Contour =
            [[0.0, 0.0], [5.0, 0.0], [4.9995, 0.001], [4.9995, 5.0], [0.0, 5.0]].map(|p| g.local(p)).to_vec();
        assert_eq!(g.simplify(&sharp).len(), 5);
        // A slit, the same into the square.
        let slit = square_with(&g, &[[1.0, 0.5], [0.7, 0.5], [0.7, 0.500001], [1.0, 0.500001]]);
        assert!(plain(&g.simplify(&slit)));
        // A tooth 0.4 mm proud and 4.6 mm long, where two lines' square ends overlap.
        let tooth = square_with(&g, &[[1.0, 0.5], [1.0004, 0.5023], [1.0, 0.5046]]);
        assert!(plain(&g.simplify(&tooth)));
        // A step of 2 mm is drawn, and stays.
        let step = square_with(&g, &[[1.0, 0.5], [1.002, 0.5], [1.002, 1.0]]);
        let kept = g.simplify(&step);
        assert_eq!(kept.len(), step.len() - 1, "only the point on the straight edge goes: {kept:?}");
        // Too small to keep at all.
        assert!(g.simplify(&[[0.0, 0.0], [0.0005, 0.0], [0.0005, 0.0005], [0.0, 0.0005]]).is_empty());
    }

    #[test]
    fn a_stroke_is_a_rectangle_with_square_ends() {
        let g = Grid::new(1.0, [512_345.67, -287_654.32]);
        // 3 m on a 3-4-5 slope, 0.2 m wide: 3.2 m by 0.2 m.
        let segment = vec![g.local([512_345.0, -287_654.0]), g.local([512_346.8, -287_651.6])];
        let shapes = g.stroke(&[segment], 0.2);
        assert_eq!(shapes.len(), 1, "{shapes:?}");
        let outline = &shapes[0][0];
        assert!((signed_area(outline).abs() - 0.64).abs() < 1e-9, "{outline:?}");
        assert!((perimeter(outline) - 6.8).abs() < 1e-9, "{outline:?}");
    }

    #[test]
    fn points_go_on_the_lattice_tied_to_the_drawing() {
        // The same point in grids started from different places.
        let p = [634750.123_456_7, -332118.765_432_1];
        let (a, b) = (Grid::new(1.0, [634700.0, -332100.0]), Grid::new(1.0, [10.0, 20.000_000_4]));
        assert_eq!(a.world(a.local(p)), b.world(b.local(p)));
        let near = |q: [f64; 2], r: [f64; 2]| (q[0] - r[0]).abs() < 1e-9 && (q[1] - r[1]).abs() < 1e-9;
        assert!(near(a.world(a.local(p)), [634750.123_457, -332118.765_432]), "{:?}", a.world(a.local(p)));
        // In millimetres, the same micrometre.
        let mm = Grid::new(0.001, [0.0, 0.0]);
        assert!(near(mm.world(mm.local([1_234.567_89, 0.000_4])), [1234.568, 0.0]));
        assert!(!a.holds([1e10, 0.0]));
        // A plan 9,300 km out holds its own points, not ones 9,300 km away.
        let far = Grid::new(1.0, [712_345.0, 9_314_567.0]);
        assert!(far.holds([712_400.0, 9_314_600.0]) && !far.holds([0.0, 0.0]));
    }
}
