//! What rooms are found from: the wall lines and room tags in part of a drawing.

use std::collections::{HashMap, HashSet};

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

    let labels = texts_in(d, area).filter(|(i, _)| tag[d.texts.layer[*i] as usize]).map(|(_, l)| l).collect();
    Plan { lines, labels, splits: Vec::new(), zones: Vec::new() }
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

/// The layer that most likely holds the room names in `area`, for drawings
/// whose names aren't on a layer named for them ([`is_tag_layer`]). Texts
/// that name a kind of room ([`is_room_word`]) are placed as tags; the layer
/// with the most different ones inside enclosed spaces wins, if it has at
/// least 3 and twice as many as any other layer. Door tags and window types
/// sit inside spaces too, but don't name rooms; room words in notes and
/// titles sit outside them.
pub fn guess_name_layer(d: &Drawing, area: Rect) -> Option<usize> {
    let mut p = plan(d, area);
    let named: Vec<(usize, Label)> = texts_in(d, area).filter(|(_, l)| is_room_word(&l.text)).collect();
    if p.lines.is_empty() || named.len() < 3 {
        return None;
    }
    p.labels = named.iter().map(|(_, l)| l.clone()).collect();
    let (_, found) = crate::guess_unit(&p)?;
    let open: HashSet<usize> = found.open_tags.into_iter().collect();
    let mut words: HashMap<u16, HashSet<&str>> = HashMap::new();
    for (k, (i, l)) in named.iter().enumerate() {
        if !open.contains(&k) {
            words.entry(d.texts.layer[*i]).or_default().insert(l.text.trim());
        }
    }
    let mut counts: Vec<(usize, u16)> = words.into_iter().map(|(layer, w)| (w.len(), layer)).collect();
    counts.sort_unstable_by(|a, b| b.cmp(a));
    let (top, layer) = *counts.first()?;
    let next = counts.get(1).map_or(0, |c| c.0);
    (top >= 3 && top >= 2 * next).then_some(usize::from(layer))
}

/// A text that names a kind of room, in English or Arabic: "BED ROOM",
/// "Kitchen", "WC 2", "غرفة نوم", "المطبخ". Words are matched from their start,
/// Arabic ones after "ال", "وال" or "بال".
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
        "صاله",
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
    let t = text.to_uppercase();
    t.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).any(|w| {
        let ar = ["وال", "بال", "ال"].iter().find_map(|p| w.strip_prefix(p)).unwrap_or(w);
        EN.iter().any(|e| w.starts_with(e)) || AR.iter().any(|a| ar.starts_with(a)) || AR_WHOLE.contains(&ar)
    })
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

    /// Three 4 × 4 m rooms in a row on a wall layer, and texts on layers 1–3.
    fn three_rooms(texts: &[(u16, &str, [f64; 2])]) -> Drawing {
        let white = [255, 255, 255];
        let rooms: Vec<(u16, Vec<[f64; 2]>)> = [0.0, 4.0, 8.0]
            .iter()
            .map(|&x| (0, vec![[x, 0.0], [x + 4.0, 0.0], [x + 4.0, 4.0], [x, 4.0], [x, 0.0]]))
            .collect();
        let labels: Vec<(u16, &str, [f64; 2], f64)> = texts.iter().map(|&(l, t, at)| (l, t, at, 0.3)).collect();
        Drawing::from_polylines(&[("A-WALL", white), ("NAMES", white), ("DOORS", white), ("NOTES", white)], &rooms)
            .with_labels(&labels)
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
    fn room_words() {
        for yes in
            ["BED ROOM", "Bedroom 2", "M.Bed Room", "WC", "Kitchen", "MEN MAJLES", "غرفة نوم", "المطبخ", "دورة مياه"]
        {
            assert!(is_room_word(yes), "{yes}");
        }
        for no in ["D01", "3.40", "FIXED", "AWNING", "GROUND FLOOR PLAN", "اتصال", "درجة", "G-1", "WP"] {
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
