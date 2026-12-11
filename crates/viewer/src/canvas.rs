//! The drawing canvas: AutoCAD navigation over cached tiles.
//!
//! Wheel zooms at the pointer, the held wheel pans, a double-click of the
//! wheel zooms to the main content (docs/DESIGN.md §6.1). View changes are
//! instant and go into a view history, never the undo stack.
//!
//! Detected rooms are drawn over the tiles: a dashed outline each, and the
//! selected one with the selection glow and the openings closed to measure
//! it. A click picks the room under the pointer (DESIGN §8).
//!
//! The engineer's boundaries and tags are drawn too, rooms with a type are
//! filled in its colour, and while a tool runs a click places a point,
//! snapped to the walls (DESIGN §5.2b).

use std::sync::Arc;
use std::time::Duration;

use etk_drawing::Rect;
use etk_viewport::{Camera, CanvasStyle, TILE};
use futures::StreamExt as _;
use gpui_kit::{
    App, Bounds, ContentMask, Context, Corners, CursorStyle, DispatchPhase, Entity, FocusHandle, Focusable, Hitbox,
    HitboxBehavior, Hsla, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement as _, PathBuilder, PinchEvent, Pixels, Point, Render, RenderImage, Rgba, ScrollDelta,
    ScrollEvent, Styled as _, Subscription, Task, TestSupportExt as _, Window, canvas, div, fill, point,
    prelude::FluentBuilder as _, px, size,
};

use gpui_kit::component::ActiveTheme as _;

use crate::actions::*;
use crate::boundary::{Snap, SnapKind};
use crate::document::DrawingDoc;
use crate::persist::SavedView;
use crate::rooms::{Mark, Rooms, Row, Tool};
use crate::tiles::{Sprite, TileStore};

/// Zoom per wheel notch. To be matched side by side with AutoCAD's default
/// ZOOMFACTOR of 60 (DESIGN §6.1, test).
const WHEEL_STEP: f64 = 1.25;
/// GPUI reports one wheel notch as 3 lines on Linux and, with Windows'
/// default setting, on Windows.
const LINES_PER_NOTCH: f32 = 3.0;
/// Touchpad scroll distance that counts as one notch.
const PX_PER_NOTCH: f32 = 60.0;
/// Zoom step for Ctrl+= and Ctrl+-.
const KEY_ZOOM: f64 = 1.5;
/// A wheel or touchpad zoom ends when no zoom arrives for this long; the
/// view is then recorded in the view history.
const GESTURE_END: Duration = Duration::from_millis(500);
/// How near a point snaps, in logical pixels (DESIGN §5.2b).
const SNAP_PX: f64 = 10.0;
/// How near a click picks a boundary or tag, in logical pixels.
const PICK_PX: f64 = 6.0;

/// A remembered view, independent of window size and display scaling.
#[derive(Clone, Copy, Debug, PartialEq)]
struct View {
    center: [f64; 2],
    /// Device pixels per drawing unit, divided by the display scale factor.
    scale: f64,
}

pub struct DrawingCanvas {
    doc: Entity<DrawingDoc>,
    rooms: Entity<Rooms>,
    focus: FocusHandle,
    tiles: TileStore,
    camera: Option<Camera>,
    scale_factor: f32,
    /// A view to fit at the next layout (the first view, or one asked for
    /// before the canvas had a size).
    pending_fit: Option<Rect>,
    /// A remembered view to start from, used at the first layout if it
    /// still overlaps the drawing.
    pending_view: Option<SavedView>,
    /// Logical scale of the view the drawing opened at: 100% in the status
    /// bar. Model space has no natural 100% (AutoCAD shows no zoom number),
    /// and the main content can be hundreds of times larger than a saved
    /// view, so the opening view is the reference. Fixed: panels opening or
    /// the window resizing never change the number; only zooming does.
    reference_scale: Option<f64>,
    history: Vec<View>,
    history_ix: usize,
    panning: Option<Point<Pixels>>,
    cursor: Option<[f64; 2]>,
    /// Where the next point of a tool would go, if it snaps.
    snap: Option<Snap>,
    /// Shift is down: the next segment is horizontal or vertical.
    ortho: bool,
    sharp: bool,
    gesture_end: Option<Task<()>>,
    _receive: Task<()>,
    _observe_doc: Subscription,
    _observe_rooms: Subscription,
}

impl DrawingCanvas {
    /// `start`: the view the user left this drawing at, if remembered.
    pub fn new(
        doc: Entity<DrawingDoc>,
        rooms: Entity<Rooms>,
        style: CanvasStyle,
        start: Option<SavedView>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (drawing, visible) = {
            let d = doc.read(cx);
            (d.drawing().clone(), d.visible().clone())
        };
        let (tiles, mut done) = TileStore::new(drawing.clone(), visible, style);
        let receive = cx.spawn(async move |this, cx| {
            while let Some(first) = done.next().await {
                let mut batch = vec![first];
                while let Ok(more) = done.try_recv() {
                    batch.push(more);
                }
                let applied = this.update(cx, |canvas, cx| {
                    for d in batch {
                        canvas.tiles.receive(d);
                    }
                    cx.notify();
                });
                if applied.is_err() {
                    break;
                }
            }
        });
        let observe_doc = cx.observe(&doc, |canvas, doc, cx| {
            canvas.tiles.set_visible(doc.read(cx).visible().clone());
            cx.notify();
        });
        let observe_rooms = cx.observe(&rooms, |_, _, cx| cx.notify());
        Self {
            doc,
            rooms,
            focus: cx.focus_handle().tab_stop(true),
            tiles,
            camera: None,
            scale_factor: 1.0,
            pending_fit: Some(drawing.initial_view()),
            pending_view: start,
            reference_scale: None,
            history: Vec::new(),
            history_ix: 0,
            panning: None,
            cursor: None,
            snap: None,
            ortho: false,
            sharp: false,
            gesture_end: None,
            _receive: receive,
            _observe_doc: observe_doc,
            _observe_rooms: observe_rooms,
        }
    }

    /// The part of the drawing in view, once the canvas has a size.
    pub fn view_rect(&self) -> Option<Rect> {
        self.camera.map(|cam| cam.world_rect())
    }

    /// The part of the drawing that stays in view if the canvas loses
    /// `less` of its height, as when a dock opens below it: the view keeps
    /// its centre and zoom.
    pub fn view_rect_less(&self, less: Pixels) -> Option<Rect> {
        let mut cam = self.camera?;
        let sf = self.scale_factor;
        cam.resize(cam.width, ((cam.height as f32 / sf - f32::from(less)) * sf).round().max(1.0) as u32);
        Some(cam.world_rect())
    }

    /// Bring `rect` into view: pan to it if it is out of view, keeping the
    /// zoom; zoom out to it if it doesn't fit.
    pub fn reveal(&mut self, rect: Rect, cx: &mut Context<Self>) {
        let Some(cam) = self.camera else { return };
        let view = cam.world_rect();
        let inside = rect.min[0] >= view.min[0]
            && rect.max[0] <= view.max[0]
            && rect.min[1] >= view.min[1]
            && rect.max[1] <= view.max[1];
        if inside || rect.is_empty() {
            return;
        }
        if rect.width() > view.width() * 0.9 || rect.height() > view.height() * 0.9 {
            let pad = rect.width().max(rect.height()) * 0.15;
            return self.zoom_to(
                Rect::new([rect.min[0] - pad, rect.min[1] - pad], [rect.max[0] + pad, rect.max[1] + pad]),
                cx,
            );
        }
        self.record_view();
        if let Some(cam) = &mut self.camera {
            cam.center = rect.center();
            cam.snap();
        }
        self.record_view();
        cx.notify();
    }

    /// Where a drawing point is on the canvas, in logical pixels from its
    /// top left corner.
    pub fn offset_of(&self, p: [f64; 2]) -> Option<Point<Pixels>> {
        let cam = self.camera?;
        let sf = self.scale_factor as f64;
        let (x, y) = cam.to_px(p);
        Some(point(px((x / sf) as f32), px((y / sf) as f32)))
    }

    /// The pointer position in drawing units, while over the canvas.
    pub fn cursor(&self) -> Option<[f64; 2]> {
        self.cursor
    }

    /// Zoom as a percentage of the main-content view.
    pub fn zoom_percent(&self) -> Option<f64> {
        let (cam, reference) = (self.camera?, self.reference_scale?);
        (reference > 0.0).then(|| cam.scale / self.scale_factor as f64 / reference * 100.0)
    }

    pub fn set_style(&mut self, style: CanvasStyle, cx: &mut Context<Self>) {
        self.tiles.set_style(style);
        cx.notify();
    }

    /// Show `rect` (in drawing units), recording the jump in the view history.
    pub fn zoom_to(&mut self, rect: Rect, cx: &mut Context<Self>) {
        self.show(rect, None, cx);
    }

    /// [`Self::zoom_to`]: fitted, or centred at `scale` device pixels a
    /// drawing unit.
    fn show(&mut self, rect: Rect, scale: Option<f64>, cx: &mut Context<Self>) {
        if rect.is_empty() {
            return;
        }
        self.record_view();
        match &mut self.camera {
            Some(cam) => {
                let mut shown = Camera::fit(rect, cam.width, cam.height);
                if let Some(scale) = scale {
                    shown.scale = scale;
                }
                shown.snap();
                *cam = shown;
                self.record_view();
            }
            None => {
                self.pending_fit = Some(rect);
                self.pending_view = None;
            }
        }
        cx.notify();
    }

    fn content(&self, cx: &App) -> Rect {
        self.doc.read(cx).drawing().content
    }

    fn extents(&self, cx: &App) -> Rect {
        self.doc.read(cx).drawing().bounds
    }

    /// Scale limits: from the whole drawing at 2% of the view, to one
    /// drawing unit a hundred thousand times the main-content zoom.
    fn limits(&self, cam: &Camera, cx: &App) -> (f64, f64) {
        let d = self.doc.read(cx).drawing();
        let min = Camera::fit(d.bounds, cam.width, cam.height).scale * 0.02;
        let max = Camera::fit(d.content, cam.width, cam.height).scale * 1e5;
        (min.min(cam.scale), max.max(cam.scale))
    }

    /// The current view, to remember when the drawing closes.
    pub fn saved_view(&self) -> Option<SavedView> {
        self.view().map(|v| SavedView { center: v.center, scale: v.scale })
    }

    fn view(&self) -> Option<View> {
        let cam = self.camera?;
        Some(View { center: cam.center, scale: cam.scale / self.scale_factor as f64 })
    }

    /// Add the current view to the history if it differs from the entry the
    /// history points at. Later entries (after going back) are dropped.
    fn record_view(&mut self) {
        let Some(view) = self.view() else { return };
        if self.history.get(self.history_ix) == Some(&view) {
            return;
        }
        if !self.history.is_empty() {
            self.history.truncate(self.history_ix + 1);
        }
        self.history.push(view);
        self.history_ix = self.history.len() - 1;
    }

    fn restore(&mut self, view: View) {
        if let Some(cam) = &mut self.camera {
            cam.center = view.center;
            cam.scale = view.scale * self.scale_factor as f64;
            cam.snap();
        }
    }

    pub fn zoom_in(&mut self, cx: &mut Context<Self>) {
        self.zoom_at_center(KEY_ZOOM, cx);
    }

    pub fn zoom_out(&mut self, cx: &mut Context<Self>) {
        self.zoom_at_center(1.0 / KEY_ZOOM, cx);
    }

    pub fn zoom_to_content(&mut self, cx: &mut Context<Self>) {
        let r = self.content(cx);
        self.zoom_to(r, cx);
    }

    pub fn zoom_extents(&mut self, cx: &mut Context<Self>) {
        let r = self.extents(cx);
        self.zoom_to(r, cx);
    }

    /// The view the drawing opened at: the file's own view, or its main
    /// content. It comes back whole: at 100% in the status bar whenever it
    /// fits at 100%, with more around it if the plan has grown since; else
    /// fitted, under 100%.
    pub fn zoom_to_opening(&mut self, cx: &mut Context<Self>) {
        let r = self.doc.read(cx).drawing().initial_view();
        let at_100 = match (self.camera, self.reference_scale) {
            (Some(cam), Some(reference)) => {
                let s = reference * self.scale_factor as f64;
                (r.width() * s <= cam.width as f64 && r.height() * s <= cam.height as f64).then_some(s)
            }
            _ => None,
        };
        self.show(r, at_100, cx);
    }

    /// Whether Previous view has somewhere to go: an earlier view, or the
    /// last recorded one if the view moved since.
    pub fn can_go_back(&self) -> bool {
        let moved = self.view().is_some_and(|v| self.history.get(self.history_ix) != Some(&v));
        self.history_ix > 0 || (moved && !self.history.is_empty())
    }

    pub fn can_go_forward(&self) -> bool {
        self.history_ix + 1 < self.history.len()
    }

    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        self.record_view();
        if self.history_ix > 0 {
            self.history_ix -= 1;
            self.restore(self.history[self.history_ix]);
            cx.notify();
        }
    }

    pub fn go_forward(&mut self, cx: &mut Context<Self>) {
        if self.history_ix + 1 < self.history.len() {
            self.history_ix += 1;
            self.restore(self.history[self.history_ix]);
            cx.notify();
        }
    }

    /// Zoom by `factor` at a viewport point in device pixels.
    fn zoom_at(&mut self, at: (f64, f64), factor: f64, cx: &mut Context<Self>) {
        let Some(cam) = self.camera else { return };
        let limits = self.limits(&cam, cx);
        if let Some(cam) = &mut self.camera {
            cam.zoom_at(at.0, at.1, factor, limits);
        }
        cx.notify();
    }

    fn zoom_at_center(&mut self, factor: f64, cx: &mut Context<Self>) {
        let Some(cam) = self.camera else { return };
        self.record_view();
        self.zoom_at((cam.width as f64 / 2.0, cam.height as f64 / 2.0), factor, cx);
        self.record_view();
    }

    /// Pan by a fraction of the view size.
    fn pan_fraction(&mut self, fx: f64, fy: f64, cx: &mut Context<Self>) {
        if let Some(cam) = &mut self.camera {
            let (w, h) = (cam.width as f64, cam.height as f64);
            cam.pan_px(-fx * w, -fy * h);
            cx.notify();
            self.schedule_gesture_end(cx);
        }
    }

    /// Record the view once a run of wheel or key input has stopped.
    fn schedule_gesture_end(&mut self, cx: &mut Context<Self>) {
        self.gesture_end = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(GESTURE_END).await;
            let _ = this.update(cx, |canvas, _| {
                canvas.record_view();
                canvas.gesture_end = None;
            });
        }));
    }

    /// Viewport device pixels of a window position.
    fn device_point(&self, position: Point<Pixels>, bounds: Bounds<Pixels>) -> (f64, f64) {
        let sf = self.scale_factor as f64;
        (
            (f64::from(position.x) - f64::from(bounds.origin.x)) * sf,
            (f64::from(position.y) - f64::from(bounds.origin.y)) * sf,
        )
    }

    fn on_scroll(&mut self, event: &ScrollEvent, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        let notches = match event.delta {
            ScrollDelta::Lines(d) => d.y / LINES_PER_NOTCH,
            ScrollDelta::Pixels(d) => f32::from(d.y) / PX_PER_NOTCH,
        };
        if notches == 0.0 {
            return;
        }
        if self.gesture_end.is_none() {
            self.record_view();
        }
        let at = self.device_point(event.position, bounds);
        self.zoom_at(at, WHEEL_STEP.powf(notches as f64), cx);
        self.schedule_gesture_end(cx);
    }

    fn on_pinch(&mut self, event: &PinchEvent, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        let at = self.device_point(event.position, bounds);
        self.zoom_at(at, (1.0 + event.delta as f64).max(0.1), cx);
        self.schedule_gesture_end(cx);
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        let tool = self.rooms.read(cx).tool().is_some();
        if let Some(cam) = self.camera {
            let (x, y) = self.device_point(event.position, bounds);
            let at = cam.to_world(x, y);
            let pick = self.world_px(PICK_PX);
            match event.button {
                // While a tool runs, a click places a point, or picks the
                // room to give a type.
                MouseButton::Left if tool => {
                    let shift = event.modifiers.shift;
                    self.ortho = shift;
                    let p = self.tool_point(at, cx);
                    self.rooms.update(cx, |r, cx| r.tool_click(p, shift, cx));
                    self.snap = None;
                }
                // A click picks the boundary, tag or room under the pointer,
                // or clears the pick; right-click picks before its menu, as
                // in Explorer.
                MouseButton::Left => self.rooms.update(cx, |r, cx| r.pick_at(at, pick, cx)),
                MouseButton::Right if !tool => self.rooms.update(cx, |r, cx| r.pick_at(at, pick, cx)),
                _ => {}
            }
        }
        if event.button == MouseButton::Middle {
            if event.click_count >= 2 {
                self.panning = None;
                let content = self.content(cx);
                self.zoom_to(content, cx);
            } else {
                self.record_view();
                self.panning = Some(event.position);
            }
            cx.notify();
        }
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, bounds: Bounds<Pixels>, hovered: bool, cx: &mut Context<Self>) {
        if let Some(last) = self.panning {
            let sf = self.scale_factor as f64;
            let dx = f64::from(event.position.x - last.x) * sf;
            let dy = f64::from(event.position.y - last.y) * sf;
            if let Some(cam) = &mut self.camera {
                cam.pan_px(dx, dy);
            }
            self.panning = Some(event.position);
        }
        let cursor = if hovered || self.panning.is_some() {
            self.camera.map(|cam| {
                let (x, y) = self.device_point(event.position, bounds);
                cam.to_world(x, y)
            })
        } else {
            None
        };
        let tool = self.rooms.read(cx).tool().is_some();
        let snap = match cursor {
            Some(at) if tool => self.snap_at(at, cx),
            _ => None,
        };
        let ortho = tool && event.modifiers.shift;
        if cursor != self.cursor || self.panning.is_some() || snap != self.snap || ortho != self.ortho {
            self.cursor = cursor;
            self.snap = snap;
            self.ortho = ortho;
            cx.notify();
        }
    }

    /// `px` logical pixels in drawing units at the current zoom.
    fn world_px(&self, px: f64) -> f64 {
        self.camera.map_or(0.0, |cam| px * self.scale_factor as f64 / cam.scale)
    }

    /// Where a point near `at` snaps: wall line ends, the boundaries' and
    /// the tool's own points, then onto wall lines.
    fn snap_at(&self, at: [f64; 2], cx: &App) -> Option<Snap> {
        let rooms = self.rooms.read(cx);
        // Give rooms a type picks rooms, not points.
        if let Some(Tool::Paint { .. }) = rooms.tool() {
            return None;
        }
        let walls = rooms.measured().map_or(&[][..], |m| &m.walls[..]);
        let points = crate::boundary::points(rooms.setup());
        let placed = match rooms.tool() {
            Some(Tool::Boundary(placed)) => &placed[..],
            _ => &[],
        };
        crate::boundary::snap_drawing(at, self.world_px(SNAP_PX), walls, &points, placed)
    }

    /// The point a tool click at `at` places: snapped, else held
    /// horizontal or vertical from the last point while Shift is down
    /// (object snap wins over ortho, as in AutoCAD).
    fn tool_point(&self, at: [f64; 2], cx: &App) -> [f64; 2] {
        if let Some(snap) = self.snap_at(at, cx) {
            return snap.at;
        }
        match self.rooms.read(cx).tool() {
            Some(Tool::Boundary(placed)) if self.ortho => {
                placed.last().map_or(at, |last| crate::boundary::ortho(*last, at))
            }
            _ => at,
        }
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        if event.button == MouseButton::Middle && self.panning.take().is_some() {
            self.record_view();
            cx.notify();
        }
    }

    /// Size the camera to the canvas and plan this frame's tiles.
    fn layout(&mut self, bounds: Bounds<Pixels>, scale_factor: f32, cx: &mut Context<Self>) -> Frame {
        let w = (f32::from(bounds.size.width) * scale_factor).round().max(1.0) as u32;
        let h = (f32::from(bounds.size.height) * scale_factor).round().max(1.0) as u32;
        let first = self.camera.is_none();
        if let Some(cam) = &mut self.camera {
            if scale_factor != self.scale_factor {
                cam.scale *= (scale_factor / self.scale_factor) as f64;
            }
            if (cam.width, cam.height) != (w, h) || scale_factor != self.scale_factor {
                cam.resize(w, h);
            }
        }
        self.scale_factor = scale_factor;
        if let Some(view) = self.pending_view.take() {
            let mut cam = Camera { center: view.center, scale: view.scale * scale_factor as f64, width: w, height: h };
            cam.snap();
            let bounds = self.doc.read(cx).drawing().bounds;
            // A remembered view that no longer shows any of the drawing (it
            // changed in AutoCAD) is dropped for the file's own view.
            if cam.scale.is_finite() && cam.scale > 0.0 && cam.world_rect().intersects(&bounds) {
                self.camera = Some(cam);
                self.pending_fit = None;
                self.record_view();
            }
        }
        if let Some(rect) = self.pending_fit.take() {
            let mut cam = Camera::fit(rect, w, h);
            cam.snap();
            self.camera = Some(cam);
            self.record_view();
        }
        let cam = self.camera.expect("the camera is set above");
        if first {
            // 100% is the file's opening view, also when a remembered view is shown.
            let opening = self.doc.read(cx).drawing().initial_view();
            self.reference_scale = Some(Camera::fit(opening, w, h).scale / scale_factor as f64);
            // The status bar shows the zoom, which needs the first camera.
            cx.notify();
        }
        let (sprites, complete) = self.tiles.plan(&cam);
        self.sharp = complete;
        let style = self.tiles.style();
        Frame {
            cam,
            sprites,
            evicted: self.tiles.take_evicted(),
            background: canvas_background(style),
            rooms: self.room_overlay(&cam, style, cx),
        }
    }

    /// The rooms in view and the engineer's setup, in window pixels
    /// relative to the canvas.
    fn room_overlay(&self, cam: &Camera, style: CanvasStyle, cx: &App) -> Option<RoomOverlay> {
        let rooms = self.rooms.read(cx);
        let setup = rooms.setup();
        let view = cam.world_rect();
        let sf = self.scale_factor as f64;
        let to_px = |p: &[f64; 2]| {
            let (x, y) = cam.to_px(*p);
            point(px((x / sf) as f32), px((y / sf) as f32))
        };
        let in_view = |points: &mut dyn Iterator<Item = &[f64; 2]>| {
            let mut b = Rect::EMPTY;
            points.for_each(|p| b.include(*p));
            b.intersects(&view)
        };
        let rgba = |[r, g, b, a]: [u8; 4]| {
            Hsla::from(Rgba { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a: a as f32 / 255.0 })
        };
        let [r, g, b] = style.room;
        let [gr, gg, gb, _] = style.selection_glow;

        let mut overlay = RoomOverlay {
            area: None,
            outlines: Vec::new(),
            fills: Vec::new(),
            untagged: Vec::new(),
            highlighted: Vec::new(),
            selected: None,
            checks: Vec::new(),
            boundaries: Vec::new(),
            tags: Vec::new(),
            picked: None,
            drawing: None,
            snap: None,
            line: rgba([r, g, b, 255]),
            glow: rgba(style.selection_glow),
            // A faint fill shows what the selected room's area covers.
            fill: rgba([gr, gg, gb, 38]),
            keyline: rgba(style.selection_keyline),
            check: rgba(style.room_check),
        };
        let current = rooms.check();
        overlay.checks =
            rooms.checks().iter().enumerate().map(|(i, c)| (c.at.map(|p| to_px(&p)), current == Some(i))).collect();
        if let Some(m) = rooms.measured() {
            // Where they were measured, its edges in view; those out of view
            // move to just past the canvas, so the path stays small.
            let a = m.area;
            if a.intersects(&view) {
                let pad = 8.0 * sf / cam.scale;
                let x = |v: f64| v.clamp(view.min[0] - pad, view.max[0] + pad);
                let y = |v: f64| v.clamp(view.min[1] - pad, view.max[1] + pad);
                let (x0, y0, x1, y1) = (x(a.min[0]), y(a.min[1]), x(a.max[0]), y(a.max[1]));
                overlay.area = Some([[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]].iter().map(to_px).collect());
            }
            let highlighted = rooms.item_rooms();
            // Give rooms a type: the room a click would change glows.
            let hovered = match rooms.tool() {
                Some(Tool::Paint { .. }) => self.cursor.and_then(|at| m.room_at(at)),
                _ => None,
            };
            for (i, room) in m.found.rooms.iter().enumerate() {
                if !in_view(&mut room.outline.iter().flatten()) {
                    continue;
                }
                let contours: Contours = room.outline.iter().map(|c| c.iter().map(to_px).collect()).collect();
                if rooms.selected() == Some(Row::Room(i)) {
                    let closures = m.closures_of(i).iter().map(|[a, b]| [to_px(a), to_px(b)]).collect();
                    overlay.selected = Some((contours.clone(), closures));
                }
                // A room with a type is filled in its colour at 35% (DESIGN §4.2).
                if let Some(t) = setup.type_of(room)
                    && let Some(ix) = setup.types.iter().position(|ty| ty.name == t.name)
                {
                    let [r, g, b] = style.room_type(ix);
                    overlay.fills.push((contours.clone(), rgba([r, g, b, style.room_type_fill_alpha])));
                }
                if highlighted.contains(&i) || hovered == Some(i) {
                    overlay.highlighted.push(contours.clone());
                }
                overlay.outlines.push(contours);
            }
            for space in &m.found.untagged {
                if in_view(&mut space.outline.iter()) {
                    overlay.untagged.push(space.outline.iter().map(to_px).collect());
                }
            }
        }
        for (i, b) in setup.boundaries.iter().enumerate() {
            if !in_view(&mut b.iter()) {
                continue;
            }
            let points: Vec<Point<Pixels>> = b.iter().map(to_px).collect();
            if rooms.mark() == Some(Mark::Boundary(i)) {
                overlay.picked = Some(points.clone());
            }
            overlay.boundaries.push(points);
        }
        for (i, t) in setup.tags.iter().enumerate() {
            if in_view(&mut std::iter::once(&t.at)) {
                if rooms.mark() == Some(Mark::Tag(i)) {
                    overlay.picked = Some(diamond(to_px(&t.at), TAG_PX + 2.0));
                }
                overlay.tags.push(to_px(&t.at));
            }
        }
        if let Some(Tool::Boundary(placed)) = rooms.tool() {
            let next = self.snap.map(|s| s.at).or_else(|| {
                let at = self.cursor?;
                Some(match placed.last() {
                    Some(last) if self.ortho => crate::boundary::ortho(*last, at),
                    _ => at,
                })
            });
            overlay.drawing = Some((placed.iter().map(to_px).collect(), next.map(|p| to_px(&p))));
        }
        if rooms.tool().is_some() {
            overlay.snap = self.snap.map(|s| (to_px(&s.at), s.kind));
        }
        let empty = overlay.area.is_none()
            && overlay.outlines.is_empty()
            && overlay.untagged.is_empty()
            && overlay.boundaries.is_empty()
            && overlay.tags.is_empty()
            && overlay.drawing.is_none();
        (!empty).then_some(overlay)
    }
}

/// Contours of one room, outer first, in window pixels.
type Contours = Vec<Vec<Point<Pixels>>>;

/// Half the size of a placed tag's diamond, in logical pixels.
const TAG_PX: f32 = 5.0;

/// A diamond around `at`, `half` pixels to each corner.
fn diamond(at: Point<Pixels>, half: f32) -> Vec<Point<Pixels>> {
    let h = px(half);
    vec![
        at + point(px(0.), -h),
        at + point(h, px(0.)),
        at + point(px(0.), h),
        at + point(-h, px(0.)),
        at + point(px(0.), -h),
    ]
}

/// A boundary being drawn, and where its next point would go.
type Drawn = (Vec<Point<Pixels>>, Option<Point<Pixels>>);

/// What the rooms and the engineer's setup add to a frame.
struct RoomOverlay {
    /// Where the rooms were measured (DESIGN §5.2a).
    area: Option<Vec<Point<Pixels>>>,
    outlines: Vec<Contours>,
    /// Rooms with a type, each with its type's colour.
    fills: Vec<(Contours, Hsla)>,
    /// Spaces without a tag: dotted.
    untagged: Vec<Vec<Point<Pixels>>>,
    /// The rooms of the item selected in Quantities.
    highlighted: Vec<Contours>,
    /// The selected room and the openings closed to measure it.
    selected: Option<(Contours, Vec<[Point<Pixels>; 2]>)>,
    /// The openings to check, and whether each is the one last gone to.
    checks: Vec<([Point<Pixels>; 2], bool)>,
    /// The engineer's boundaries, open or closed as drawn.
    boundaries: Vec<Vec<Point<Pixels>>>,
    /// Where the engineer placed room tags.
    tags: Vec<Point<Pixels>>,
    /// The boundary or tag picked on the plan, as a line to highlight.
    picked: Option<Vec<Point<Pixels>>>,
    /// The boundary being drawn and where its next point would go.
    drawing: Option<Drawn>,
    snap: Option<(Point<Pixels>, SnapKind)>,
    line: Hsla,
    glow: Hsla,
    fill: Hsla,
    keyline: Hsla,
    check: Hsla,
}

/// What one frame paints.
struct Frame {
    cam: Camera,
    sprites: Vec<Sprite>,
    evicted: Vec<Arc<RenderImage>>,
    background: Hsla,
    rooms: Option<RoomOverlay>,
}

/// The canvas colour is drawing data (AutoCAD's model-space background),
/// not a UI token: it must match the tiles exactly.
fn canvas_background(style: CanvasStyle) -> Hsla {
    let [r, g, b] = style.background;
    Rgba { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a: 1.0 }.into()
}

/// Window-space bounds of a sprite. Exact tiles land on whole device pixels.
fn sprite_bounds(sprite: &Sprite, cam: &Camera, canvas: Bounds<Pixels>, sf: f32) -> Bounds<Pixels> {
    let sf = sf as f64;
    let ox = (f64::from(canvas.origin.x) * sf).round();
    let oy = (f64::from(canvas.origin.y) * sf).round();
    let (x0, y0, x1, y1) = match sprite.exact {
        Some(key) => {
            let (tx, ty) = key.origin_px();
            let (cx, cy) = cam.origin_px();
            let (x, y) = (ox + (tx - cx).round(), oy + (ty - cy).round());
            (x, y, x + TILE as f64, y + TILE as f64)
        }
        None => {
            let (ax, ay) = cam.to_px([sprite.world.min[0], sprite.world.max[1]]);
            let (bx, by) = cam.to_px([sprite.world.max[0], sprite.world.min[1]]);
            (ox + ax, oy + ay, ox + bx, oy + by)
        }
    };
    Bounds {
        origin: point(px((x0 / sf) as f32), px((y0 / sf) as f32)),
        size: size(px(((x1 - x0) / sf) as f32), px(((y1 - y0) / sf) as f32)),
    }
}

impl Focusable for DrawingCanvas {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DrawingCanvas {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let paint_entity = entity.clone();
        let panning = self.panning.is_some();
        // Keyboard focus shows as a 2 px inset ring (DESIGN §11); after a
        // click it stays hidden, as :focus-visible does.
        let ring = self.focus.is_focused(window) && window.last_input_was_keyboard();
        let ring_color = cx.theme().ring;
        div()
            .id("drawing-canvas")
            .test_support()
            .key_context(CANVAS)
            .track_focus(&self.focus)
            .on_action(cx.listener(|c, _: &PanLeft, _, cx| c.pan_fraction(-0.1, 0.0, cx)))
            .on_action(cx.listener(|c, _: &PanRight, _, cx| c.pan_fraction(0.1, 0.0, cx)))
            .on_action(cx.listener(|c, _: &PanUp, _, cx| c.pan_fraction(0.0, -0.1, cx)))
            .on_action(cx.listener(|c, _: &PanDown, _, cx| c.pan_fraction(0.0, 0.1, cx)))
            .on_action(cx.listener(|c, _: &NudgeLeft, _, cx| c.pan_fraction(-0.02, 0.0, cx)))
            .on_action(cx.listener(|c, _: &NudgeRight, _, cx| c.pan_fraction(0.02, 0.0, cx)))
            .on_action(cx.listener(|c, _: &NudgeUp, _, cx| c.pan_fraction(0.0, -0.02, cx)))
            .on_action(cx.listener(|c, _: &NudgeDown, _, cx| c.pan_fraction(0.0, 0.02, cx)))
            // Tool keys pass on what they don't use (Esc then returns focus).
            .on_action(cx.listener(|c, _: &FinishBoundary, _, cx| {
                if !c.rooms.update(cx, |r, cx| r.finish_tool(cx)) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|c, _: &CloseBoundary, _, cx| {
                c.rooms.update(cx, |r, cx| r.close_boundary(cx));
            }))
            .on_action(cx.listener(|c, _: &UndoPoint, _, cx| {
                if !c.rooms.update(cx, |r, cx| r.undo_point(cx)) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|c, _: &CancelTool, _, cx| {
                c.snap = None;
                if !c.rooms.update(cx, |r, cx| r.cancel_tool(cx) || r.clear_mark(cx)) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|c, _: &DeletePicked, _, cx| {
                if c.rooms.read(cx).mark().is_some() {
                    c.rooms.update(cx, |r, cx| r.delete_mark(cx));
                } else {
                    cx.propagate();
                }
            }))
            .size_full()
            .relative()
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                        let sf = window.scale_factor();
                        let frame = entity.update(cx, |c, cx| c.layout(bounds, sf, cx));
                        (hitbox, frame)
                    },
                    move |bounds, (hitbox, frame): (Hitbox, Frame), window, _| {
                        paint(bounds, &hitbox, frame, panning, window);
                        listen(bounds, hitbox, paint_entity, window);
                    },
                )
                .size_full(),
            )
            // Drawn over the drawing, outside layout, so showing it never
            // resizes the canvas.
            .when(ring, |this| this.child(focus_ring("canvas-focus-ring", ring_color)))
    }
}

/// The canvas matches the interface theme: dark UI with AutoCAD's dark
/// model space, light UI with white (DESIGN §4.2).
pub(crate) fn canvas_style(cx: &App) -> CanvasStyle {
    if cx.theme().mode.is_dark() { CanvasStyle::DARK } else { CanvasStyle::LIGHT }
}

/// The 2 px inset keyboard-focus ring for a large region (DESIGN §11). Put it
/// last in a `relative` container: it draws over the content, outside layout,
/// and takes no clicks.
pub(crate) fn focus_ring(id: &'static str, color: Hsla) -> impl IntoElement {
    div().id(id).test_support().absolute().inset_0().border_2().border_color(color)
}

fn paint(bounds: Bounds<Pixels>, hitbox: &Hitbox, frame: Frame, panning: bool, window: &mut Window) {
    for image in frame.evicted {
        let _ = window.drop_image(image);
    }
    window.paint_quad(fill(bounds, frame.background));
    let sf = window.scale_factor();
    for sprite in &frame.sprites {
        let image_bounds = sprite_bounds(sprite, &frame.cam, bounds, sf);
        let _ = window.paint_image(bounds, image_bounds, Corners::default(), sprite.image.clone(), 0, false);
    }
    if let Some(rooms) = &frame.rooms {
        window.with_content_mask(Some(ContentMask { bounds }), |window| paint_rooms(bounds, rooms, window));
    }
    window.set_cursor_style(if panning { CursorStyle::ClosedHand } else { CursorStyle::Crosshair }, hitbox);
}

/// A path through `contours`, offset to the canvas's origin, closed.
fn room_path(
    mut builder: PathBuilder,
    origin: Point<Pixels>,
    contours: &[Vec<Point<Pixels>>],
) -> Option<gpui_kit::Path> {
    for c in contours.iter().filter(|c| c.len() >= 2) {
        builder.move_to(origin + c[0]);
        for p in &c[1..] {
            builder.line_to(origin + *p);
        }
        builder.close();
    }
    builder.build().ok()
}

/// A path along `points`, offset to the canvas's origin, left open.
fn polyline(mut builder: PathBuilder, origin: Point<Pixels>, points: &[Point<Pixels>]) -> Option<gpui_kit::Path> {
    let (first, rest) = points.split_first()?;
    builder.move_to(origin + *first);
    for p in rest {
        builder.line_to(origin + *p);
    }
    builder.build().ok()
}

/// Where the rooms were measured, as a thin dashed frame. Rooms as
/// suggestions: dashed outlines (DESIGN §8), filled in their type's
/// colour once they have one. The selected room gets a faint fill, the
/// selection glow and keyline, and the openings closed to measure it,
/// dashed in the glow colour. Then the engineer's boundaries and tags, and
/// the tool at work (DESIGN §5.2b).
fn paint_rooms(bounds: Bounds<Pixels>, rooms: &RoomOverlay, window: &mut Window) {
    let o = bounds.origin;
    if let Some(points) = &rooms.area
        && let Some(path) = polyline(PathBuilder::stroke(px(1.)).dash_array(&[px(12.), px(6.)]), o, points)
    {
        window.paint_path(path, rooms.line);
    }
    for (contours, colour) in &rooms.fills {
        if let Some(path) = room_path(PathBuilder::fill(), o, contours) {
            window.paint_path(path, *colour);
        }
    }
    for contours in &rooms.outlines {
        if let Some(path) = room_path(PathBuilder::stroke(px(1.5)).dash_array(&[px(6.), px(4.)]), o, contours) {
            window.paint_path(path, rooms.line);
        }
    }
    for outline in &rooms.untagged {
        let contours = std::slice::from_ref(outline);
        if let Some(path) = room_path(PathBuilder::stroke(px(1.)).dash_array(&[px(2.), px(3.)]), o, contours) {
            window.paint_path(path, rooms.line);
        }
    }
    for contours in &rooms.highlighted {
        if let Some(path) = room_path(PathBuilder::fill(), o, contours) {
            window.paint_path(path, rooms.fill);
        }
        if let Some(path) = room_path(PathBuilder::stroke(px(3.)), o, contours) {
            window.paint_path(path, rooms.glow);
        }
    }
    if let Some((contours, closures)) = &rooms.selected {
        if let Some(path) = room_path(PathBuilder::fill(), o, contours) {
            window.paint_path(path, rooms.fill);
        }
        if let Some(path) = room_path(PathBuilder::stroke(px(4.)), o, contours) {
            window.paint_path(path, rooms.glow);
        }
        if let Some(path) = room_path(PathBuilder::stroke(px(1.)), o, contours) {
            window.paint_path(path, rooms.keyline);
        }
        for [a, b] in closures {
            if let Some(path) = polyline(PathBuilder::stroke(px(2.)).dash_array(&[px(3.), px(3.)]), o, &[*a, *b]) {
                window.paint_path(path, rooms.glow);
            }
        }
    }
    // Each opening to check: its line, and a diamond at its middle that
    // still shows when the line is a few pixels long. The one last gone to
    // is drawn heavier.
    for ([a, b], current) in &rooms.checks {
        let width = if *current { px(3.) } else { px(2.) };
        if let Some(path) = polyline(PathBuilder::stroke(width), o, &[*a, *b]) {
            window.paint_path(path, rooms.check);
        }
        let (m, r) = (point((a.x + b.x) / 2., (a.y + b.y) / 2.), if *current { px(9.) } else { px(6.) });
        let diamond =
            [point(m.x - r, m.y), point(m.x, m.y - r), point(m.x + r, m.y), point(m.x, m.y + r), point(m.x - r, m.y)];
        if let Some(path) = polyline(PathBuilder::stroke(width), o, &diamond) {
            window.paint_path(path, rooms.check);
        }
    }
    if let Some(points) = &rooms.picked {
        if let Some(path) = polyline(PathBuilder::stroke(px(5.)), o, points) {
            window.paint_path(path, rooms.glow);
        }
        if let Some(path) = polyline(PathBuilder::stroke(px(1.)), o, points) {
            window.paint_path(path, rooms.keyline);
        }
    }
    for points in &rooms.boundaries {
        if let Some(path) = polyline(PathBuilder::stroke(px(2.)), o, points) {
            window.paint_path(path, rooms.line);
        }
        for p in points {
            let square = Bounds::new(o + *p - point(px(2.), px(2.)), size(px(4.), px(4.)));
            window.paint_quad(fill(square, rooms.line));
        }
    }
    for at in &rooms.tags {
        if let Some(path) = polyline(PathBuilder::stroke(px(1.5)), o, &diamond(*at, TAG_PX)) {
            window.paint_path(path, rooms.line);
        }
    }
    if let Some((placed, next)) = &rooms.drawing {
        if let Some(path) = polyline(PathBuilder::stroke(px(2.)), o, placed) {
            window.paint_path(path, rooms.glow);
        }
        if let (Some(last), Some(next)) = (placed.last(), next)
            && let Some(path) = polyline(PathBuilder::stroke(px(1.)).dash_array(&[px(4.), px(3.)]), o, &[*last, *next])
        {
            window.paint_path(path, rooms.glow);
        }
    }
    if let Some((at, kind)) = rooms.snap {
        // AutoCAD's markers: a square at an end, an × on a line.
        let h = px(5.);
        let marker = match kind {
            SnapKind::End => {
                vec![at + point(-h, -h), at + point(h, -h), at + point(h, h), at + point(-h, h), at + point(-h, -h)]
            }
            SnapKind::Near => vec![at + point(-h, -h), at + point(h, h), at, at + point(h, -h), at + point(-h, h)],
        };
        if let Some(path) = polyline(PathBuilder::stroke(px(3.)), o, &marker) {
            window.paint_path(path, rooms.keyline);
        }
        if let Some(path) = polyline(PathBuilder::stroke(px(1.5)), o, &marker) {
            window.paint_path(path, rooms.glow);
        }
    }
}

fn listen(bounds: Bounds<Pixels>, hitbox: Hitbox, entity: Entity<DrawingCanvas>, window: &mut Window) {
    window.on_mouse_event({
        let (entity, hitbox) = (entity.clone(), hitbox.clone());
        move |e: &ScrollEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                entity.update(cx, |c, cx| c.on_scroll(e, bounds, cx));
                cx.stop_propagation();
            }
        }
    });
    window.on_mouse_event({
        let (entity, hitbox) = (entity.clone(), hitbox.clone());
        move |e: &PinchEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                entity.update(cx, |c, cx| c.on_pinch(e, bounds, cx));
                cx.stop_propagation();
            }
        }
    });
    window.on_mouse_event({
        let (entity, hitbox) = (entity.clone(), hitbox.clone());
        move |e: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                entity.update(cx, |c, cx| c.on_mouse_down(e, bounds, window, cx));
            }
        }
    });
    window.on_mouse_event({
        let (entity, hitbox) = (entity.clone(), hitbox.clone());
        move |e: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                let hovered = hitbox.is_hovered(window);
                entity.update(cx, |c, cx| c.on_mouse_move(e, bounds, hovered, cx));
            }
        }
    });
    window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Bubble {
            entity.update(cx, |c, cx| c.on_mouse_up(e, cx));
        }
    });
}
