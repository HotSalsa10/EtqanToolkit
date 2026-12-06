//! Islands of content.
//!
//! Real drawings often hold a stray object far from everything else, or parts
//! drawn at very different scales, so plain "zoom extents" can show almost
//! nothing. Grouping items into islands lets the viewer zoom to the content
//! that matters and offer the other islands as places to jump to.

use crate::Rect;

/// One island of content.
#[derive(Clone, Debug)]
pub struct Cluster {
    pub bounds: Rect,
    pub items: usize,
}

/// Cells per side of the occupancy grid. Gaps wider than 1/64 of the
/// drawing's extents separate islands.
const GRID: usize = 64;

/// Islands of item boxes, largest (by item count) first.
///
/// Each item is counted in the grid cell holding its centre; neighbouring
/// non-empty cells (8-connected) join one island.
pub fn find(boxes: &[[f64; 4]], bounds: Rect) -> Vec<Cluster> {
    if boxes.is_empty() || bounds.is_empty() {
        return Vec::new();
    }
    let w = bounds.width().max(f64::MIN_POSITIVE);
    let h = bounds.height().max(f64::MIN_POSITIVE);
    let cell_of = |v: f64, min: f64, size: f64| -> usize {
        (((v - min) / size) * GRID as f64).clamp(0.0, (GRID - 1) as f64) as usize
    };
    let mut count = vec![0usize; GRID * GRID];
    let mut cell_bounds = vec![Rect::EMPTY; GRID * GRID];
    for b in boxes {
        let gx = cell_of((b[0] + b[2]) * 0.5, bounds.min[0], w);
        let gy = cell_of((b[1] + b[3]) * 0.5, bounds.min[1], h);
        let k = gy * GRID + gx;
        count[k] += 1;
        cell_bounds[k] = cell_bounds[k].union(&Rect::new([b[0], b[1]], [b[2], b[3]]));
    }

    let mut seen = vec![false; GRID * GRID];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..GRID * GRID {
        if count[start] == 0 || seen[start] {
            continue;
        }
        let mut c = Cluster { bounds: Rect::EMPTY, items: 0 };
        seen[start] = true;
        stack.push(start);
        while let Some(k) = stack.pop() {
            c.items += count[k];
            c.bounds = c.bounds.union(&cell_bounds[k]);
            let (x, y) = ((k % GRID) as isize, (k / GRID) as isize);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= GRID as isize || ny >= GRID as isize {
                        continue;
                    }
                    let n = ny as usize * GRID + nx as usize;
                    if count[n] > 0 && !seen[n] {
                        seen[n] = true;
                        stack.push(n);
                    }
                }
            }
        }
        out.push(c);
    }
    out.sort_by(|a, b| b.items.cmp(&a.items));
    out
}

/// Bounds of the islands holding at least 0.5% of all items: the drawing
/// without small strays. Falls back to the largest island, then to `bounds`.
pub fn content(clusters: &[Cluster], total: usize, bounds: Rect) -> Rect {
    let min_items = (total as f64 * 0.005).ceil() as usize;
    let r = clusters
        .iter()
        .filter(|c| c.items >= min_items.max(1))
        .fold(Rect::EMPTY, |r, c| r.union(&c.bounds));
    if !r.is_empty() {
        r
    } else {
        clusters.first().map(|c| c.bounds).unwrap_or(bounds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f64, y: f64) -> [f64; 4] {
        [x, y, x + 1.0, y + 1.0]
    }

    #[test]
    fn a_far_stray_is_its_own_island_and_left_out_of_content() {
        // 1,000 items near the origin and one stray 10,000 units away.
        let mut boxes: Vec<[f64; 4]> = (0..1000).map(|i| square((i % 40) as f64, (i / 40) as f64)).collect();
        boxes.push(square(10_000.0, 10_000.0));
        let bounds = boxes.iter().fold(Rect::EMPTY, |r, b| r.union(&Rect::new([b[0], b[1]], [b[2], b[3]])));
        let islands = find(&boxes, bounds);
        assert_eq!(islands.len(), 2);
        assert_eq!(islands[0].items, 1000);
        let c = content(&islands, boxes.len(), bounds);
        assert!(c.max[0] < 100.0 && c.max[1] < 100.0, "content should exclude the stray: {c:?}");
    }

    #[test]
    fn empty_input_gives_no_islands() {
        assert!(find(&[], Rect::EMPTY).is_empty());
        let b = Rect::new([0.0, 0.0], [1.0, 1.0]);
        assert_eq!(content(&[], 0, b), b);
    }
}
