//! Draw a [`Drawing`] into 256-pixel tiles with tiny-skia.
//!
//! Tiles sit on a grid aligned to drawing coordinates at a given scale, so
//! panning reuses every tile already drawn and only new edges are rendered.
//! Tiles are independent, so they render in parallel.

use etk_drawing::{Drawing, Rect, Seg, Verb, flags, to_drawing};
use geo_index::rtree::RTreeIndex;
use rayon::prelude::*;
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};

/// Tile side in device pixels.
pub const TILE: u32 = 256;

/// Colours that depend on the canvas, not on the drawing.
#[derive(Clone, Copy, Debug)]
pub struct CanvasStyle {
    pub background: [u8; 3],
    /// Colour for ACI 7 ("white"): white on a dark canvas, black on a light one.
    pub aci7: [u8; 3],
    /// Opacity multiplier for stand-ins (entities acadrust could not draw yet).
    pub stand_in_opacity: f32,
    /// Draw 1-pixel strokes with tiny-skia's hairline rasteriser.
    pub hairline: bool,
    /// Outline of a detected room: the room palette's "unassigned" grey,
    /// darkened on white to reach 3:1 (docs/DESIGN.md §4.2).
    pub room: [u8; 3],
    /// Selection: a glow in AutoCAD's blue around a thin keyline, so one of
    /// the two shows against any layer colour (DESIGN §4.2). RGBA.
    pub selection_glow: [u8; 4],
    pub selection_keyline: [u8; 4],
    /// An opening to check: the theme's warning colour (DESIGN §5.2g). RGBA.
    pub room_check: [u8; 4],
    /// Room type colours ([`ROOM_TYPES`]); past nine types they repeat.
    pub room_types: [[u8; 3]; 9],
    /// Opacity of a typed room's fill: 35%, so the plan shows through.
    pub room_type_fill_alpha: u8,
}

/// Room type colours: Paul Tol's Muted palette, colour-blind safe, with no
/// medium blue or clear red, so selection and errors keep theirs (docs/
/// DESIGN.md §4.2). The same on both canvases.
const ROOM_TYPES: [[u8; 3]; 9] = [
    [204, 102, 119],
    [51, 34, 136],
    [221, 204, 119],
    [17, 119, 51],
    [136, 204, 238],
    [136, 34, 85],
    [68, 170, 153],
    [153, 153, 51],
    [170, 68, 153],
];

impl CanvasStyle {
    /// The colour of the room type at `index`.
    pub fn room_type(&self, index: usize) -> [u8; 3] {
        self.room_types[index % self.room_types.len()]
    }

    /// AutoCAD's default dark model-space background (RGB 33, 40, 48).
    pub const DARK: CanvasStyle = CanvasStyle {
        background: [33, 40, 48],
        aci7: [255, 255, 255],
        stand_in_opacity: 0.35,
        hairline: true,
        room: [221, 221, 221],
        selection_glow: [95, 167, 255, 166],
        selection_keyline: [0, 0, 0, 204],
        room_check: [242, 175, 72, 255],
        room_types: ROOM_TYPES,
        room_type_fill_alpha: 89,
    };
    pub const LIGHT: CanvasStyle = CanvasStyle {
        background: [255, 255, 255],
        aci7: [0, 0, 0],
        stand_in_opacity: 0.35,
        hairline: true,
        room: [119, 119, 119],
        selection_glow: [31, 104, 188, 166],
        selection_keyline: [255, 255, 255, 230],
        room_check: [169, 107, 0, 255],
        room_types: ROOM_TYPES,
        room_type_fill_alpha: 89,
    };
}

/// A tile on the grid of one scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TileKey {
    /// `f64::to_bits` of the scale in device pixels per drawing unit.
    pub scale_bits: u64,
    pub x: i64,
    pub y: i64,
}

impl TileKey {
    pub fn scale(&self) -> f64 {
        f64::from_bits(self.scale_bits)
    }
    /// Device-pixel position of this tile's top-left corner on the global grid.
    pub fn origin_px(&self) -> (f64, f64) {
        (self.x as f64 * TILE as f64, self.y as f64 * TILE as f64)
    }

    /// The part of the drawing this tile shows, in drawing units.
    pub fn world_rect(&self) -> Rect {
        let (s, t) = (self.scale(), TILE as f64);
        let (ox, oy) = self.origin_px();
        Rect::new([ox / s, -(oy + t) / s], [(ox + t) / s, -oy / s])
    }
}

/// What the user sees: centre of the view in drawing units, scale in device
/// pixels per drawing unit, and viewport size in device pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub center: [f64; 2],
    pub scale: f64,
    pub width: u32,
    pub height: u32,
}

impl Camera {
    /// Fit `r` into the viewport with a small margin.
    pub fn fit(r: Rect, width: u32, height: u32) -> Camera {
        let (w, h) = (width.max(1) as f64, height.max(1) as f64);
        let scale = if r.is_empty() {
            1.0
        } else {
            (w / r.width().max(f64::MIN_POSITIVE)).min(h / r.height().max(f64::MIN_POSITIVE)) * 0.95
        };
        let center = if r.is_empty() { [0.0, 0.0] } else { r.center() };
        Camera { center, scale, width, height }
    }

    /// Global device-pixel position of the viewport's top-left corner.
    /// Drawing y grows upwards; device y grows downwards.
    pub fn origin_px(&self) -> (f64, f64) {
        (self.center[0] * self.scale - self.width as f64 / 2.0, -self.center[1] * self.scale - self.height as f64 / 2.0)
    }

    /// Tiles covering the viewport, nearest to the centre first.
    pub fn tiles(&self) -> Vec<TileKey> {
        let (ox, oy) = self.origin_px();
        let t = TILE as f64;
        let (x0, y0) = ((ox / t).floor() as i64, (oy / t).floor() as i64);
        let (x1, y1) = (((ox + self.width as f64) / t).ceil() as i64, ((oy + self.height as f64) / t).ceil() as i64);
        let (cx, cy) = ((x0 + x1) as f64 / 2.0, (y0 + y1) as f64 / 2.0);
        let mut keys: Vec<TileKey> = (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .map(|(x, y)| TileKey { scale_bits: self.scale.to_bits(), x, y })
            .collect();
        keys.sort_by(|a, b| {
            let da = (a.x as f64 + 0.5 - cx).powi(2) + (a.y as f64 + 0.5 - cy).powi(2);
            let db = (b.x as f64 + 0.5 - cx).powi(2) + (b.y as f64 + 0.5 - cy).powi(2);
            da.total_cmp(&db)
        });
        keys
    }

    /// Drawing coordinates of a point given in viewport device pixels.
    pub fn to_world(&self, px: f64, py: f64) -> [f64; 2] {
        let (ox, oy) = self.origin_px();
        [(ox + px) / self.scale, -(oy + py) / self.scale]
    }

    /// Viewport device pixels of a point given in drawing coordinates.
    pub fn to_px(&self, p: [f64; 2]) -> (f64, f64) {
        let (ox, oy) = self.origin_px();
        (p[0] * self.scale - ox, -p[1] * self.scale - oy)
    }

    /// The part of the drawing in view.
    pub fn world_rect(&self) -> Rect {
        let a = self.to_world(0.0, self.height as f64);
        let b = self.to_world(self.width as f64, 0.0);
        Rect::new(a, b)
    }

    /// Move the centre by less than a pixel so the viewport's top-left corner
    /// sits on a whole device pixel. Tiles then map 1:1 onto screen pixels.
    pub fn snap(&mut self) {
        let (ox, oy) = self.origin_px();
        let (w, h) = (self.width as f64, self.height as f64);
        self.center = [(ox.round() + w / 2.0) / self.scale, -(oy.round() + h / 2.0) / self.scale];
    }

    /// Change the viewport size, keeping the centre.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
        self.snap();
    }

    /// Move the view by a distance in device pixels (the drawing follows the pointer).
    pub fn pan_px(&mut self, dx: f64, dy: f64) {
        self.center[0] -= dx / self.scale;
        self.center[1] += dy / self.scale;
        self.snap();
    }

    /// Multiply the scale by `factor`, keeping the drawing point under the
    /// viewport pixel (`px`, `py`) in place. The scale stays within `limits`.
    pub fn zoom_at(&mut self, px: f64, py: f64, factor: f64, limits: (f64, f64)) {
        let w = self.to_world(px, py);
        self.scale = (self.scale * factor).clamp(limits.0, limits.1);
        let (hw, hh) = (self.width as f64 / 2.0, self.height as f64 / 2.0);
        self.center = [w[0] - (px - hw) / self.scale, w[1] + (py - hh) / self.scale];
        self.snap();
    }
}

/// Render one tile. `visible[layer]` says whether a layer is shown.
pub fn render_tile(d: &Drawing, key: TileKey, visible: &[bool], style: &CanvasStyle) -> Pixmap {
    let mut pm = Pixmap::new(TILE, TILE).expect("tile size is non-zero");
    let [br, bg, bb] = style.background;
    pm.fill(tiny_skia::Color::from_rgba8(br, bg, bb, 255));
    let Some(index) = &d.index else { return pm };

    let s = key.scale();
    let (ox, oy) = key.origin_px();
    let t = TILE as f64;
    // Drawing-space box of the tile, one pixel wider on each side for stroke width.
    let (x0, x1) = ((ox - 1.0) / s, (ox + t + 1.0) / s);
    let (y0, y1) = (-(oy + t + 1.0) / s, -(oy - 1.0) / s);
    let mut hits = index.search(x0, y0, x1, y1);
    // Fills come first in item order, so ascending ids put lines on top.
    hits.sort_unstable();

    let to_px = |p: [f64; 2]| -> (f32, f32) { ((p[0] * s - ox) as f32, (-p[1] * s - oy) as f32) };
    let mut paint = Paint { anti_alias: true, ..Default::default() };
    let stroke = tiny_skia::Stroke { width: if style.hairline { 0.0 } else { 1.0 }, ..Default::default() };
    let nf = d.fills.len();
    // Texts come after strokes.
    let nt = nf + d.strokes.len();

    for id in hits {
        let id = id as usize;
        let (layer, mut rgba, aci7, fl) = if id < nf {
            (d.fills.layer[id], d.fills.rgba[id], d.fills.aci7[id], 0u8)
        } else if id < nt {
            let i = id - nf;
            let fl = d.strokes.flags[i];
            (d.strokes.layer[i], d.strokes.rgba[i], fl & flags::ACI7 != 0, fl)
        } else {
            let i = id - nt;
            (d.texts.layer[i], d.texts.rgba[i], d.texts.aci7[i], 0u8)
        };
        if !visible.get(layer as usize).copied().unwrap_or(true) {
            continue;
        }
        if aci7 {
            rgba = [style.aci7[0], style.aci7[1], style.aci7[2], rgba[3]];
        }
        if fl & flags::STAND_IN != 0 {
            rgba[3] = (rgba[3] as f32 * style.stand_in_opacity) as u8;
        }
        paint.set_color_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]);

        // Smaller than a pixel: write one pixel instead of calling the rasteriser.
        if (d.item_size[id] as f64) * s < 1.0 {
            let p = if id < nf {
                d.fills.tris(id).first().copied()
            } else if id < nt {
                d.strokes.points(id - nf).first().copied()
            } else {
                // The start of the text's baseline.
                let xf = &d.texts.xf[id - nt];
                Some([xf[4], xf[5]])
            };
            if let Some(p) = p {
                let (x, y) = to_px(p);
                if x >= 0.0 && y >= 0.0 && x < TILE as f32 && y < TILE as f32 && rgba[3] == 255 {
                    let o = ((y as u32 * TILE + x as u32) * 4) as usize;
                    pm.data_mut()[o..o + 4].copy_from_slice(&[rgba[0], rgba[1], rgba[2], 255]);
                }
            }
            continue;
        }

        let mut pb = PathBuilder::new();
        if id >= nt {
            let i = id - nt;
            let xf = &d.texts.xf[i];
            for g in d.texts.glyphs(i) {
                let o = &d.texts.outlines[g.outline as usize];
                let at = |k: usize| {
                    let p = o.points[k];
                    to_px(to_drawing(xf, [f64::from(p[0]) + f64::from(g.at[0]), f64::from(p[1]) + f64::from(g.at[1])]))
                };
                let mut k = 0;
                for verb in &o.verbs {
                    match verb {
                        Verb::Move => pb.move_to(at(k).0, at(k).1),
                        Verb::Line => pb.line_to(at(k).0, at(k).1),
                        Verb::Quad => {
                            let (c, e) = (at(k), at(k + 1));
                            pb.quad_to(c.0, c.1, e.0, e.1);
                        }
                        Verb::Cubic => {
                            let (c1, c2, e) = (at(k), at(k + 1), at(k + 2));
                            pb.cubic_to(c1.0, c1.1, c2.0, c2.1, e.0, e.1);
                        }
                        Verb::Close => pb.close(),
                    }
                    k += match verb {
                        Verb::Move | Verb::Line => 1,
                        Verb::Quad => 2,
                        Verb::Cubic => 3,
                        Verb::Close => 0,
                    };
                }
            }
            // TrueType contours wind both ways: holes are the non-zero rule's.
            if let Some(path) = pb.finish() {
                pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            }
            continue;
        }
        if id < nf {
            for tri in d.fills.tris(id).chunks_exact(3) {
                let (a, mut b, mut c) = (to_px(tri[0]), to_px(tri[1]), to_px(tri[2]));
                // Same winding for every triangle, so shared edges cancel and leave no seams.
                if (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0) < 0.0 {
                    std::mem::swap(&mut b, &mut c);
                }
                pb.move_to(a.0, a.1);
                pb.line_to(b.0, b.1);
                pb.line_to(c.0, c.1);
                pb.close();
            }
            if let Some(path) = pb.finish() {
                pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            }
            continue;
        }

        let i = id - nf;
        if fl & flags::DOT != 0 {
            if let Some(p) = d.strokes.points(i).first() {
                let (x, y) = to_px(*p);
                if let Some(r) = tiny_skia::Rect::from_xywh(x - 0.5, y - 0.5, 1.0, 1.0) {
                    pm.fill_rect(r, &paint, Transform::identity(), None);
                }
            }
            continue;
        }
        let segs = d.strokes.segs(i);
        if segs.is_empty() {
            let pts = d.strokes.points(i);
            for (k, p) in pts.iter().enumerate() {
                let (x, y) = to_px(*p);
                if k == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
            }
            if fl & flags::CLOSED != 0 && pts.len() > 2 {
                pb.close();
            }
        } else {
            for seg in segs {
                emit_seg(seg, &to_px, &mut pb);
            }
        }
        if let Some(path) = pb.finish() {
            pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
    }
    pm
}

/// Append one analytic piece as its own sub-path.
fn emit_seg(seg: &Seg, to_px: &impl Fn([f64; 2]) -> (f32, f32), pb: &mut PathBuilder) {
    match *seg {
        Seg::Line { a, b } => {
            let (a, b) = (to_px(a), to_px(b));
            pb.move_to(a.0, a.1);
            pb.line_to(b.0, b.1);
        }
        Seg::Arc { c, u, v, start, sweep } => {
            // Split into pieces of at most 90° and approximate each with a cubic.
            let n = ((sweep.abs() / std::f64::consts::FRAC_PI_2).ceil() as usize).max(1);
            let dt = sweep / n as f64;
            let k = 4.0 / 3.0 * (dt / 4.0).tan();
            let at = |t: f64| [c[0] + u[0] * t.cos() + v[0] * t.sin(), c[1] + u[1] * t.cos() + v[1] * t.sin()];
            let tangent = |t: f64| [v[0] * t.cos() - u[0] * t.sin(), v[1] * t.cos() - u[1] * t.sin()];
            let mut t0 = start;
            let p = to_px(at(t0));
            pb.move_to(p.0, p.1);
            for _ in 0..n {
                let t1 = t0 + dt;
                let (p0, p3, d0, d1) = (at(t0), at(t1), tangent(t0), tangent(t1));
                let c1 = to_px([p0[0] + d0[0] * k, p0[1] + d0[1] * k]);
                let c2 = to_px([p3[0] - d1[0] * k, p3[1] - d1[1] * k]);
                let e = to_px(p3);
                pb.cubic_to(c1.0, c1.1, c2.0, c2.1, e.0, e.1);
                t0 = t1;
            }
        }
        Seg::Cubic { p, w } => {
            if w.iter().all(|w| (w - 1.0).abs() < 1e-9) {
                let (a, b, c, d) = (to_px(p[0]), to_px(p[1]), to_px(p[2]), to_px(p[3]));
                pb.move_to(a.0, a.1);
                pb.cubic_to(b.0, b.1, c.0, c.1, d.0, d.1);
            } else {
                // Rational: sample it.
                for i in 0..=24 {
                    let t = i as f64 / 24.0;
                    let mt = 1.0 - t;
                    let basis = [mt * mt * mt, 3.0 * mt * mt * t, 3.0 * mt * t * t, t * t * t];
                    let (mut x, mut y, mut den) = (0.0, 0.0, 0.0);
                    for j in 0..4 {
                        let bw = basis[j] * w[j];
                        x += p[j][0] * bw;
                        y += p[j][1] * bw;
                        den += bw;
                    }
                    let q = to_px([x / den, y / den]);
                    if i == 0 { pb.move_to(q.0, q.1) } else { pb.line_to(q.0, q.1) }
                }
            }
        }
    }
}

/// Render every tile of a camera view in parallel and assemble one RGBA
/// image (premultiplied, opaque). Used by the CLI and tests; the app keeps
/// tiles separate so it can cache them.
pub fn render_view(d: &Drawing, cam: &Camera, visible: &[bool], style: &CanvasStyle) -> Vec<u8> {
    let tiles: Vec<(TileKey, Pixmap)> =
        cam.tiles().into_par_iter().map(|k| (k, render_tile(d, k, visible, style))).collect();
    let (w, h) = (cam.width as i64, cam.height as i64);
    let mut out = vec![0u8; (w * h * 4) as usize];
    let (ox, oy) = cam.origin_px();
    let (ox, oy) = (ox.floor() as i64, oy.floor() as i64);
    for (k, pm) in tiles {
        let (tx, ty) = (k.x * TILE as i64 - ox, k.y * TILE as i64 - oy);
        for row in 0..TILE as i64 {
            let y = ty + row;
            if y < 0 || y >= h {
                continue;
            }
            let x_start = tx.max(0);
            let x_end = (tx + TILE as i64).min(w);
            if x_start >= x_end {
                continue;
            }
            let src = ((row * TILE as i64 + (x_start - tx)) * 4) as usize;
            let dst = ((y * w + x_start) * 4) as usize;
            let len = ((x_end - x_start) * 4) as usize;
            out[dst..dst + len].copy_from_slice(&pm.data()[src..src + len]);
        }
    }
    out
}

/// Layer visibility as saved in the file.
pub fn file_visibility(d: &Drawing) -> Vec<bool> {
    d.layers.iter().map(|l| l.visible_in_file()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cam() -> Camera {
        let mut c = Camera { center: [1234.5, -678.9], scale: 0.37, width: 1601, height: 899 };
        c.snap();
        c
    }

    #[test]
    fn to_px_inverts_to_world() {
        let c = cam();
        let w = c.to_world(100.0, 200.0);
        let (x, y) = c.to_px(w);
        assert!((x - 100.0).abs() < 1e-6 && (y - 200.0).abs() < 1e-6);
    }

    #[test]
    fn snap_puts_the_origin_on_a_whole_pixel() {
        let (ox, oy) = cam().origin_px();
        assert!((ox - ox.round()).abs() < 1e-6 && (oy - oy.round()).abs() < 1e-6, "{ox} {oy}");
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        let mut c = cam();
        let before = c.to_world(300.0, 400.0);
        c.zoom_at(300.0, 400.0, 1.7, (1e-9, 1e9));
        let after = c.to_world(300.0, 400.0);
        // Snapping moves the view by under one device pixel.
        let tol = 1.0 / c.scale;
        assert!((before[0] - after[0]).abs() <= tol && (before[1] - after[1]).abs() <= tol);
    }

    #[test]
    fn zoom_respects_limits() {
        let mut c = cam();
        c.zoom_at(0.0, 0.0, 1000.0, (0.1, 2.0));
        assert_eq!(c.scale, 2.0);
    }

    #[test]
    fn tile_world_rect_matches_camera_mapping() {
        let k = TileKey { scale_bits: 0.5f64.to_bits(), x: 3, y: -2 };
        let r = k.world_rect();
        assert_eq!(r.min, [1536.0, 512.0]);
        assert_eq!(r.max, [2048.0, 1024.0]);
    }
}
