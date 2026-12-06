//! Set TrueType text (docs/decisions/0004-truetype-text.md).
//!
//! acadrust says where each TrueType text goes but doesn't draw it. We find
//! the font, order right-to-left runs (Unicode bidi), join Arabic letters and
//! place glyphs with HarfBuzz's rules (harfrust), and keep each glyph's
//! outline once, in em units, for every copy to share.
//! Size and alignment follow AutoCAD as ezdxf measures it: the text height
//! is the height of a capital letter (checked against AutoCAD's prints).

use std::collections::HashMap;
use std::sync::Arc;

use harfrust::{Direction, FontRef, ShapeOptions, ShapePlan, ShaperData, UnicodeBuffer};
use skrifa::MetadataProvider;
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};

use crate::faces::{Face, Finder};

/// Fonts bigger than this aren't read (Arial Unicode MS is 23 MiB).
const FILE_MAX: u64 = 64 << 20;

/// What a glyph outline is made of. Each verb takes 1, 1, 2, 3 and 0 points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Move,
    Line,
    Quad,
    Cubic,
    Close,
}

/// A glyph's outline in em units (1.0 is the font's em), y up. TrueType
/// contours wind both ways; fill with the non-zero rule.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outline {
    pub verbs: Vec<Verb>,
    pub points: Vec<[f32; 2]>,
    /// min x, min y, max x, max y of the points.
    pub bounds: [f32; 4],
}

/// A glyph placed on a line: its outline, moved by `at` (em units).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    pub outline: u32,
    pub at: [f32; 2],
}

/// One line of text set in em units of its font, from the left end of the
/// baseline.
#[derive(Clone, Debug, Default)]
pub(crate) struct Line {
    pub glyphs: Vec<Glyph>,
    pub width: f32,
    /// Capital height and descender depth of the text's own font, in em.
    pub cap: f32,
    pub descender: f32,
}

struct Font {
    data: Arc<Vec<u8>>,
    index: u32,
    shaper: ShaperData,
    upem: f32,
    cap: f32,
    descender: f32,
    covers: HashMap<char, bool>,
}

impl Font {
    fn load(face: &Face) -> Option<Font> {
        if std::fs::metadata(&face.path).ok()?.len() > FILE_MAX {
            return None;
        }
        let data = Arc::new(std::fs::read(&face.path).ok()?);
        let font = FontRef::from_index(&data[..], face.index).ok()?;
        let metrics = font.metrics(Size::unscaled(), LocationRef::default());
        let upem = f32::from(metrics.units_per_em.max(1));
        let glyphs = font.glyph_metrics(Size::unscaled(), LocationRef::default());
        let charmap = font.charmap();
        let bounds = |ch: char| charmap.map(ch).and_then(|g| glyphs.bounds(g));
        // The capital height the font declares, as Windows reports it; ezdxf
        // measures "A". AutoCAD's prints match it within their rounding of
        // font sizes to half points (ADR-0004).
        let cap = metrics
            .cap_height
            .filter(|c| *c > 0.0)
            .or_else(|| bounds('H').map(|b| b.y_max))
            .filter(|c| *c > 0.0)
            .unwrap_or(metrics.ascent * 0.7);
        let descender = bounds('p').map(|b| -b.y_min).filter(|d| *d > 0.0).unwrap_or(-metrics.descent);
        let shaper = ShaperData::new(&font);
        Some(Font {
            data: data.clone(),
            index: face.index,
            shaper,
            upem,
            cap: cap / upem,
            descender: descender.max(0.0) / upem,
            covers: HashMap::new(),
        })
    }

    fn font_ref(&self) -> FontRef<'_> {
        FontRef::from_index(&self.data[..], self.index).expect("checked when loaded")
    }

    fn covers(&mut self, ch: char) -> bool {
        if let Some(c) = self.covers.get(&ch) {
            return *c;
        }
        let c = self.font_ref().charmap().map(ch).is_some();
        self.covers.insert(ch, c);
        c
    }
}

/// Sets lines of text, keeping fonts, shaping plans and outlines between them.
pub(crate) struct Typesetter {
    finder: Finder,
    fonts: Vec<Option<Font>>,
    faces: Vec<Face>,
    /// Indexes into `fonts`, loaded the first time a character needs them.
    fallbacks: Option<Vec<usize>>,
    plans: HashMap<(usize, Direction, harfrust::Script), ShapePlan>,
    outline_of: HashMap<(usize, u32), Option<u32>>,
    pub outlines: Vec<Outline>,
    lines: HashMap<(usize, String), Arc<Line>>,
}

impl Typesetter {
    pub fn new(finder: Finder) -> Typesetter {
        Typesetter {
            finder,
            fonts: Vec::new(),
            faces: Vec::new(),
            fallbacks: None,
            plans: HashMap::new(),
            outline_of: HashMap::new(),
            outlines: Vec::new(),
            lines: HashMap::new(),
        }
    }

    pub fn finder(&self) -> &Finder {
        &self.finder
    }

    /// The font's number, loading it the first time; `None` if it can't be read.
    pub fn font(&mut self, face: &Face) -> Option<usize> {
        let i = match self.faces.iter().position(|f| f == face) {
            Some(i) => i,
            None => {
                self.faces.push(face.clone());
                self.fonts.push(Font::load(face));
                self.faces.len() - 1
            }
        };
        self.fonts[i].is_some().then_some(i)
    }

    fn fallbacks(&mut self) -> Vec<usize> {
        if self.fallbacks.is_none() {
            let faces = self.finder.fallbacks();
            let list = faces.iter().filter_map(|f| self.font(f)).collect();
            self.fallbacks = Some(list);
        }
        self.fallbacks.clone().unwrap_or_default()
    }

    fn get(&mut self, font: usize) -> &mut Font {
        self.fonts[font].as_mut().expect("only loaded fonts are numbered")
    }

    /// The font to draw `ch` in: the text's own if it has it, else the one in
    /// use if that has it (keeps a word in one font), else a fallback.
    fn font_for(&mut self, ch: char, own: usize, current: Option<usize>) -> usize {
        if self.get(own).covers(ch) {
            return own;
        }
        if let Some(c) = current
            && self.get(c).covers(ch)
        {
            return c;
        }
        for f in self.fallbacks() {
            if self.get(f).covers(ch) {
                return f;
            }
        }
        // Nothing has it: the font's own "missing" box shows that.
        own
    }

    /// Set `text` in `font`; the same text in the same font is set once.
    pub fn line(&mut self, font: usize, text: &str) -> Arc<Line> {
        let key = (font, text.to_string());
        if let Some(line) = self.lines.get(&key) {
            return line.clone();
        }
        let line = Arc::new(self.set(font, text));
        self.lines.insert(key, line.clone());
        line
    }

    fn set(&mut self, own: usize, text: &str) -> Line {
        let (cap, descender) = (self.get(own).cap, self.get(own).descender);
        let mut line = Line { glyphs: Vec::new(), width: 0.0, cap, descender };
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        if text.trim().is_empty() {
            return line;
        }
        // AutoCAD lays every line out left to right, with Arabic words turned
        // round inside it: its prints put a leading space left of an Arabic
        // word and a trailing one right of it (ADR-0004).
        let bidi = unicode_bidi::ParagraphBidiInfo::new(&text, Some(unicode_bidi::Level::ltr()));
        let (levels, runs) = bidi.visual_runs(0..text.len());
        let mut pen = 0.0f32;
        for run in runs {
            let rtl = levels[run.start].is_rtl();
            // Split the run where the font changes, in reading order.
            let mut pieces: Vec<(usize, std::ops::Range<usize>)> = Vec::new();
            for (i, ch) in text[run.clone()].char_indices() {
                let at = run.start + i;
                let current = pieces.last().map(|p| p.0);
                let f = self.font_for(ch, own, current);
                match pieces.last_mut() {
                    Some((pf, range)) if *pf == f => range.end = at + ch.len_utf8(),
                    _ => pieces.push((f, at..at + ch.len_utf8())),
                }
            }
            if rtl {
                pieces.reverse();
            }
            for (f, range) in pieces {
                pen = self.shape(f, &text, range, rtl, pen, &mut line.glyphs);
            }
        }
        line.width = pen;
        line
    }

    /// Shape `text[range]` in font `f` from `pen` (em), adding its glyphs
    /// left to right; returns the pen after it.
    fn shape(
        &mut self,
        f: usize,
        text: &str,
        range: std::ops::Range<usize>,
        rtl: bool,
        mut pen: f32,
        out: &mut Vec<Glyph>,
    ) -> f32 {
        let mut buffer = UnicodeBuffer::new();
        buffer.push_str(&text[range.clone()]);
        // The letters around it, so a word split between fonts still joins.
        buffer.set_pre_context(&text[..range.start]);
        buffer.set_post_context(&text[range.end..]);
        buffer.set_direction(if rtl { Direction::RightToLeft } else { Direction::LeftToRight });
        buffer.guess_segment_properties();
        let key = (f, buffer.direction(), buffer.script());
        let shaped = {
            let font = self.fonts[f].as_ref().expect("only loaded fonts are numbered");
            let font_ref = font.font_ref();
            let shaper = font.shaper.shaper(&font_ref).build();
            let plan = self.plans.entry(key).or_insert_with(|| ShapePlan::new(&shaper, key.1, Some(key.2), None, &[]));
            shaper.shape(buffer, ShapeOptions::new().plan(Some(plan)))
        };
        let upem = self.get(f).upem;
        for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
            let at = [pen + pos.x_offset as f32 / upem, pos.y_offset as f32 / upem];
            if let Some(outline) = self.outline(f, info.glyph_id) {
                out.push(Glyph { outline, at });
            }
            pen += pos.x_advance as f32 / upem;
        }
        pen
    }

    /// The outline of glyph `glyph` of font `f`, stored once; `None` for
    /// glyphs with nothing to draw (spaces).
    fn outline(&mut self, f: usize, glyph: u32) -> Option<u32> {
        if let Some(o) = self.outline_of.get(&(f, glyph)) {
            return *o;
        }
        let font = self.fonts[f].as_ref().expect("only loaded fonts are numbered");
        let font_ref = font.font_ref();
        let mut pen = Pen { scale: 1.0 / font.upem, outline: Outline::default() };
        let drawn = font_ref
            .outline_glyphs()
            .get(skrifa::GlyphId::new(glyph))
            .and_then(|g| g.draw(DrawSettings::unhinted(Size::unscaled(), LocationRef::default()), &mut pen).ok());
        let id = (drawn.is_some() && !pen.outline.points.is_empty()).then(|| {
            let mut o = pen.outline;
            o.bounds = bounds(&o.points);
            self.outlines.push(o);
            (self.outlines.len() - 1) as u32
        });
        self.outline_of.insert((f, glyph), id);
        id
    }
}

fn bounds(points: &[[f32; 2]]) -> [f32; 4] {
    let mut b = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    for p in points {
        b = [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])];
    }
    b
}

struct Pen {
    scale: f32,
    outline: Outline,
}

impl Pen {
    fn push(&mut self, verb: Verb, points: &[f32]) {
        self.outline.verbs.push(verb);
        for [x, y] in points.as_chunks::<2>().0 {
            self.outline.points.push([x * self.scale, y * self.scale]);
        }
    }
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.push(Verb::Move, &[x, y]);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.push(Verb::Line, &[x, y]);
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.push(Verb::Quad, &[cx0, cy0, x, y]);
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.push(Verb::Cubic, &[cx0, cy0, cx1, cy1, x, y]);
    }
    fn close(&mut self) {
        self.push(Verb::Close, &[]);
    }
}

/// Text with AutoCAD's `\U+0628` codes as the letters they stand for, or
/// `None` if it has none. acadrust 0.6.9 turns each coded letter of
/// multi-line text into a text of its own, so Arabic stored this way
/// (most of it, in the office drawings) couldn't join. `\\` is a backslash.
fn unescape(text: &str) -> Option<String> {
    if !text.contains("\\U+") && !text.contains("\\u+") {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('\\') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let code = after
            .strip_prefix(['U', 'u'])
            .and_then(|a| a.strip_prefix('+'))
            .and_then(|a| a.get(..4))
            .filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|hex| char::from_u32(u32::from_str_radix(hex, 16).ok()?));
        match code {
            Some(ch) => {
                out.push(ch);
                rest = &after[6..];
            }
            None => {
                // Keep `\x` whole, so `\\U+0628` stays a backslash and text.
                let n = after.chars().next().map_or(0, char::len_utf8);
                out.push('\\');
                out.push_str(&after[..n]);
                rest = &after[n..];
            }
        }
    }
    out.push_str(rest);
    Some(out)
}

/// Decode `\U+` codes in every text of the drawing, see [`unescape`].
pub(crate) fn unescape_all(doc: &mut acadrust::CadDocument) {
    use acadrust::entities::EntityType;
    let fix = |value: &mut String| {
        if let Some(v) = unescape(value) {
            *value = v;
        }
    };
    for entity in doc.entities_mut() {
        match entity {
            EntityType::MText(t) => fix(&mut t.value),
            EntityType::Text(t) => fix(&mut t.value),
            EntityType::Insert(insert) => insert.attributes.iter_mut().for_each(|a| fix(&mut a.value)),
            _ => {}
        }
    }
}

/// AutoCAD's codes in single-line text: %%c Ø, %%d °, %%p ±, %%% %, %%nnn
/// the character numbered nnn; %%u, %%o and %%k (under-, over- and
/// strike-through lines) are dropped. As ezdxf reads them.
pub(crate) fn plain(text: &str) -> String {
    if !text.contains("%%") {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("%%") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        let mut chars = after.chars();
        let (put, used) = match chars.next().map(|c| c.to_ascii_lowercase()) {
            Some('c') => (Some('Ø'), 1),
            Some('d') => (Some('°'), 1),
            Some('p') => (Some('±'), 1),
            Some('%') => (Some('%'), 1),
            Some('u' | 'o' | 'k') => (None, 1),
            Some(d) if d.is_ascii_digit() => {
                let digits = after.bytes().take(3).take_while(u8::is_ascii_digit).count();
                if digits == 3 { (after[..3].parse::<u32>().ok().and_then(char::from_u32), 3) } else { (Some('%'), 0) }
            }
            _ => (Some('%'), 0),
        };
        match (put, used) {
            // Not a code: keep the first "%" and look again after it.
            (Some('%'), 0) => {
                out.push('%');
                rest = &rest[i + 1..];
            }
            (put, used) => {
                out.extend(put);
                rest = &after[used..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Where acadrust puts a TrueType text (its `GlyphRun`, which it doesn't
/// export by name).
pub(crate) struct Run {
    pub anchor: [f64; 2],
    /// Unit vectors along and up the text, in the drawing.
    pub axis_x: [f64; 2],
    pub axis_y: [f64; 2],
    pub height: f64,
    pub width_factor: f64,
    /// AutoCAD's codes: left 0, center 1, right 2, aligned 3, middle 4, fit 5.
    pub horizontal: u8,
    /// Baseline 0, bottom 1, middle 2, top 3.
    pub vertical: u8,
    /// Slant, in radians.
    pub oblique: f64,
    pub backward: bool,
    pub upside_down: bool,
}

/// Where a line goes: maps em units of the line to drawing units, as
/// `[a, b, c, d, e, f]` with x' = a·x + c·y + e and y' = b·x + d·y + f.
pub(crate) fn place(run: &Run, line: &Line) -> Option<[f64; 6]> {
    let cap = f64::from(line.cap);
    if !(run.height > 0.0 && cap > 0.0) {
        return None;
    }
    let s = run.height / cap;
    let wf = if run.width_factor == 0.0 { 1.0 } else { run.width_factor };
    let width = f64::from(line.width) * s * wf;
    let (cap_h, desc) = (run.height, f64::from(line.descender) * s);
    // ezdxf's TextLine shifts. Aligned and fit (3, 5) arrive at their end
    // point only, so they end there; middle (4) centres on caps and descenders.
    let shift_x = match run.horizontal {
        1 | 4 => -width / 2.0,
        2 | 3 | 5 => -width,
        _ => 0.0,
    };
    let shift_y = match (run.horizontal, run.vertical) {
        (4, _) => (desc - cap_h) / 2.0,
        (_, 1) => desc,
        (_, 2) => -cap_h / 2.0,
        (_, 3) => -cap_h,
        _ => 0.0,
    };
    let tan = run.oblique.tan();
    // Local u (along the text) and v (up), from em x and y.
    let (u0, u1, u2) = (s * wf, s * tan, shift_x + shift_y * tan);
    let (v1, v2) = (s, shift_y);
    let mx = if run.backward { -1.0 } else { 1.0 };
    let my = if run.upside_down { -1.0 } else { 1.0 };
    let (ax, ay, o) = (run.axis_x, run.axis_y, run.anchor);
    let xf = [
        ax[0] * u0 * mx,
        ax[1] * u0 * mx,
        ax[0] * u1 * mx + ay[0] * v1 * my,
        ax[1] * u1 * mx + ay[1] * v1 * my,
        o[0] + ax[0] * u2 * mx + ay[0] * v2 * my,
        o[1] + ax[1] * u2 * mx + ay[1] * v2 * my,
    ];
    xf.iter().all(|v| v.is_finite()).then_some(xf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn test_fonts() -> Vec<PathBuf> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fonts");
        vec![dir.join("NotoSans-Regular.ttf"), dir.join("NotoSansArabic-Regular.ttf")]
    }

    /// Fonts from the test folder only, so results don't depend on the PC.
    /// Returns the typesetter and its Latin and Arabic fonts.
    fn setter() -> (Typesetter, usize, usize) {
        let mut ts = Typesetter::new(Finder::local_only(&test_fonts()));
        let latin = ts.finder().family("Noto Sans").expect("test font");
        let arabic = ts.finder().family("Noto Sans Arabic").expect("test font");
        let (latin, arabic) = (ts.font(&latin).unwrap(), ts.font(&arabic).unwrap());
        (ts, latin, arabic)
    }

    /// Outline ids from left to right.
    fn visual(line: &Line) -> Vec<u32> {
        let mut g = line.glyphs.clone();
        g.sort_by(|a, b| a.at[0].total_cmp(&b.at[0]));
        g.iter().map(|g| g.outline).collect()
    }

    // Letters without dots: this font draws dots as shapes of their own.
    #[test]
    fn arabic_letters_join_and_run_right_to_left() {
        let (mut ts, latin, _) = setter();
        let isolated = ts.line(latin, "س").glyphs[0].outline;
        // س starting a word takes its joining form, the same in both words.
        let initial = *visual(&ts.line(latin, "سل")).last().unwrap();
        assert_ne!(initial, isolated, "letters are joined");
        let word = ts.line(latin, "سهو");
        assert_eq!(word.glyphs.len(), 3);
        assert_eq!(*visual(&word).last().unwrap(), initial, "the first letter is on the right");
        assert!(word.width > 0.0);
        // Spaces come from the text's own font: words between them still
        // read right to left.
        let words = visual(&ts.line(latin, "سل هو"));
        assert_eq!(*words.last().unwrap(), initial, "the first word is on the right");
    }

    #[test]
    fn numbers_and_latin_keep_their_order_beside_arabic() {
        let (mut ts, latin, _) = setter();
        let [one, two, g] = ["1", "2", "G"].map(|t| ts.line(latin, t).glyphs[0].outline);
        // A number after Arabic words sits on their left, still read 1 then 2.
        let room = visual(&ts.line(latin, "غرفة 12"));
        assert_eq!(room[..2], [one, two]);
        // Latin letters after them stay on the right, as AutoCAD prints them.
        let room = visual(&ts.line(latin, "غرفة G1"));
        assert_eq!(room[room.len() - 2..], [g, one]);
        // A Latin paragraph: Latin first, on the left.
        let label = visual(&ts.line(latin, "G-1 سهو"));
        assert_eq!(label[0], g);
        assert_eq!(label[2], one);
    }

    #[test]
    fn spaces_around_arabic_stay_where_they_were_typed() {
        let (mut ts, latin, _) = setter();
        let space = ts.line(latin, "سل ").width - ts.line(latin, "سل").width;
        assert!(space > 0.1);
        let left = |line: &Line| line.glyphs.iter().map(|g| g.at[0]).fold(f32::MAX, f32::min);
        // AutoCAD prints " word" one space in from its insertion point and "word " right at it.
        assert!((left(&ts.line(latin, " سل")) - space).abs() < 0.05, "a leading space is on the left");
        assert!(left(&ts.line(latin, "سل ")) < 0.05, "a trailing space is on the right");
    }

    #[test]
    fn letters_a_font_lacks_come_from_a_font_that_has_them() {
        let (mut ts, latin, arabic) = setter();
        let own = ts.line(arabic, "س").glyphs[0].outline;
        let a = ts.line(latin, "A").glyphs[0].outline;
        assert_eq!(visual(&ts.line(latin, "A س")), vec![a, own]);
        assert_eq!(ts.font_for(' ', latin, Some(arabic)), latin, "the text's own font comes first");
        assert_eq!(ts.font_for('س', latin, None), arabic);
    }

    fn run(height: f64, horizontal: u8, vertical: u8) -> Run {
        Run {
            anchor: [10.0, 20.0],
            axis_x: [1.0, 0.0],
            axis_y: [0.0, 1.0],
            height,
            width_factor: 1.0,
            horizontal,
            vertical,
            oblique: 0.0,
            backward: false,
            upside_down: false,
        }
    }

    fn near(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9
    }

    #[test]
    fn text_height_is_the_height_of_capital_letters() {
        let (mut ts, latin, _) = setter();
        let line = ts.line(latin, "H");
        let xf = place(&run(2.5, 0, 0), &line).unwrap();
        let top = ts.outlines[line.glyphs[0].outline as usize].bounds[3];
        let at = crate::to_drawing(&xf, [0.0, f64::from(top)]);
        assert!((at[1] - 22.5).abs() < 1e-3, "H is 2.5 tall: top at {}", at[1]);
        assert!(near(crate::to_drawing(&xf, [0.0, 0.0]), [10.0, 20.0]), "baseline at the insertion point");
    }

    #[test]
    fn alignment_puts_the_named_point_of_the_text_on_the_anchor() {
        // 2 em wide, caps 0.5 em, descender 0.25 em; height 1 makes 1 em 2 units.
        let line = Line { width: 2.0, cap: 0.5, descender: 0.25, ..Default::default() };
        let at = |r: Run, p: [f64; 2]| crate::to_drawing(&place(&r, &line).unwrap(), p);
        let anchor = [10.0, 20.0];
        assert!(near(at(run(1.0, 0, 0), [0.0, 0.0]), anchor), "left");
        assert!(near(at(run(1.0, 1, 0), [1.0, 0.0]), anchor), "center");
        assert!(near(at(run(1.0, 2, 0), [2.0, 0.0]), anchor), "right");
        assert!(near(at(run(1.0, 0, 3), [0.0, 0.5]), anchor), "top: cap height");
        assert!(near(at(run(1.0, 0, 2), [0.0, 0.25]), anchor), "middle: half the cap height");
        assert!(near(at(run(1.0, 0, 1), [0.0, -0.25]), anchor), "bottom: descender");
        assert!(near(at(run(1.0, 4, 0), [1.0, 0.125]), anchor), "middle (4): caps and descender");
        assert!(near(at(run(1.0, 5, 0), [2.0, 0.0]), anchor), "fit arrives at its end point");

        let wide = Run { width_factor: 2.0, ..run(1.0, 1, 0) };
        assert!(near(at(wide, [2.0, 0.0]), [14.0, 20.0]), "width factor widens");
        let backward = Run { backward: true, ..run(1.0, 0, 0) };
        assert!(near(at(backward, [2.0, 0.0]), [6.0, 20.0]), "backward runs left");
        let upside_down = Run { upside_down: true, ..run(1.0, 0, 0) };
        assert!(near(at(upside_down, [0.0, 0.5]), [10.0, 19.0]), "upside down hangs below");
        let turned = Run { axis_x: [0.0, 1.0], axis_y: [-1.0, 0.0], ..run(1.0, 0, 0) };
        assert!(near(at(turned, [2.0, 0.0]), [10.0, 24.0]), "rotated with its axes");
        let slanted = Run { oblique: std::f64::consts::FRAC_PI_4, ..run(1.0, 0, 0) };
        assert!(near(at(slanted, [0.0, 0.5]), [11.0, 21.0]), "oblique leans the top right");
    }

    #[test]
    fn codes_turn_into_the_characters_autocad_shows() {
        assert_eq!(plain("%%c50"), "Ø50");
        assert_eq!(plain("45%%D"), "45°");
        assert_eq!(plain("%%p0.05"), "±0.05");
        assert_eq!(plain("100%%%"), "100%");
        assert_eq!(plain("%%uTitle%%U"), "Title");
        assert_eq!(plain("%%065"), "A");
        assert_eq!(plain("50% off, %%z"), "50% off, %%z");
        assert_eq!(plain("%%"), "%%");
    }

    #[test]
    fn coded_letters_become_letters() {
        assert_eq!(unescape(r"\U+0628\U+0647\U+0648 x").as_deref(), Some("بهو x"));
        assert_eq!(unescape(r"20\U+00B0C").as_deref(), Some("20°C"));
        assert_eq!(unescape(r"a\\U+0628").as_deref(), Some(r"a\\U+0628"), "an escaped backslash");
        assert_eq!(unescape(r"\U+12 \P").as_deref(), Some(r"\U+12 \P"), "not a code");
        assert_eq!(unescape("plain"), None);
    }
}
