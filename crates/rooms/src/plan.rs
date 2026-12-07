//! What rooms are found from: the wall lines and room tags in part of a drawing.

use etk_drawing::{Drawing, Rect, flags, to_drawing};

/// Lines and tags in drawing units.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub lines: Vec<[[f64; 2]; 2]>,
    pub labels: Vec<Label>,
    /// Lines the engineer drew across spaces ([`crate::boq::Setup`]): they
    /// divide spaces like walls do, but are never walls themselves.
    pub splits: Vec<[[f64; 2]; 2]>,
    /// Outlines the engineer drew, closed: each is one space, whatever lines
    /// run inside it. Where a drawn line runs along one, that is a wall.
    pub zones: Vec<Vec<[f64; 2]>>,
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
    const NOT: [&str; 11] = ["PATT", "HATCH", "IDEN", "TEXT", "DIM", "SYMB", "NOTE", "HIDDEN", "ELEV", "FILL", "TITLE"];
    const NOT_WORDS: [&str; 2] = ["NO", "TAG"];
    let has_word = |list: &[&str]| n.split(|c: char| !c.is_alphanumeric()).any(|w| list.contains(&w));
    (BOUNDS.iter().any(|w| n.contains(w)) || has_word(&WORDS))
        && !NOT.iter().any(|w| n.contains(w))
        && !has_word(&NOT_WORDS)
}

/// Room tags: names and numbers on an area or room layer.
pub fn is_tag_layer(name: &str) -> bool {
    let n = name.to_uppercase();
    ["AREA", "ROOM", "SPACE", "غرف"].iter().any(|w| n.contains(w)) && !n.contains("PATT")
}

/// The boundary lines and room tags of `d` inside `area`, by layer name
/// ([`is_boundary_layer`], [`is_tag_layer`]). Hidden layers count too: rooms
/// don't change when a layer is switched off.
pub fn plan(d: &Drawing, area: Rect) -> Plan {
    let bound: Vec<bool> = d.layers.iter().map(|l| is_boundary_layer(&l.name)).collect();
    let tag: Vec<bool> = d.layers.iter().map(|l| is_tag_layer(&l.name)).collect();
    let inside = |p: [f64; 2]| p[0] >= area.min[0] && p[0] <= area.max[0] && p[1] >= area.min[1] && p[1] <= area.max[1];

    let mut lines = Vec::new();
    let s = &d.strokes;
    for i in 0..s.len() {
        if !bound[s.layer[i] as usize] || s.flags[i] & flags::DOT != 0 {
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

    let mut labels = Vec::new();
    let t = &d.texts;
    for i in 0..t.len() {
        if !tag[t.layer[i] as usize] {
            continue;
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
        if t.text[i].trim().is_empty() || !inside(at) {
            continue;
        }
        labels.push(Label { text: t.text[i].to_string(), at, height });
    }
    Plan { lines, labels, splits: Vec::new(), zones: Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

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
