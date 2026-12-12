//! Load a DWG into a compact model that the viewport can draw fast.
//!
//! acadrust reads the file and compiles a display list (layer colours,
//! linetypes, block inserts, hatch patterns and SHX text already resolved).
//! We copy that list into flat arrays, set TrueType text ourselves, index it,
//! and drop acadrust's much larger document. See
//! `docs/decisions/0001-dwg-reading-and-rendering.md`.

mod clusters;
mod faces;
pub mod fonts;
mod owners;
mod shx;
mod text;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use acadrust::render::{CompileOptions, Curve, DrawPath, EntityRef, compile};
use acadrust::types::Vector3;
use acadrust::{CadDocument, DwgReadOptions, DwgReader};
use geo_index::rtree::sort::HilbertSort;
use geo_index::rtree::{RTree, RTreeBuilder};

pub use clusters::Cluster;
pub use fonts::MissingFont;
pub use text::{Glyph, Outline, Verb};

/// Axis-aligned rectangle in drawing units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub min: [f64; 2],
    pub max: [f64; 2],
}

impl Rect {
    pub const EMPTY: Rect = Rect { min: [f64::INFINITY; 2], max: [f64::NEG_INFINITY; 2] };

    pub fn new(min: [f64; 2], max: [f64; 2]) -> Rect {
        Rect { min, max }
    }
    pub fn is_empty(&self) -> bool {
        !(self.min[0] <= self.max[0] && self.min[1] <= self.max[1])
    }
    pub fn width(&self) -> f64 {
        self.max[0] - self.min[0]
    }
    pub fn height(&self) -> f64 {
        self.max[1] - self.min[1]
    }
    pub fn center(&self) -> [f64; 2] {
        [(self.min[0] + self.max[0]) * 0.5, (self.min[1] + self.max[1]) * 0.5]
    }
    pub fn include(&mut self, p: [f64; 2]) {
        self.min[0] = self.min[0].min(p[0]);
        self.min[1] = self.min[1].min(p[1]);
        self.max[0] = self.max[0].max(p[0]);
        self.max[1] = self.max[1].max(p[1]);
    }
    pub fn union(&self, o: &Rect) -> Rect {
        Rect {
            min: [self.min[0].min(o.min[0]), self.min[1].min(o.min[1])],
            max: [self.max[0].max(o.max[0]), self.max[1].max(o.max[1])],
        }
    }
    pub fn intersects(&self, o: &Rect) -> bool {
        !self.is_empty()
            && !o.is_empty()
            && self.min[0] <= o.max[0]
            && o.min[0] <= self.max[0]
            && self.min[1] <= o.max[1]
            && o.min[1] <= self.max[1]
    }
}

/// Loading stage, for progress display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Reading,
    Compiling,
    Indexing,
}

/// Called with the current stage and its completed fraction (0.0–1.0).
pub type Progress = Arc<dyn Fn(Stage, f32) + Send + Sync>;

#[derive(Clone, Default)]
pub struct LoadOptions {
    /// Folders searched, with their subfolders, for the fonts text uses;
    /// for example AutoCAD's Fonts folder. The first one that has a font
    /// wins; TrueType fonts installed on this PC come after them.
    pub font_dirs: Vec<PathBuf>,
    pub progress: Option<Progress>,
    /// Set to stop loading. Checked between stages, so a stop takes effect
    /// when the current stage ends; `load` then returns [`Cancelled`].
    pub cancel: Option<Arc<AtomicBool>>,
}

/// The error `load` returns when [`LoadOptions::cancel`] was set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("opening was cancelled")
    }
}

impl std::error::Error for Cancelled {}

#[derive(Clone, Debug)]
pub struct Layer {
    pub name: String,
    pub rgb: [u8; 3],
    /// The colour is ACI 7: white on a dark canvas, black on a light one.
    pub aci7: bool,
    /// State saved in the file. Layers that are off or frozen start hidden.
    pub off: bool,
    pub frozen: bool,
    pub locked: bool,
    /// Number of drawable items on this layer.
    pub items: u32,
}

impl Layer {
    pub fn visible_in_file(&self) -> bool {
        !self.off && !self.frozen
    }
}

/// Analytic stroke piece in drawing units, projected onto the plan (z dropped).
#[derive(Clone, Copy, Debug)]
pub enum Seg {
    Line {
        a: [f64; 2],
        b: [f64; 2],
    },
    /// `c + u·cos t + v·sin t` for `t` in `[start, start + sweep]`.
    Arc {
        c: [f64; 2],
        u: [f64; 2],
        v: [f64; 2],
        start: f64,
        sweep: f64,
    },
    /// Rational cubic Bézier; weights of 1 are an ordinary cubic.
    Cubic {
        p: [[f64; 2]; 4],
        w: [f64; 4],
    },
}

/// Per-stroke flag bits.
pub mod flags {
    pub const CLOSED: u8 = 1;
    /// A zero-length mark from a linetype dot.
    pub const DOT: u8 = 2;
    /// ACI 7: draw in the canvas contrast colour.
    pub const ACI7: u8 = 4;
    /// acadrust could not draw this entity yet and drew its extents instead.
    pub const STAND_IN: u8 = 8;
    /// A line of a hatch's pattern: drawn like any line, but it bounds nothing.
    pub const HATCH: u8 = 16;
    /// A line of a dimension (its own, or its picture's): drawn like any
    /// line, but it bounds nothing, whatever layer it is on.
    pub const DIM: u8 = 32;
}

/// Where an item came from: the entity handle and the chain of block inserts
/// it was reached through (outermost first).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    pub handle: u64,
    pub path_start: u32,
    pub path_len: u32,
}

/// Strokes in struct-of-arrays form. Index `i` is the same stroke in every vector.
#[derive(Default)]
pub struct Strokes {
    pub layer: Vec<u16>,
    pub rgba: Vec<[u8; 4]>,
    pub flags: Vec<u8>,
    pub source: Vec<u32>,
    /// `points[pt_off[i]..pt_off[i + 1]]` are the chord points of stroke `i`.
    pub pt_off: Vec<u32>,
    pub points: Vec<[f64; 2]>,
    /// `segs[seg_off[i]..seg_off[i + 1]]`. When not empty, draw these instead of the points.
    pub seg_off: Vec<u32>,
    pub segs: Vec<Seg>,
}

impl Strokes {
    fn shrink_to_fit(&mut self) {
        self.layer.shrink_to_fit();
        self.rgba.shrink_to_fit();
        self.flags.shrink_to_fit();
        self.source.shrink_to_fit();
        self.pt_off.shrink_to_fit();
        self.points.shrink_to_fit();
        self.seg_off.shrink_to_fit();
        self.segs.shrink_to_fit();
    }

    pub fn len(&self) -> usize {
        self.layer.len()
    }
    pub fn is_empty(&self) -> bool {
        self.layer.is_empty()
    }
    pub fn points(&self, i: usize) -> &[[f64; 2]] {
        &self.points[self.pt_off[i] as usize..self.pt_off[i + 1] as usize]
    }
    pub fn segs(&self, i: usize) -> &[Seg] {
        &self.segs[self.seg_off[i] as usize..self.seg_off[i + 1] as usize]
    }
}

/// Filled areas (solid hatches, solids, wipeouts) as triangles.
#[derive(Default)]
pub struct Fills {
    pub layer: Vec<u16>,
    pub rgba: Vec<[u8; 4]>,
    pub aci7: Vec<bool>,
    pub source: Vec<u32>,
    /// `tris[tri_off[i]..tri_off[i + 1]]`, three points per triangle.
    pub tri_off: Vec<u32>,
    pub tris: Vec<[f64; 2]>,
}

impl Fills {
    fn shrink_to_fit(&mut self) {
        self.layer.shrink_to_fit();
        self.rgba.shrink_to_fit();
        self.aci7.shrink_to_fit();
        self.source.shrink_to_fit();
        self.tri_off.shrink_to_fit();
        self.tris.shrink_to_fit();
    }

    pub fn len(&self) -> usize {
        self.layer.len()
    }
    pub fn is_empty(&self) -> bool {
        self.layer.is_empty()
    }
    pub fn tris(&self, i: usize) -> &[[f64; 2]] {
        &self.tris[self.tri_off[i] as usize..self.tri_off[i + 1] as usize]
    }
}

/// Texts in TrueType fonts, as glyph outlines.
#[derive(Default)]
pub struct Texts {
    pub layer: Vec<u16>,
    pub rgba: Vec<[u8; 4]>,
    pub aci7: Vec<bool>,
    pub source: Vec<u32>,
    /// Maps the em units of text `i`'s glyphs to drawing units, see [`to_drawing`].
    pub xf: Vec<[f64; 6]>,
    /// What text `i` says, without formatting codes (room tags are read from it).
    pub text: Vec<Box<str>>,
    /// `glyphs[glyph_off[i]..glyph_off[i + 1]]` are the glyphs of text `i`.
    pub glyph_off: Vec<u32>,
    pub glyphs: Vec<Glyph>,
    /// Shared by every glyph that uses them.
    pub outlines: Vec<Outline>,
}

impl Texts {
    fn shrink_to_fit(&mut self) {
        self.layer.shrink_to_fit();
        self.rgba.shrink_to_fit();
        self.aci7.shrink_to_fit();
        self.source.shrink_to_fit();
        self.xf.shrink_to_fit();
        self.text.shrink_to_fit();
        self.glyph_off.shrink_to_fit();
        self.glyphs.shrink_to_fit();
        self.outlines.shrink_to_fit();
    }

    pub fn len(&self) -> usize {
        self.layer.len()
    }
    pub fn is_empty(&self) -> bool {
        self.layer.is_empty()
    }
    pub fn glyphs(&self, i: usize) -> &[Glyph] {
        &self.glyphs[self.glyph_off[i] as usize..self.glyph_off[i + 1] as usize]
    }
}

/// A point in em units of a text to drawing units, with that text's
/// `[a, b, c, d, e, f]`: x' = a·x + c·y + e, y' = b·x + d·y + f.
pub fn to_drawing(xf: &[f64; 6], p: [f64; 2]) -> [f64; 2] {
    [xf[0] * p[0] + xf[2] * p[1] + xf[4], xf[1] * p[0] + xf[3] * p[1] + xf[5]]
}

/// What could not be shown, so the user can be told plainly.
#[derive(Default, Debug, Clone)]
pub struct Report {
    /// Entity kinds drawn as a stand-in outline, with counts.
    pub stand_ins: Vec<(String, usize)>,
    pub missing_xrefs: usize,
    pub missing_images: Vec<String>,
    /// Fonts text needs that weren't found or can't be read, most texts first.
    pub missing_fonts: Vec<MissingFont>,
    /// Other skipped entities as ("Kind: reason", count).
    pub other_skipped: Vec<(String, usize)>,
    /// Raster images are not drawn yet.
    pub images: usize,
    /// Rays and construction lines are not drawn yet.
    pub infinite_lines: usize,
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Timings {
    pub read_ms: f64,
    pub compile_ms: f64,
    pub build_ms: f64,
    pub index_ms: f64,
}

impl Timings {
    pub fn total_ms(&self) -> f64 {
        self.read_ms + self.compile_ms + self.build_ms + self.index_ms
    }
}

/// A loaded drawing, ready to draw.
///
/// Items are numbered fills first, then strokes, then texts, so drawing
/// items in ascending order puts lines on top of solid fills and text on top.
pub struct Drawing {
    pub path: PathBuf,
    /// `$INSUNITS`: 0 unitless, 1 inches, 4 millimetres, 5 centimetres, 6 metres.
    pub units: i16,
    pub layers: Vec<Layer>,
    pub fills: Fills,
    pub strokes: Strokes,
    pub texts: Texts,
    pub sources: Vec<Source>,
    pub insert_paths: Vec<u64>,
    /// Largest side of each item's box in drawing units, used to draw
    /// sub-pixel items as single pixels.
    pub item_size: Vec<f32>,
    /// Spatial index over all items. `None` when the drawing has no geometry.
    pub index: Option<RTree<f64>>,
    pub bounds: Rect,
    /// The last view saved in the file (AutoCAD's `*Active` viewport), when
    /// it is a plan view that overlaps the drawing.
    pub saved_view: Option<Rect>,
    /// Islands of content, largest first.
    pub clusters: Vec<Cluster>,
    /// Bounds without small, far-away strays.
    pub content: Rect,
    pub report: Report,
    pub timings: Timings,
}

impl Drawing {
    pub fn item_count(&self) -> usize {
        self.item_size.len()
    }
    /// Item id of stroke `i`.
    pub fn stroke_item(&self, i: usize) -> usize {
        self.fills.len() + i
    }
    /// The strokes whose bounds reach into `area`, in no order.
    pub fn strokes_in(&self, area: Rect) -> Vec<usize> {
        use geo_index::rtree::RTreeIndex;
        let Some(index) = &self.index else { return Vec::new() };
        let (fills, strokes) = (self.fills.len(), self.strokes.len());
        index
            .search(area.min[0], area.min[1], area.max[0], area.max[1])
            .into_iter()
            .filter_map(|id| (id as usize).checked_sub(fills).filter(|&i| i < strokes))
            .collect()
    }
    /// Item id of text `i`.
    pub fn text_item(&self, i: usize) -> usize {
        self.fills.len() + self.strokes.len() + i
    }
    /// The view to show when the drawing opens: the saved view if there is
    /// one, otherwise the main content.
    pub fn initial_view(&self) -> Rect {
        self.saved_view.unwrap_or(self.content)
    }

    /// A drawing made of polylines, `(layer, points)`, for tests and
    /// examples that must not depend on private DWG files. Each layer is
    /// `(name, rgb)`.
    pub fn from_polylines(layers: &[(&str, [u8; 3])], lines: &[(u16, Vec<[f64; 2]>)]) -> Drawing {
        let layers: Vec<Layer> = layers
            .iter()
            .map(|(name, rgb)| Layer {
                name: name.to_string(),
                rgb: *rgb,
                aci7: false,
                off: false,
                frozen: false,
                locked: false,
                items: 0,
            })
            .collect();
        let mut drawing = Drawing {
            path: PathBuf::from("synthetic.dwg"),
            units: 4,
            layers,
            fills: Fills::default(),
            strokes: Strokes::default(),
            texts: Texts::default(),
            sources: Vec::new(),
            insert_paths: Vec::new(),
            item_size: Vec::new(),
            index: None,
            bounds: Rect::EMPTY,
            saved_view: None,
            clusters: Vec::new(),
            content: Rect::EMPTY,
            report: Report::default(),
            timings: Timings::default(),
        };
        let mut boxes = Vec::with_capacity(lines.len());
        let s = &mut drawing.strokes;
        s.pt_off.push(0);
        s.seg_off.push(0);
        for (layer, points) in lines {
            let mut r = Rect::EMPTY;
            points.iter().for_each(|p| r.include(*p));
            let [cr, cg, cb] = drawing.layers[*layer as usize].rgb;
            s.layer.push(*layer);
            s.rgba.push([cr, cg, cb, 255]);
            s.flags.push(0);
            s.source.push(0);
            s.points.extend_from_slice(points);
            s.pt_off.push(s.points.len() as u32);
            s.seg_off.push(s.segs.len() as u32);
            drawing.layers[*layer as usize].items += 1;
            drawing.bounds = drawing.bounds.union(&r);
            drawing.item_size.push(r.width().max(r.height()) as f32);
            boxes.push([r.min[0], r.min[1], r.max[0], r.max[1]]);
        }
        if !boxes.is_empty() {
            let mut b = RTreeBuilder::<f64>::new(boxes.len() as u32);
            for bx in &boxes {
                b.add(bx[0], bx[1], bx[2], bx[3]);
            }
            drawing.index = Some(b.finish::<HilbertSort>());
        }
        drawing.clusters = clusters::find(&boxes, drawing.bounds);
        drawing.content = clusters::content(&drawing.clusters, boxes.len(), drawing.bounds);
        drawing
    }

    /// Add texts with no glyphs, for tests: `(layer, text, insertion point,
    /// height)`. They are not drawn, but read as room tags.
    pub fn with_labels(mut self, labels: &[(u16, &str, [f64; 2], f64)]) -> Drawing {
        let t = &mut self.texts;
        if t.glyph_off.is_empty() {
            t.glyph_off.push(0);
        }
        for &(layer, text, [x, y], h) in labels {
            let [r, g, b] = self.layers[layer as usize].rgb;
            t.layer.push(layer);
            t.rgba.push([r, g, b, 255]);
            t.aci7.push(false);
            t.source.push(0);
            t.xf.push([h, 0.0, 0.0, h, x, y]);
            t.text.push(text.into());
            t.glyph_off.push(t.glyphs.len() as u32);
            self.layers[layer as usize].items += 1;
            self.item_size.push(h as f32);
        }
        self
    }
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn xy(v: Vector3) -> [f64; 2] {
    [v.x, v.y]
}

fn finite(p: [f64; 2]) -> bool {
    p[0].is_finite() && p[1].is_finite()
}

/// Id of an item's source. compile emits all pieces of one entity together,
/// so comparing with the last source removes nearly all duplicates.
fn source_id(r: &acadrust::render::EntityRef, sources: &mut Vec<Source>, insert_paths: &mut Vec<u64>) -> u32 {
    let handle = u64::from(r.handle);
    if let Some(last) = sources.last() {
        // The last source's insert path is the tail of `insert_paths`.
        let tail = &insert_paths[last.path_start as usize..];
        if last.handle == handle
            && tail.len() == r.insert_path.len()
            && tail.iter().zip(&r.insert_path).all(|(a, b)| *a == u64::from(*b))
        {
            return (sources.len() - 1) as u32;
        }
    }
    sources.push(Source { handle, path_start: insert_paths.len() as u32, path_len: r.insert_path.len() as u32 });
    insert_paths.extend(r.insert_path.iter().map(|h| u64::from(*h)));
    (sources.len() - 1) as u32
}

/// The layer an entity is drawn on: its own, or for one on layer 0 in a
/// block, the layer of the insert that holds it (as acadrust's strokes).
fn drawn_layer(doc: &CadDocument, source: &EntityRef) -> String {
    let layer = |h| doc.get_entity(h).map(|e| e.common().layer.clone()).unwrap_or_default();
    let on_zero = |l: &str| l.is_empty() || l == "0";
    let own = layer(source.handle);
    if !on_zero(&own) {
        return own;
    }
    source.insert_path.iter().rev().map(|h| layer(*h)).find(|l| !on_zero(l)).unwrap_or_else(|| "0".to_string())
}

/// Open a DWG file.
pub fn load(path: impl AsRef<Path>, opts: &LoadOptions) -> anyhow::Result<Drawing> {
    let path = path.as_ref();
    let report_progress = |stage: Stage, f: f32| {
        if let Some(p) = &opts.progress {
            p(stage, f)
        }
    };
    let check_cancel = || -> anyhow::Result<()> {
        match &opts.cancel {
            Some(c) if c.load(Ordering::Relaxed) => Err(Cancelled.into()),
            _ => Ok(()),
        }
    };
    check_cancel()?;

    // 1. Read. The lean options skip bytes kept only for a byte-exact re-save.
    report_progress(Stage::Reading, 0.0);
    let t = Instant::now();
    let read_opts = DwgReadOptions::default().without_roundtrip_data().with_deferred_solid_reference_point();
    // Open it ourselves first, so "not found" and "no permission" arrive as
    // plain I/O errors the viewer can explain, not inside the reader's error.
    drop(std::fs::File::open(path)?);
    let mut reader = DwgReader::from_file_with_options(path, read_opts)?;
    if let Some(p) = opts.progress.clone() {
        reader.set_progress_callback(Arc::new(move |permille: u16| p(Stage::Reading, f32::from(permille) / 1000.0)));
    }
    let mut doc = reader.read()?;
    let read_ms = ms(t);

    // 2. Remember each layer's saved state, then compile with every layer
    //    visible so the viewer can switch any layer on.
    let mut layers: Vec<Layer> = Vec::with_capacity(doc.layers.len());
    let mut layer_ix: HashMap<String, u16> = HashMap::new();
    for l in doc.layers.iter() {
        let aci7 = matches!(l.color, acadrust::types::Color::Index(7));
        let rgb = l.color.rgb().map(|(r, g, b)| [r, g, b]).unwrap_or([255, 255, 255]);
        layer_ix.insert(l.name.clone(), layers.len() as u16);
        layers.push(Layer {
            name: l.name.clone(),
            rgb,
            aci7,
            off: l.is_off(),
            frozen: l.is_frozen(),
            locked: l.is_locked(),
            items: 0,
        });
    }
    for l in doc.layers.iter_mut() {
        l.turn_on();
        l.thaw();
    }
    let units = doc.header.insertion_units;
    let saved_view = doc.vports.iter().find(|v| v.name.eq_ignore_ascii_case("*Active")).and_then(|v| {
        let plan = v.view_direction.x.abs() < 1e-9
            && v.view_direction.y.abs() < 1e-9
            && v.view_direction.z > 0.0
            && v.view_twist.abs() < 1e-9;
        let h = v.view_height;
        let w = h * v.aspect_ratio;
        if !plan || !(h > 0.0 && h.is_finite() && w > 0.0 && w.is_finite()) {
            return None;
        }
        // The view centre is in display coordinates, whose origin is the view target.
        let c = [v.view_target.x + v.view_center.x, v.view_target.y + v.view_center.y];
        Some(Rect::new([c[0] - w / 2.0, c[1] - h / 2.0], [c[0] + w / 2.0, c[1] + h / 2.0]))
    });

    check_cancel()?;
    report_progress(Stage::Compiling, 0.0);
    let t = Instant::now();
    text::unescape_all(&mut doc);
    let fonts::Fonts { files, missing: missing_fonts, names, truetype, mut typesetter } =
        fonts::resolve(&doc, &opts.font_dirs);
    let compile_opts = CompileOptions {
        font_files: files,
        font_dirs: names.iter().map(|n| n.path().to_path_buf()).collect(),
        ..Default::default()
    };
    let mut scene = compile(&doc, &compile_opts);
    drop(names);
    // Lines of multi-line text come without their text's handle (owners.rs).
    let owners = owners::Owners::new(&doc);
    for g in scene.glyphs.iter_mut().filter(|g| g.source.handle == acadrust::types::Handle::NULL) {
        if let Some(h) = owners.owner(&g.text, [g.anchor.x, g.anchor.y], !g.source.insert_path.is_empty()) {
            g.source.handle = h;
        }
    }
    drop(owners);
    let text_layers: Vec<String> = scene.glyphs.iter().map(|g| drawn_layer(&doc, &g.source)).collect();
    // Which strokes are a hatch's pattern, and which a dimension's: drawn
    // from the picture of it AutoCAD keeps in a block, reached through the
    // dimension. (One saved with no picture is drawn from what it measures,
    // in lines that keep no trace of it.) An entity's strokes come together.
    use acadrust::entities::EntityType;
    let is_dim = |h| matches!(doc.get_entity(h), Some(EntityType::Dimension(_)));
    let mut last = (acadrust::types::Handle::NULL, 0u8);
    let mut last_path: &[acadrust::types::Handle] = &[];
    let kinds: Vec<u8> = scene
        .strokes
        .iter()
        .map(|st| {
            if st.source.handle != last.0 || st.source.insert_path.as_slice() != last_path {
                let entity = doc.get_entity(st.source.handle);
                let mut kind = 0;
                if matches!(entity, Some(EntityType::Hatch(_))) {
                    kind |= flags::HATCH;
                }
                if matches!(entity, Some(EntityType::Dimension(_))) || st.source.insert_path.iter().any(|&h| is_dim(h))
                {
                    kind |= flags::DIM;
                }
                last = (st.source.handle, kind);
                last_path = &st.source.insert_path;
            }
            last.1
        })
        .collect();
    let compile_ms = ms(t);
    drop(doc);
    check_cancel()?;

    // 3. Copy the display list into flat arrays.
    let t = Instant::now();
    let mut layer_of = |name: &str, layers: &mut Vec<Layer>| -> u16 {
        if let Some(&i) = layer_ix.get(name) {
            return i;
        }
        let i = layers.len() as u16;
        layers.push(Layer {
            name: name.to_string(),
            rgb: [255, 255, 255],
            aci7: true,
            off: false,
            frozen: false,
            locked: false,
            items: 0,
        });
        layer_ix.insert(name.to_string(), i);
        i
    };
    let mut sources: Vec<Source> = Vec::new();
    let mut insert_paths: Vec<u64> = Vec::new();
    let mut boxes: Vec<[f64; 4]> = Vec::with_capacity(scene.fills.len() + scene.strokes.len());
    let mut item_size: Vec<f32> = Vec::with_capacity(boxes.capacity());
    let mut bounds = Rect::EMPTY;
    let mut push_box = |r: Rect, boxes: &mut Vec<[f64; 4]>, item_size: &mut Vec<f32>| {
        boxes.push([r.min[0], r.min[1], r.max[0], r.max[1]]);
        item_size.push(r.width().max(r.height()) as f32);
        bounds = bounds.union(&r);
    };
    let rgba = |rgb: [u8; 3], opacity: f32| [rgb[0], rgb[1], rgb[2], (opacity.clamp(0.0, 1.0) * 255.0).round() as u8];

    let mut fills = Fills::default();
    fills.tri_off.push(0);
    for f in &scene.fills {
        let mut r = Rect::EMPTY;
        let start = fills.tris.len();
        for t in f.triangles.chunks_exact(3) {
            let tri = [xy(t[0]), xy(t[1]), xy(t[2])];
            if !tri.iter().all(|p| finite(*p)) {
                continue;
            }
            for p in tri {
                r.include(p);
                fills.tris.push(p);
            }
        }
        if fills.tris.len() == start || r.is_empty() {
            continue;
        }
        let li = layer_of(&f.style.layer, &mut layers);
        layers[li as usize].items += 1;
        fills.layer.push(li);
        fills.rgba.push(rgba(f.style.rgb, f.style.opacity));
        fills.aci7.push(f.style.aci7);
        fills.source.push(source_id(&f.source, &mut sources, &mut insert_paths));
        fills.tri_off.push(fills.tris.len() as u32);
        push_box(r, &mut boxes, &mut item_size);
    }

    let mut strokes = Strokes::default();
    strokes.pt_off.push(0);
    strokes.seg_off.push(0);
    let mut infinite_lines = 0usize;
    for (st, &kind) in scene.strokes.iter().zip(&kinds) {
        if st.path == DrawPath::Infinite {
            infinite_lines += 1;
            continue;
        }
        let mut r = Rect::EMPTY;
        let pt_start = strokes.points.len();
        for p in &st.points {
            let p = xy(*p);
            if finite(p) {
                r.include(p);
                strokes.points.push(p);
            }
        }
        let seg_start = strokes.segs.len();
        for c in &st.curves {
            let seg = match *c {
                Curve::Line { start, end } => Seg::Line { a: xy(start), b: xy(end) },
                Curve::Elliptic { center, u, v, start, sweep } => {
                    Seg::Arc { c: xy(center), u: xy(u), v: xy(v), start, sweep }
                }
                Curve::Cubic { p0, p1, p2, p3, weights } => {
                    Seg::Cubic { p: [xy(p0), xy(p1), xy(p2), xy(p3)], w: weights }
                }
            };
            if pt_start == strokes.points.len() {
                // No chord points: take the box from the control points.
                match seg {
                    Seg::Line { a, b } => {
                        r.include(a);
                        r.include(b);
                    }
                    Seg::Arc { c, u, v, .. } => {
                        let ex = (u[0].hypot(v[0]), u[1].hypot(v[1]));
                        r.include([c[0] - ex.0, c[1] - ex.1]);
                        r.include([c[0] + ex.0, c[1] + ex.1]);
                    }
                    Seg::Cubic { p, .. } => p.iter().for_each(|q| r.include(*q)),
                }
            }
            strokes.segs.push(seg);
        }
        if r.is_empty() || !finite(r.min) || !finite(r.max) {
            strokes.points.truncate(pt_start);
            strokes.segs.truncate(seg_start);
            continue;
        }
        let li = layer_of(&st.style.layer, &mut layers);
        layers[li as usize].items += 1;
        let mut fl = 0u8;
        if st.closed {
            fl |= flags::CLOSED;
        }
        if st.dot {
            fl |= flags::DOT;
        }
        if st.style.aci7 {
            fl |= flags::ACI7;
        }
        if st.path == DrawPath::Fallback {
            fl |= flags::STAND_IN;
        }
        fl |= kind;
        strokes.layer.push(li);
        strokes.rgba.push(rgba(st.style.rgb, st.style.opacity));
        strokes.flags.push(fl);
        strokes.source.push(source_id(&st.source, &mut sources, &mut insert_paths));
        strokes.pt_off.push(strokes.points.len() as u32);
        strokes.seg_off.push(strokes.segs.len() as u32);
        push_box(r, &mut boxes, &mut item_size);
    }

    // Texts in TrueType fonts, set by us (acadrust gives only where they go).
    let mut texts = Texts::default();
    texts.glyph_off.push(0);
    let mut unset = 0usize;
    for (run, layer) in scene.glyphs.iter().zip(&text_layers) {
        let font = run.font_path.file_name().and_then(|n| truetype.get(&n.to_string_lossy().to_ascii_lowercase()));
        let Some(&font) = font else {
            unset += 1;
            continue;
        };
        let plain = text::plain(&run.text);
        let line = typesetter.line(font, &plain);
        let at = text::Run {
            anchor: xy(run.anchor),
            axis_x: xy(run.axis_x),
            axis_y: xy(run.axis_y),
            height: run.height,
            width_factor: run.width_factor,
            horizontal: run.horizontal,
            vertical: run.vertical,
            oblique: run.oblique,
            backward: run.backward,
            upside_down: run.upside_down,
        };
        let Some(xf) = text::place(&at, &line).filter(|_| !line.glyphs.is_empty()) else { continue };
        let mut r = Rect::EMPTY;
        for g in &line.glyphs {
            let [x0, y0, x1, y1] = typesetter.outlines[g.outline as usize].bounds.map(f64::from);
            let [ax, ay] = g.at.map(f64::from);
            for p in [[x0, y0], [x1, y0], [x1, y1], [x0, y1]] {
                r.include(to_drawing(&xf, [p[0] + ax, p[1] + ay]));
            }
        }
        if r.is_empty() || !finite(r.min) || !finite(r.max) {
            continue;
        }
        let li = layer_of(layer, &mut layers);
        layers[li as usize].items += 1;
        texts.layer.push(li);
        texts.rgba.push(rgba(run.rgb, run.opacity));
        texts.aci7.push(run.aci7);
        texts.source.push(source_id(&run.source, &mut sources, &mut insert_paths));
        texts.xf.push(xf);
        texts.text.push(plain.into_boxed_str());
        texts.glyphs.extend_from_slice(&line.glyphs);
        texts.glyph_off.push(texts.glyphs.len() as u32);
        push_box(r, &mut boxes, &mut item_size);
    }
    texts.outlines = std::mem::take(&mut typesetter.outlines);

    // 4. Report what could not be shown.
    let mut report = Report { infinite_lines, missing_fonts, images: scene.pictures.len(), ..Default::default() };
    let mut stand_ins: BTreeMap<String, usize> = BTreeMap::new();
    for f in &scene.fallbacks {
        *stand_ins.entry(f.kind.clone()).or_default() += 1;
    }
    report.stand_ins = stand_ins.into_iter().collect();
    let mut other: BTreeMap<String, usize> = BTreeMap::new();
    for s in &scene.skipped {
        let reason = s.reason.as_str();
        if reason.contains("unresolved xref") {
            report.missing_xrefs += 1;
        } else if let Some(rest) = reason.strip_prefix("image file ") {
            let name = rest.trim_end_matches(" was not found").to_string();
            if !report.missing_images.contains(&name) {
                report.missing_images.push(name);
            }
        } else {
            *other.entry(format!("{}: {}", s.kind, reason)).or_default() += 1;
        }
    }
    if unset > 0 {
        other.insert("Text: its TrueType font can't be read".to_string(), unset);
    }
    report.other_skipped = other.into_iter().collect();
    drop(scene);
    let build_ms = ms(t);

    // 5. Index and find islands of content.
    check_cancel()?;
    report_progress(Stage::Indexing, 0.0);
    let t = Instant::now();
    let index = if boxes.is_empty() {
        None
    } else {
        let mut b = RTreeBuilder::<f64>::new(boxes.len() as u32);
        for bx in &boxes {
            b.add(bx[0], bx[1], bx[2], bx[3]);
        }
        Some(b.finish::<HilbertSort>())
    };
    let clusters = clusters::find(&boxes, bounds);
    let content = clusters::content(&clusters, boxes.len(), bounds);
    let saved_view = saved_view.filter(|v| v.intersects(&bounds));
    let index_ms = ms(t);
    report_progress(Stage::Indexing, 1.0);

    // Growth left up to half of each big buffer unused (D01: 110 MB of points).
    strokes.shrink_to_fit();
    fills.shrink_to_fit();
    texts.shrink_to_fit();
    sources.shrink_to_fit();
    insert_paths.shrink_to_fit();
    item_size.shrink_to_fit();
    Ok(Drawing {
        path: path.to_path_buf(),
        units,
        layers,
        fills,
        strokes,
        texts,
        sources,
        insert_paths,
        item_size,
        index,
        bounds,
        saved_view,
        clusters,
        content,
        report,
        timings: Timings { read_ms, compile_ms, build_ms, index_ms },
    })
}
