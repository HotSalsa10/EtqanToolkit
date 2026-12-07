//! Geometry of drawing on the plan (docs/DESIGN.md §5.2b): where a click
//! snaps to, AutoCAD's temporary ortho, and what a click picks among the
//! engineer's boundaries and tags. In drawing units.

use etk_rooms::boq::Setup;

use crate::rooms::Mark;

/// How a point snapped, shown by its marker as in AutoCAD.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SnapKind {
    /// The end of a line or a boundary point: a square.
    End,
    /// The nearest point on a wall line: an ×.
    Near,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Snap {
    pub at: [f64; 2],
    pub kind: SnapKind,
}

fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The point of segment `[a, b]` nearest to `p`.
fn nearest_on(p: [f64; 2], [a, b]: [[f64; 2]; 2]) -> [f64; 2] {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    if len2 == 0.0 {
        return a;
    }
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0);
    [a[0] + t * dx, a[1] + t * dy]
}

/// Where a click at `p` lands: the nearest end of a wall line or point of
/// `points` within `tolerance`, else the nearest point on a wall line
/// within it, else nowhere (the click stays where it is).
pub(crate) fn snap(p: [f64; 2], tolerance: f64, walls: &[[[f64; 2]; 2]], points: &[[f64; 2]]) -> Option<Snap> {
    let closest = |candidates: &mut dyn Iterator<Item = [f64; 2]>| {
        candidates
            .map(|c| (distance(p, c), c))
            .filter(|(d, _)| *d <= tolerance)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, c)| c)
    };
    let ends = &mut walls.iter().flat_map(|w| [w[0], w[1]]).chain(points.iter().copied());
    if let Some(at) = closest(ends) {
        return Some(Snap { at, kind: SnapKind::End });
    }
    let near = &mut walls.iter().map(|w| nearest_on(p, *w));
    closest(near).map(|at| Snap { at, kind: SnapKind::Near })
}

/// Where a click at `p` lands while a boundary with points `placed` is being
/// drawn: on its first point if that is in reach and the outline can close
/// (clicking it closes the outline, so it wins over any nearer end), else as
/// [`snap`], the placed points counting as boundary points.
pub(crate) fn snap_drawing(
    p: [f64; 2],
    tolerance: f64,
    walls: &[[[f64; 2]; 2]],
    points: &[[f64; 2]],
    placed: &[[f64; 2]],
) -> Option<Snap> {
    if let Some(&first) = placed.first()
        && placed.len() >= 3
        && distance(p, first) <= tolerance
    {
        return Some(Snap { at: first, kind: SnapKind::End });
    }
    let points: Vec<[f64; 2]> = points.iter().chain(placed).copied().collect();
    snap(p, tolerance, walls, &points)
}

/// AutoCAD's ortho: `p` moved onto the horizontal or vertical through `from`,
/// whichever is closer.
pub(crate) fn ortho(from: [f64; 2], p: [f64; 2]) -> [f64; 2] {
    if (p[0] - from[0]).abs() >= (p[1] - from[1]).abs() { [p[0], from[1]] } else { [from[0], p[1]] }
}

/// The boundary or tag within `tolerance` of `p`, the nearest one; a tag
/// wins a tie, being the smaller target.
pub(crate) fn mark_at(setup: &Setup, p: [f64; 2], tolerance: f64) -> Option<Mark> {
    let tags = setup.tags.iter().enumerate().map(|(i, t)| (distance(p, t.at), Mark::Tag(i)));
    let lines = setup.boundaries.iter().enumerate().filter_map(|(i, b)| {
        b.windows(2)
            .map(|w| distance(p, nearest_on(p, [w[0], w[1]])))
            .min_by(f64::total_cmp)
            .map(|d| (d, Mark::Boundary(i)))
    });
    tags.chain(lines).filter(|(d, _)| *d <= tolerance).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, m)| m)
}

/// Every point of the setup's boundaries, for snapping.
pub(crate) fn points(setup: &Setup) -> Vec<[f64; 2]> {
    setup.boundaries.iter().flatten().copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use etk_rooms::boq::Tag;

    const WALLS: [[[f64; 2]; 2]; 2] = [[[0.0, 0.0], [10.0, 0.0]], [[10.0, 0.0], [10.0, 5.0]]];

    #[test]
    fn the_first_point_closes_even_beside_a_nearer_end() {
        // An outline started 0.3 from the wall corner (10, 0); the click
        // lands 0.1 from the corner and 0.2 from the first point.
        let placed = [[10.3, 0.0], [10.3, 4.0], [12.0, 4.0]];
        let click = [10.1, 0.0];
        assert_eq!(snap(click, 0.5, &WALLS, &placed).map(|s| s.at), Some([10.0, 0.0]), "plain snapping");
        assert_eq!(snap_drawing(click, 0.5, &WALLS, &[], &placed).map(|s| s.at), Some([10.3, 0.0]));
        // Not before the outline can close, nor out of reach.
        assert_eq!(snap_drawing(click, 0.5, &WALLS, &[], &placed[..2]).map(|s| s.at), Some([10.0, 0.0]));
        assert_eq!(snap_drawing([5.0, 0.2], 0.5, &WALLS, &[], &placed).map(|s| s.at), Some([5.0, 0.0]));
        // Placed points snap like boundary points.
        assert_eq!(snap_drawing([12.2, 4.1], 0.5, &WALLS, &[], &placed).map(|s| s.at), Some([12.0, 4.0]));
    }

    #[test]
    fn clicks_snap_to_ends_first_then_onto_lines() {
        // Near an end: the end, though the line is closer.
        assert_eq!(snap([9.7, 0.1], 0.5, &WALLS, &[]), Some(Snap { at: [10.0, 0.0], kind: SnapKind::End }));
        // Along a line: straight onto it.
        assert_eq!(snap([4.0, 0.3], 0.5, &WALLS, &[]), Some(Snap { at: [4.0, 0.0], kind: SnapKind::Near }));
        // Boundary points count as ends.
        assert_eq!(snap([4.0, 2.1], 0.5, &WALLS, &[[4.0, 2.0]]), Some(Snap { at: [4.0, 2.0], kind: SnapKind::End }));
        // Too far from everything: no snap.
        assert_eq!(snap([4.0, 2.0], 0.5, &WALLS, &[]), None);
        // The nearest of two ends in reach.
        let both = [[[0.0, 0.0], [1.0, 0.0]], [[1.2, 0.0], [3.0, 0.0]]];
        assert_eq!(snap([1.15, 0.0], 0.5, &both, &[]).unwrap().at, [1.2, 0.0]);
        // Past a line's end, its end, not a point beyond it.
        assert_eq!(snap([12.0, -0.2], 2.1, &WALLS[..1], &[]).unwrap(), Snap { at: [10.0, 0.0], kind: SnapKind::End });
        assert_eq!(nearest_on([12.0, 1.0], WALLS[0]), [10.0, 0.0]);
        assert_eq!(nearest_on([3.0, 1.0], [[2.0, 2.0], [2.0, 2.0]]), [2.0, 2.0]);
    }

    #[test]
    fn ortho_keeps_the_longer_direction() {
        assert_eq!(ortho([1.0, 1.0], [5.0, 2.0]), [5.0, 1.0]);
        assert_eq!(ortho([1.0, 1.0], [2.0, -5.0]), [1.0, -5.0]);
    }

    #[test]
    fn a_click_picks_the_nearest_boundary_or_tag_in_reach() {
        let setup = Setup {
            boundaries: vec![vec![[0.0, 0.0], [10.0, 0.0]], vec![[0.0, 3.0], [10.0, 3.0], [10.0, 6.0]]],
            tags: vec![Tag { number: "G-1".into(), name: String::new(), at: [5.0, 2.8] }],
            ..Setup::default()
        };
        assert_eq!(mark_at(&setup, [5.0, 0.2], 0.5), Some(Mark::Boundary(0)));
        assert_eq!(mark_at(&setup, [10.2, 5.0], 0.5), Some(Mark::Boundary(1)), "on its second segment");
        assert_eq!(mark_at(&setup, [5.0, 2.9], 0.5), Some(Mark::Tag(0)), "the tag is nearer than the line");
        assert_eq!(mark_at(&setup, [5.0, 1.5], 0.5), None);
        assert_eq!(points(&setup).len(), 5);
    }
}
