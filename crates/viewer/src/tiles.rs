//! Tile cache. Tiles are drawn on worker threads and shown as GPU images.
//!
//! Pan and zoom never wait for drawing (docs/DESIGN.md §7): each frame shows
//! the sharp tiles it has, and fills gaps with the last complete view and a
//! low-resolution overview, both stretched to the current camera. Missing
//! tiles are requested nearest-to-centre first; requests for a scale or layer
//! state the view has already left are skipped before any drawing starts.

use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use etk_drawing::{Drawing, Rect};
use etk_viewport::{Camera, CanvasStyle, TILE, TileKey, render_tile};
use futures::channel::mpsc;
use gpui_kit::RenderImage;

/// Longest side, in device pixels, of the overview image of the whole drawing.
const OVERVIEW_PX: u32 = 2048;

/// A tile at one layer state (`rev`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Key {
    pub rev: u64,
    pub tile: TileKey,
}

/// Messages from worker threads.
pub(crate) enum Done {
    Tile(Key, Arc<RenderImage>),
    /// Skipped because the view moved on before drawing started.
    Skipped(Key),
}

/// What the view currently wants; workers check it before drawing.
#[derive(Default)]
struct Wanted {
    scale_bits: AtomicU64,
    rev: AtomicU64,
}

struct Cached {
    image: Arc<RenderImage>,
    last_used: u64,
}

/// One image to paint, placed in drawing coordinates.
pub(crate) struct Sprite {
    pub world: Rect,
    pub image: Arc<RenderImage>,
    /// Drawn at exactly the current scale (else stretched).
    pub exact: Option<TileKey>,
}

pub(crate) struct TileStore {
    drawing: Arc<Drawing>,
    style: CanvasStyle,
    visible: Arc<Vec<bool>>,
    rev: u64,
    cache: HashMap<Key, Cached>,
    in_flight: HashSet<Key>,
    overview: HashMap<Key, Arc<RenderImage>>,
    overview_rev: Option<u64>,
    /// `f64::to_bits` of the overview's scale.
    overview_scale: u64,
    /// Tiles of the last view that was fully sharp, shown under gaps.
    last_complete: Vec<Key>,
    frame: u64,
    wanted: Arc<Wanted>,
    tx: mpsc::UnboundedSender<Done>,
    /// Images removed from the cache; the GPU atlas copy is freed at paint.
    evicted: Vec<Arc<RenderImage>>,
}

impl TileStore {
    pub fn new(
        drawing: Arc<Drawing>,
        visible: Arc<Vec<bool>>,
        style: CanvasStyle,
    ) -> (Self, mpsc::UnboundedReceiver<Done>) {
        let (tx, rx) = mpsc::unbounded();
        let overview_scale = Camera::fit(drawing.content, OVERVIEW_PX, OVERVIEW_PX).scale.to_bits();
        let store = Self {
            drawing,
            style,
            visible,
            rev: 1,
            cache: HashMap::new(),
            in_flight: HashSet::new(),
            overview: HashMap::new(),
            overview_rev: None,
            overview_scale,
            last_complete: Vec::new(),
            frame: 0,
            wanted: Arc::new(Wanted::default()),
            tx,
            evicted: Vec::new(),
        };
        (store, rx)
    }

    pub fn style(&self) -> CanvasStyle {
        self.style
    }

    /// New layer visibility: tiles must be drawn again. Old tiles stay on
    /// screen until the new ones arrive, so nothing flashes.
    pub fn set_visible(&mut self, visible: Arc<Vec<bool>>) {
        if Arc::ptr_eq(&visible, &self.visible) {
            return;
        }
        self.visible = visible;
        self.rev += 1;
    }

    pub fn set_style(&mut self, style: CanvasStyle) {
        self.style = style;
        self.rev += 1;
        self.last_complete.clear();
        self.overview.clear();
        self.overview_rev = None;
    }

    pub fn receive(&mut self, done: Done) {
        match done {
            Done::Tile(key, image) => {
                self.in_flight.remove(&key);
                if key.tile.scale_bits == self.overview_scale {
                    self.overview.insert(key, image);
                } else {
                    self.cache.insert(key, Cached { image, last_used: self.frame });
                }
            }
            Done::Skipped(key) => {
                self.in_flight.remove(&key);
            }
        }
    }

    /// Images to free from the GPU atlas.
    pub fn take_evicted(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.evicted)
    }

    /// Plan one frame for `cam`: request missing tiles and return the images
    /// to paint, back to front. Also returns whether the view is fully sharp.
    pub fn plan(&mut self, cam: &Camera) -> (Vec<Sprite>, bool) {
        self.frame += 1;
        let rev = self.rev;
        self.wanted.scale_bits.store(cam.scale.to_bits(), Ordering::Relaxed);
        self.wanted.rev.store(rev, Ordering::Relaxed);

        let needed: Vec<Key> = cam.tiles().into_iter().map(|tile| Key { rev, tile }).collect();
        let mut exact = Vec::with_capacity(needed.len());
        let mut complete = true;
        for key in &needed {
            if let Some(c) = self.cache.get_mut(key) {
                c.last_used = self.frame;
                exact.push(Sprite { world: key.tile.world_rect(), image: c.image.clone(), exact: Some(key.tile) });
            } else {
                complete = false;
                if !self.in_flight.contains(key) {
                    self.spawn(*key, true);
                }
            }
        }
        if self.overview_rev != Some(rev) {
            self.request_overview(rev);
        }

        let mut sprites = Vec::new();
        if !complete {
            let view = cam.world_rect();
            // Overview of the current layer state if ready, else whatever overview exists.
            for (key, image) in &self.overview {
                let world = key.tile.world_rect();
                if world.intersects(&view) {
                    sprites.push(Sprite { world, image: image.clone(), exact: None });
                }
            }
            for key in &self.last_complete {
                if let Some(c) = self.cache.get_mut(key) {
                    let world = key.tile.world_rect();
                    if world.intersects(&view) {
                        c.last_used = self.frame;
                        sprites.push(Sprite { world, image: c.image.clone(), exact: None });
                    }
                }
            }
        } else {
            self.last_complete = needed.clone();
        }
        // Once the newest overview is complete, drop older ones.
        let current = self.overview_rev;
        let pending = self.in_flight.iter().any(|k| Some(k.rev) == current && k.tile.scale_bits == self.overview_scale);
        if !pending {
            self.overview.retain(|k, _| Some(k.rev) == current);
        }
        sprites.extend(exact);
        self.evict(needed.len());
        (sprites, complete)
    }

    fn request_overview(&mut self, rev: u64) {
        if self.drawing.content.is_empty() {
            return;
        }
        let cam = Camera::fit(self.drawing.content, OVERVIEW_PX, OVERVIEW_PX);
        self.overview_rev = Some(rev);
        for tile in cam.tiles() {
            let key = Key { rev, tile };
            self.in_flight.insert(key);
            self.spawn(key, false);
        }
    }

    fn spawn(&mut self, key: Key, skip_if_stale: bool) {
        self.in_flight.insert(key);
        let drawing = self.drawing.clone();
        let visible = self.visible.clone();
        let style = self.style;
        let wanted = self.wanted.clone();
        let tx = self.tx.clone();
        rayon::spawn(move || {
            if skip_if_stale
                && (wanted.scale_bits.load(Ordering::Relaxed) != key.tile.scale_bits
                    || wanted.rev.load(Ordering::Relaxed) != key.rev)
            {
                let _ = tx.unbounded_send(Done::Skipped(key));
                return;
            }
            // A panic in a rayon job aborts the whole app, so catch it here. The
            // tile stays blank (and cached, so it is not retried every frame).
            let rendered =
                std::panic::catch_unwind(AssertUnwindSafe(|| render_tile(&drawing, key.tile, &visible, &style).take()));
            let pixels = rendered.unwrap_or_else(|_| {
                eprintln!("tile {:?} could not be drawn; left blank", key.tile);
                vec![0; (TILE * TILE * 4) as usize]
            });
            let _ = tx.unbounded_send(Done::Tile(key, Arc::new(to_image(pixels))));
        });
    }

    /// Keep about three screens of tiles; drop the least recently used.
    fn evict(&mut self, on_screen: usize) {
        let cap = (on_screen * 3).max(96);
        if self.cache.len() <= cap {
            return;
        }
        let mut by_age: Vec<(u64, Key)> =
            self.cache.iter().filter(|(_, c)| c.last_used < self.frame).map(|(k, c)| (c.last_used, *k)).collect();
        by_age.sort_unstable_by_key(|(age, _)| *age);
        let excess = self.cache.len() - cap;
        for (_, key) in by_age.into_iter().take(excess) {
            if let Some(c) = self.cache.remove(&key) {
                self.evicted.push(c.image);
            }
        }
        let cache = &self.cache;
        self.last_complete.retain(|k| cache.contains_key(k));
    }
}

/// tiny-skia gives premultiplied RGBA; GPUI wants BGRA. Tiles are opaque,
/// so premultiplication changes nothing and only the channels swap.
fn to_image(mut rgba: Vec<u8>) -> RenderImage {
    for px in rgba.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let buffer = image::RgbaImage::from_raw(TILE, TILE, rgba).expect("a tile holds TILE×TILE pixels");
    RenderImage::new(smallvec::smallvec![image::Frame::new(buffer)])
}
