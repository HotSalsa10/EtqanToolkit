//! What rooms are found from: the wall lines and room tags in part of a drawing.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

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
pub fn is_tag_layer(name: &str) -> bool {
    let n = name.to_uppercase();
    ["AREA", "ROOM", "SPACE", "غرف"].iter().any(|w| n.contains(w)) && !n.contains("PATT")
}

/// The boundary lines and room tags of `d` inside `area`, by layer name
/// ([`is_boundary_layer`], [`is_tag_layer`]). Hidden layers count too: rooms
/// don't change when a layer is switched off.
pub fn plan(d: &Drawing, area: Rect) -> Plan {
    let tag: Vec<bool> = d.layers.iter().map(|l| is_tag_layer(&l.name)).collect();
    let labels = texts_in(d, area).filter(|(i, _)| tag[d.texts.layer[*i] as usize]).map(|(_, l)| l).collect();
    Plan { lines: lines_in(d, area), labels, splits: Vec::new(), zones: Vec::new() }
}

/// The boundary lines of `d` reaching into `area`.
fn lines_in(d: &Drawing, area: Rect) -> Vec<[[f64; 2]; 2]> {
    let bound: Vec<bool> = d.layers.iter().map(|l| is_boundary_layer(&l.name)).collect();
    let mut lines = Vec::new();
    let s = &d.strokes;
    for i in 0..s.len() {
        // Not a hatch's pattern: columns are often hatched on their own
        // layer, and two of them a room apart have lines of one pattern in
        // line with each other, which read as a wall's face with an opening.
        if !bound[s.layer[i] as usize] || s.flags[i] & (flags::DOT | flags::HATCH) != 0 {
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
    let lines = lines_in(d, area);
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
    (Plan { lines, labels, splits: Vec::new(), zones: Vec::new() }, names)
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
fn beside(name: &Label, number: &Label) -> bool {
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
    let p = Plan {
        lines: lines.to_vec(),
        labels: named.iter().map(|(_, l)| l.clone()).collect(),
        splits: Vec::new(),
        zones: Vec::new(),
    };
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

    #[test]
    fn a_hatch_pattern_on_a_wall_layer_bounds_nothing() {
        let mut d = Drawing::from_polylines(
            &[("S-COLS", [255, 255, 255])],
            &[(0, vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]), (0, vec![[0.0, 0.2], [0.8, 1.0]])],
        );
        d.strokes.flags[1] |= flags::HATCH;
        let p = plan(&d, Rect::new([-1.0, -1.0], [20.0, 20.0]));
        assert_eq!(p.lines, vec![[[0.0, 0.0], [1.0, 0.0]], [[1.0, 0.0], [1.0, 1.0]]]);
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
