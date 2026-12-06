//! AutoCAD SHX shape fonts, redrawn so acadrust shows them as AutoCAD does.
//!
//! acadrust 0.6.9 reads only part of the format. It misreads the classic
//! file layout, skips the arc codes 11–13 without their arguments (so their
//! numbers run as commands), swaps the octant arc's start and span, draws
//! the 16 vector directions on a circle instead of AutoCAD's square, and
//! doesn't move the pen past a sub-shape. Rather than depend on those parts,
//! we draw each glyph here, following AutoCAD's shape specification and
//! ezdxf's reader (MIT), and write it back as plain straight moves on a fine
//! grid: codes 1, 2, 3 and 9, which acadrust draws correctly.

use std::collections::BTreeMap;

/// A font's glyphs, by shape number.
struct Font {
    /// Height of capitals, in shape units.
    above: u8,
    below: u8,
    mode: u8,
    /// Sub-shape numbers take two bytes in Unicode fonts.
    unifont: bool,
    shapes: BTreeMap<u16, Shape>,
}

struct Shape {
    name: Vec<u8>,
    codes: Vec<u8>,
}

/// A font file in the layout acadrust reads, with every glyph redrawn; or
/// `None` if it isn't a shape font we can read (big fonts, damaged files).
pub(crate) fn for_acadrust(bytes: &[u8]) -> Option<Vec<u8>> {
    let font = parse(bytes)?;
    // Grid steps per shape unit: about 1,000 across a capital's height.
    let grid = (1024 / u32::from(font.above.max(1))).clamp(1, 255) as u8;
    let mut records: Vec<(u16, Vec<u8>)> = Vec::new();
    let mut info = b"etk\0".to_vec();
    info.extend_from_slice(&[font.above, font.below, font.mode, 0]);
    records.push((0, info));
    for (&number, shape) in &font.shapes {
        if number == 0 {
            continue;
        }
        let mut pen = Pen::new();
        pen.draw(&font, number, 0);
        pen.finish();
        let mut record = shape.name.clone();
        record.push(0);
        record.extend(encode(&pen.strokes, pen.at, grid));
        // Lengths are 16 bits; a glyph that big isn't a real one.
        if record.len() <= usize::from(u16::MAX) {
            records.push((number, record));
        }
    }
    let mut out = b"AutoCAD-86 shapes 1.0\r\n\x1a".to_vec();
    out.extend_from_slice(&u16::try_from(records.len()).ok()?.to_le_bytes());
    for (number, record) in records {
        out.extend_from_slice(&number.to_le_bytes());
        out.extend_from_slice(&(record.len() as u16).to_le_bytes());
        out.extend_from_slice(&record);
    }
    Some(out)
}

fn parse(bytes: &[u8]) -> Option<Font> {
    let end = bytes.iter().position(|b| *b == 0x1A)?;
    let header = String::from_utf8_lossy(&bytes[..end]).to_ascii_lowercase();
    let rest = &bytes[end + 1..];
    let word = |at: usize| rest.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let split = |record: &[u8]| {
        let name_end = record.iter().position(|b| *b == 0).unwrap_or(record.len());
        Shape { name: record[..name_end].to_vec(), codes: record.get(name_end + 1..).unwrap_or(&[]).to_vec() }
    };
    let mut font = Font { above: 1, below: 0, mode: 0, unifont: false, shapes: BTreeMap::new() };
    if header.contains("unifont") {
        // Count (32 bits), then the font's own record: its size, name,
        // above, below, mode, encoding, embedding, 0.
        font.unifont = true;
        let size = usize::from(word(4)?);
        let info = split(rest.get(6..6 + size)?);
        let [above, below, mode, ..] = info.codes[..] else { return None };
        (font.above, font.below, font.mode) = (above, below, mode);
        let mut at = 6 + size;
        while at + 4 <= rest.len() {
            let (number, length) = (word(at)?, usize::from(word(at + 2)?));
            let record = rest.get(at + 4..at + 4 + length)?;
            font.shapes.insert(number, split(record));
            at += 4 + length;
        }
    } else if header.contains("shapes") {
        // First number, last number and count; an index of (number,
        // length); the records; "EOF".
        let count = usize::from(word(4)?);
        let mut at = 6 + 4 * count;
        for i in 0..count {
            let (number, length) = (word(6 + 4 * i)?, usize::from(word(8 + 4 * i)?));
            font.shapes.insert(number, split(rest.get(at..at + length)?));
            at += length;
        }
        if count == 0 || rest.len() - at > 4 {
            return None;
        }
        let info = font.shapes.get(&0).map(|s| s.codes.clone()).unwrap_or_default();
        if let [above, below, mode, ..] = info[..] {
            (font.above, font.below, font.mode) = (above, below, mode);
        }
    } else {
        return None;
    }
    (!font.shapes.is_empty()).then_some(font)
}

/// The 16 vector directions: corners of a square, not points on a circle.
const VEC_X: [f64; 16] = [1., 1., 1., 0.5, 0., -0.5, -1., -1., -1., -1., -1., -0.5, 0., 0.5, 1., 1.];
const VEC_Y: [f64; 16] = [0., 0.5, 1., 1., 1., 1., 1., 0.5, 0., -0.5, -1., -1., -1., -1., -1., -0.5];
/// Sub-shapes deeper than this are ignored (a font can refer to itself).
const DEPTH_MAX: u32 = 10;
/// Arcs are drawn in steps of at most this angle.
const ARC_STEP: f64 = std::f64::consts::PI / 24.0;

/// Reads a shape's codes.
struct Codes<'a> {
    codes: &'a [u8],
    at: usize,
}

impl Codes<'_> {
    fn u8(&mut self) -> u8 {
        let b = self.codes.get(self.at).copied().unwrap_or(0);
        self.at += 1;
        b
    }

    fn i8(&mut self) -> f64 {
        f64::from(self.u8() as i8)
    }

    /// An arc's direction byte: sign and magnitude, not two's complement.
    /// Returns (start octant, octants spanned, counter-clockwise).
    fn octants(&mut self) -> (f64, f64, bool) {
        let b = self.u8();
        (f64::from((b >> 4) & 7), f64::from(b & 7), b & 0x80 == 0)
    }

    fn done(&self) -> bool {
        self.at >= self.codes.len()
    }
}

/// Draws shapes as AutoCAD does, into strokes in shape units.
struct Pen {
    at: [f64; 2],
    down: bool,
    scale: f64,
    stack: Vec<[f64; 2]>,
    current: Vec<[f64; 2]>,
    strokes: Vec<Vec<[f64; 2]>>,
}

impl Pen {
    fn new() -> Self {
        Self { at: [0.0; 2], down: true, scale: 1.0, stack: Vec::new(), current: Vec::new(), strokes: Vec::new() }
    }

    fn finish(&mut self) {
        let stroke = std::mem::take(&mut self.current);
        if stroke.len() >= 2 {
            self.strokes.push(stroke);
        }
    }

    fn go(&mut self, to: [f64; 2]) {
        if self.down {
            if self.current.is_empty() {
                self.current.push(self.at);
            }
            self.current.push(to);
        }
        self.at = to;
    }

    /// Move by (dx, dy) shape units, times the current scale.
    fn step(&mut self, dx: f64, dy: f64) {
        self.go([self.at[0] + dx * self.scale, self.at[1] + dy * self.scale]);
    }

    /// An arc around `center` from `start` through `sweep` radians.
    fn arc(&mut self, center: [f64; 2], radius: f64, start: f64, sweep: f64) {
        let steps = (sweep.abs() / ARC_STEP).ceil().max(1.0);
        for i in 1..=steps as usize {
            let a = start + sweep * i as f64 / steps;
            self.go([center[0] + radius * a.cos(), center[1] + radius * a.sin()]);
        }
    }

    /// An arc that starts at the pen, at `start` on its circle.
    fn arc_from_pen(&mut self, radius: f64, start: f64, sweep: f64) {
        let center = [self.at[0] - radius * start.cos(), self.at[1] - radius * start.sin()];
        self.arc(center, radius, start, sweep);
    }

    /// Move by (dx, dy) along an arc whose bulge is `bulge`/127: the arc's
    /// height over half the chord; positive is counter-clockwise.
    fn bulge(&mut self, dx: f64, dy: f64, bulge: f64) {
        if bulge == 0.0 || !self.down {
            return self.step(dx, dy);
        }
        let (dx, dy) = (dx * self.scale, dy * self.scale);
        let b = bulge / 127.0;
        let half = (dx * dx + dy * dy).sqrt() / 2.0;
        if half == 0.0 {
            return;
        }
        // From the chord's middle, the centre lies on its left normal.
        let off = (1.0 / b - b) / 2.0;
        let center = [self.at[0] + dx / 2.0 - dy / 2.0 * off, self.at[1] + dy / 2.0 + dx / 2.0 * off];
        let radius = half * (1.0 + b * b) / (2.0 * b.abs());
        let start = (self.at[1] - center[1]).atan2(self.at[0] - center[0]);
        let end = [self.at[0] + dx, self.at[1] + dy];
        self.arc(center, radius, start, 4.0 * b.atan());
        // Land exactly on the end, not where rounding put it.
        if let Some(last) = self.current.last_mut() {
            *last = end;
        }
        self.at = end;
    }

    fn draw(&mut self, font: &Font, number: u16, depth: u32) {
        let Some(shape) = font.shapes.get(&number).filter(|_| depth <= DEPTH_MAX) else { return };
        self.down = true;
        let mut c = Codes { codes: &shape.codes, at: 0 };
        let mut skip = false;
        while !c.done() {
            let code = c.u8();
            let run = !std::mem::take(&mut skip);
            match code {
                0 => break,
                1 if run => self.down = true,
                2 if run => {
                    self.down = false;
                    self.finish();
                }
                3 | 4 => {
                    let factor = f64::from(c.u8());
                    if run && factor > 0.0 {
                        self.scale = if code == 3 { self.scale / factor } else { self.scale * factor };
                    }
                }
                5 if run => self.stack.push(self.at),
                6 if run => {
                    if let Some(at) = self.stack.pop() {
                        self.finish();
                        self.at = at;
                    }
                }
                7 => {
                    let sub = if font.unifont { u16::from_be_bytes([c.u8(), c.u8()]) } else { u16::from(c.u8()) };
                    if run {
                        // Same pen, scale and place; carry on from where it ends.
                        self.draw(font, sub, depth + 1);
                    }
                }
                8 => {
                    let (dx, dy) = (c.i8(), c.i8());
                    if run {
                        self.step(dx, dy);
                    }
                }
                9 => loop {
                    let (dx, dy) = (c.i8(), c.i8());
                    // Past the end reads as 0, so this always ends.
                    if dx == 0.0 && dy == 0.0 {
                        break;
                    }
                    if run {
                        self.step(dx, dy);
                    }
                },
                10 => {
                    let radius = f64::from(c.u8()) * self.scale;
                    let (octant, span, ccw) = c.octants();
                    let span = if span == 0.0 { 8.0 } else { span };
                    if run {
                        let sweep = span * std::f64::consts::FRAC_PI_4 * if ccw { 1.0 } else { -1.0 };
                        self.arc_from_pen(radius, octant * std::f64::consts::FRAC_PI_4, sweep);
                    }
                }
                11 => {
                    let (start_off, end_off) = (f64::from(c.u8()), f64::from(c.u8()));
                    let radius = f64::from(u16::from_be_bytes([c.u8(), c.u8()])) * self.scale;
                    let (octant, span, ccw) = c.octants();
                    if run && radius > 0.0 {
                        // Offsets are 256ths of an octant from its boundary.
                        let end_off = if end_off == 0.0 { 256.0 } else { end_off };
                        let deg = 45.0 / 256.0;
                        let (start, end) = if ccw {
                            (octant * 45.0 + start_off * deg, (octant + span - 1.0) * 45.0 + end_off * deg)
                        } else {
                            (octant * 45.0 - start_off * deg, (octant - span + 1.0) * 45.0 - end_off * deg)
                        };
                        let mut sweep = (end - start).rem_euclid(360.0);
                        if !ccw {
                            sweep = -(start - end).rem_euclid(360.0);
                        }
                        self.arc_from_pen(radius, start.to_radians(), sweep.to_radians());
                    }
                }
                12 => {
                    let (dx, dy, bulge) = (c.i8(), c.i8(), c.i8());
                    if run {
                        self.bulge(dx, dy, bulge);
                    }
                }
                13 => loop {
                    let (dx, dy) = (c.i8(), c.i8());
                    if dx == 0.0 && dy == 0.0 {
                        break;
                    }
                    let bulge = c.i8();
                    if run {
                        self.bulge(dx, dy, bulge);
                    }
                },
                // The next command is for vertical text only.
                14 if run => skip = true,
                code if code >= 16 && run => {
                    let (length, dir) = (f64::from(code >> 4), usize::from(code & 0x0F));
                    self.step(VEC_X[dir] * length, VEC_Y[dir] * length);
                }
                _ => {}
            }
        }
    }
}

/// Codes acadrust draws correctly: divide the scale by `grid`, then for each
/// stroke a pen-up move to its start and a pen-down run through its points,
/// all as grid steps rounded from exact positions so errors never add up;
/// last, a pen-up move to where the next glyph starts.
fn encode(strokes: &[Vec<[f64; 2]>], end: [f64; 2], grid: u8) -> Vec<u8> {
    let g = f64::from(grid);
    let snap = |p: [f64; 2]| [(p[0] * g).round() as i64, (p[1] * g).round() as i64];
    let mut out = vec![3, grid];
    let mut at = [0i64; 2];
    let moves = |out: &mut Vec<u8>, points: &mut dyn Iterator<Item = [f64; 2]>, at: &mut [i64; 2]| {
        out.push(9);
        for p in points {
            let to = snap(p);
            while *at != to {
                let dx = (to[0] - at[0]).clamp(-127, 127);
                let dy = (to[1] - at[1]).clamp(-127, 127);
                out.extend_from_slice(&[dx as i8 as u8, dy as i8 as u8]);
                at[0] += dx;
                at[1] += dy;
            }
        }
        out.extend_from_slice(&[0, 0]);
    };
    for stroke in strokes {
        out.push(2);
        moves(&mut out, &mut stroke.iter().take(1).copied(), &mut at);
        out.push(1);
        moves(&mut out, &mut stroke.iter().skip(1).copied(), &mut at);
    }
    out.push(2);
    moves(&mut out, &mut std::iter::once(end), &mut at);
    out.push(0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A classic font: shape 0 (name, above 10, below 2, mode 0) and `shapes`.
    fn classic(shapes: &[(u16, &[u8])]) -> Vec<u8> {
        let mut all: Vec<(u16, Vec<u8>)> = vec![(0, b"demo\0\x0a\x02\x00\x00".to_vec())];
        all.extend(shapes.iter().map(|(n, codes)| (*n, [b"\0".as_slice(), codes].concat())));
        let mut b = b"AutoCAD-86 shapes 1.0\r\n\x1a".to_vec();
        for w in [0, all.last().unwrap().0, all.len() as u16] {
            b.extend_from_slice(&w.to_le_bytes());
        }
        for (n, r) in &all {
            b.extend_from_slice(&n.to_le_bytes());
            b.extend_from_slice(&(r.len() as u16).to_le_bytes());
        }
        for (_, r) in &all {
            b.extend_from_slice(r);
        }
        b.extend_from_slice(b"EOF");
        b
    }

    fn draw(font: &[u8], number: u16) -> (Vec<Vec<[f64; 2]>>, [f64; 2]) {
        let font = parse(font).expect("readable");
        let mut pen = Pen::new();
        pen.draw(&font, number, 0);
        pen.finish();
        (pen.strokes, pen.at)
    }

    fn near(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6
    }

    #[test]
    fn vectors_point_to_the_corners_of_a_square() {
        // Length 2 in direction 1 is (2, 1), not 2 at 22.5°.
        let (strokes, end) = draw(&classic(&[(65, &[0x21, 0])]), 65);
        assert_eq!(strokes, vec![vec![[0.0, 0.0], [2.0, 1.0]]]);
        assert!(near(end, [2.0, 1.0]));
    }

    #[test]
    fn octant_arcs_start_at_the_pen_and_turn_the_signed_way() {
        // Radius 2 from octant 0 through 4 octants: a half circle up and left.
        let (strokes, end) = draw(&classic(&[(65, &[10, 2, 0x04, 0])]), 65);
        assert!(near(end, [-4.0, 0.0]), "{end:?}");
        assert!(strokes[0].iter().any(|p| near(*p, [-2.0, 2.0])), "passes over the top");
        // The top bit makes it clockwise: down and left.
        let (strokes, end) = draw(&classic(&[(65, &[10, 2, 0x84, 0])]), 65);
        assert!(near(end, [-4.0, 0.0]), "{end:?}");
        assert!(strokes[0].iter().any(|p| near(*p, [-2.0, -2.0])), "passes under");
    }

    #[test]
    fn bulges_curve_left_when_positive_and_skip_nothing() {
        // 12: to (4, 0) with bulge 127 (a half circle, counter-clockwise,
        // so below the chord), then a plain step up proves the three
        // argument bytes were used up.
        let (strokes, end) = draw(&classic(&[(65, &[12, 4, 0, 127, 0x14, 0])]), 65);
        assert!(near(end, [4.0, 1.0]), "{end:?}");
        assert!(strokes[0].iter().any(|p| near(*p, [2.0, -2.0])), "{:?}", strokes[0]);
        // 13: two arcs, clockwise (-127) then a straight one (bulge 0), then (0, 0).
        let (strokes, end) = draw(&classic(&[(65, &[13, 4, 0, 0x81, 0, 3, 0, 0, 0, 0])]), 65);
        assert!(near(end, [4.0, 3.0]), "{end:?}");
        assert!(strokes[0].iter().any(|p| near(*p, [2.0, 2.0])), "clockwise goes above");
    }

    #[test]
    fn shallow_bulges_keep_their_centre_on_the_correct_side() {
        // A quarter circle (bulge ≈ tan 22.5° × 127 = 53) along (10, 0),
        // counter-clockwise: it sags below the chord, by r − r·cos 45°.
        let (strokes, end) = draw(&classic(&[(65, &[12, 10, 0, 53, 0])]), 65);
        assert!(near(end, [10.0, 0.0]));
        let b: f64 = 53.0 / 127.0;
        let r = 5.0 * (1.0 + b * b) / (2.0 * b);
        let sag = r - r * (2.0 * b.atan()).cos();
        let lowest = strokes[0].iter().map(|p| p[1]).fold(f64::MAX, f64::min);
        assert!((lowest + sag).abs() < 0.02, "lowest {lowest}, expected {}", -sag);
    }

    #[test]
    fn fractional_arcs_follow_autocads_example() {
        // AutoCAD's example: 55° to 96°, radius 3: 11,(56,34,0,3,012).
        let (_, end) = draw(&classic(&[(65, &[11, 56, 34, 0, 3, 0x12, 0])]), 65);
        let (a, b) = (55f64.to_radians(), 96f64.to_radians());
        let expected = [3.0 * (b.cos() - a.cos()), 3.0 * (b.sin() - a.sin())];
        assert!((end[0] - expected[0]).abs() < 0.02 && (end[1] - expected[1]).abs() < 0.02, "{end:?}");
    }

    #[test]
    fn sub_shapes_leave_the_pen_where_they_end() {
        // B: step right 3. A: B, then a step up 1.
        let font = classic(&[(65, &[7, 66, 0x14, 0]), (66, &[0x30, 0])]);
        let (strokes, end) = draw(&font, 65);
        assert!(near(end, [3.0, 1.0]), "{end:?}");
        assert_eq!(strokes, vec![vec![[0.0, 0.0], [3.0, 0.0], [3.0, 1.0]]]);
    }

    #[test]
    fn pen_scale_stack_and_vertical_only_commands() {
        // Up, push, step 2 right (scale ×2 then ÷2), pop, vertical-only step
        // (skipped), pen down, step up 1.
        let font = classic(&[(65, &[2, 5, 4, 2, 0x10, 3, 2, 6, 14, 0x20, 1, 0x14, 0])]);
        let (strokes, end) = draw(&font, 65);
        assert_eq!(strokes, vec![vec![[0.0, 0.0], [0.0, 1.0]]]);
        assert!(near(end, [0.0, 1.0]));
    }

    /// acadrust's reading of what we write: count, then (number, length,
    /// name, codes), codes 1, 2, 3 and 9 only.
    fn read_back(out: &[u8], number: u16) -> (Vec<Vec<[f64; 2]>>, [f64; 2]) {
        let rest = &out[out.iter().position(|b| *b == 0x1A).unwrap() + 1..];
        let mut at = 2;
        loop {
            let n = u16::from_le_bytes([rest[at], rest[at + 1]]);
            let len = usize::from(u16::from_le_bytes([rest[at + 2], rest[at + 3]]));
            let record = &rest[at + 4..at + 4 + len];
            at += 4 + len;
            if n != number {
                continue;
            }
            let codes = &record[record.iter().position(|b| *b == 0).unwrap() + 1..];
            let (mut pos, mut down, mut scale) = ([0.0f64; 2], false, 1.0);
            let (mut strokes, mut cur): (Vec<Vec<[f64; 2]>>, Vec<[f64; 2]>) = (vec![], vec![]);
            let mut i = 0;
            while codes[i] != 0 {
                match codes[i] {
                    1 => down = true,
                    2 => {
                        down = false;
                        if cur.len() >= 2 {
                            strokes.push(std::mem::take(&mut cur));
                        }
                        cur.clear();
                    }
                    3 => {
                        i += 1;
                        scale /= f64::from(codes[i]);
                    }
                    9 => loop {
                        let (dx, dy) = (codes[i + 1] as i8, codes[i + 2] as i8);
                        i += 2;
                        if dx == 0 && dy == 0 {
                            break;
                        }
                        if down && cur.is_empty() {
                            cur.push(pos);
                        }
                        pos = [pos[0] + f64::from(dx) * scale, pos[1] + f64::from(dy) * scale];
                        if down {
                            cur.push(pos);
                        }
                    },
                    other => panic!("acadrust would misread code {other}"),
                }
                i += 1;
            }
            return (strokes, pos);
        }
    }

    #[test]
    fn written_glyphs_read_back_within_one_grid_step() {
        let font = classic(&[(65, &[13, 40, 0, 60, 0xE0, 30, 0x81, 0, 0, 2, 0x8C, 1, 10, 3, 0x24, 0])]);
        let out = for_acadrust(&font).expect("readable");
        let (want, want_end) = draw(&font, 65);
        let (got, got_end) = read_back(&out, 65);
        let step = 10.0 / 1024.0 * 1.01;
        let close = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() <= step && (a[1] - b[1]).abs() <= step;
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(&want) {
            // Long moves are split into several steps; every original
            // point is still there.
            assert!(w.iter().all(|p| g.iter().any(|q| close(*p, *q))), "{g:?} vs {w:?}");
        }
        assert!(close(got_end, want_end), "{got_end:?} vs {want_end:?}");
    }

    #[test]
    fn unicode_fonts_have_two_byte_sub_shapes() {
        let mut b = b"AutoCAD-86 unifont 1.0\r\n\x1a".to_vec();
        let info = b"demo\0\x0a\x02\x00\x00\x00\x00";
        b.extend_from_slice(&3u32.to_le_bytes());
        b.extend_from_slice(&(info.len() as u16).to_le_bytes());
        b.extend_from_slice(info);
        for (n, codes) in [(0x41u16, &b"\0\x07\x20\xac\x14\x00"[..]), (0x20AC, &b"\0\x30\x00"[..])] {
            b.extend_from_slice(&n.to_le_bytes());
            b.extend_from_slice(&(codes.len() as u16).to_le_bytes());
            b.extend_from_slice(codes);
        }
        let (_, end) = draw(&b, 0x41);
        assert!(near(end, [3.0, 1.0]), "the euro sign was drawn first: {end:?}");
        assert!(for_acadrust(&b).is_some());
    }

    #[test]
    fn damaged_and_big_fonts_are_refused() {
        let mut cut = classic(&[(65, &[0x14, 0])]);
        cut.truncate(cut.len() - 6);
        assert!(for_acadrust(&cut).is_none(), "records past the end");
        let mut padded = classic(&[(65, &[0x14, 0])]);
        padded.extend_from_slice(&[0; 64]);
        assert!(for_acadrust(&padded).is_none(), "not the layout we think");
        assert!(for_acadrust(b"AutoCAD-86 bigfont 1.0\r\n\x1a\0\0\0\0").is_none());
    }
}
