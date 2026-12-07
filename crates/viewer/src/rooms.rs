//! Rooms (docs/DESIGN.md §5.2a, ADR-0005): detect the rooms of the floor in
//! view, list them with their areas, show the outline each one was measured
//! by, and export them to Excel. Detection runs off the UI thread.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use etk_drawing::{Drawing, Rect};
use etk_rooms::{Found, Label, Settings};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IndexPath, Sizable as _, h_flex,
    list::{ListDelegate, ListItem, ListState},
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FontFeatures, InteractiveElement as _, IntoElement,
    ParentElement as _, Rems, SharedString, StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _,
    WeakEntity, Window, div, prelude::FluentBuilder as _,
};

use crate::canvas::DrawingCanvas;
use crate::format::number;

/// Background work shows nothing for its first 300 ms (DESIGN §7).
const REVEAL_AFTER: Duration = Duration::from_millis(300);
/// More wall lines than this in view take too long to measure (139,581 lines
/// take about 5 s); the user is asked to zoom in to one floor.
pub(crate) const MAX_LINES: usize = 150_000;

/// Column widths of the rooms table, shared by its header and rows.
pub(crate) const NUMBER_W: Rems = Rems(7.0);
pub(crate) const AREA_W: Rems = Rems(7.0);
pub(crate) const PERIMETER_W: Rems = Rems(7.0);
pub(crate) const ICON_W: Rems = Rems(1.25);

/// Tabular figures, so decimal points line up (DESIGN §4.4).
pub(crate) fn tnum() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

/// What a detection found.
pub(crate) enum Outcome {
    Measured(Measured),
    /// Too many wall lines in view.
    TooMuch(usize),
    /// Detection stopped with this reason.
    Failed(String),
}

pub(crate) struct Measured {
    pub found: Found,
    /// The tags in view; rooms and open tags point into it.
    pub labels: Vec<Label>,
    /// Wall lines in view.
    pub lines: usize,
    pub unit_m: f64,
    /// The unit was guessed from the room tags, not chosen.
    pub guessed: bool,
}

/// A row of the rooms table: a measured room, then the tags that are not
/// inside a closed outline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    Room(usize),
    OpenTag(usize),
}

impl Measured {
    pub fn rows(&self) -> usize {
        self.found.rooms.len() + self.found.open_tags.len()
    }

    pub fn row(&self, i: usize) -> Option<Row> {
        let rooms = self.found.rooms.len();
        if i < rooms {
            Some(Row::Room(i))
        } else {
            (i - rooms < self.found.open_tags.len()).then(|| Row::OpenTag(i - rooms))
        }
    }

    pub fn index(&self, row: Row) -> usize {
        match row {
            Row::Room(i) => i,
            Row::OpenTag(i) => self.found.rooms.len() + i,
        }
    }

    /// What a row covers in the drawing: the room's outline, or the tag's
    /// position as a square a few tags tall.
    pub fn bounds(&self, row: Row) -> Rect {
        let mut r = Rect::EMPTY;
        match row {
            Row::Room(i) => {
                for p in self.found.rooms[i].outline.iter().flatten() {
                    r.include(*p);
                }
            }
            Row::OpenTag(i) => {
                let l = &self.labels[self.found.open_tags[i]];
                let h = l.height.max(f64::MIN_POSITIVE) * 4.0;
                r = Rect::new([l.at[0] - h, l.at[1] - h], [l.at[0] + h, l.at[1] + h]);
            }
        }
        r
    }

    /// The room at a point of the drawing. Rooms don't overlap: one inside
    /// another is a hole in it.
    pub fn room_at(&self, p: [f64; 2]) -> Option<usize> {
        self.found.rooms.iter().position(|r| {
            r.outline.first().is_some_and(|outer| etk_rooms::contains(outer, p))
                && !r.outline[1..].iter().any(|hole| etk_rooms::contains(hole, p))
        })
    }

    /// The openings closed to measure room `i`: those touching its outline.
    pub fn closures_of(&self, i: usize) -> Vec<[[f64; 2]; 2]> {
        let b = self.bounds(Row::Room(i));
        let pad = 0.05 / self.unit_m;
        let near = |p: [f64; 2]| {
            p[0] >= b.min[0] - pad && p[0] <= b.max[0] + pad && p[1] >= b.min[1] - pad && p[1] <= b.max[1] + pad
        };
        self.found.closures.iter().filter(|[a, c]| near(*a) && near(*c)).copied().collect()
    }
}

/// Metres per unit of a DWG `INSUNITS` code, for the units rooms come in.
fn insunits_m(code: i16) -> Option<f64> {
    match code {
        4 => Some(0.001),
        5 => Some(0.01),
        6 => Some(1.0),
        _ => None,
    }
}

/// Find the rooms of `d` inside `area`, in `unit_m` metres per drawing unit
/// or a unit guessed from the room tags.
pub(crate) fn detect(d: &Drawing, area: Rect, unit_m: Option<f64>) -> Outcome {
    let run = || {
        let plan = etk_rooms::plan(d, area);
        if plan.lines.len() > MAX_LINES {
            return Outcome::TooMuch(plan.lines.len());
        }
        let (unit_m, found, guessed) = match unit_m {
            Some(u) => (u, etk_rooms::find(&plan, &Settings::new(u)), false),
            None => match etk_rooms::guess_unit(&plan) {
                Some((u, found)) => (u, found, true),
                // Nothing looks like a room in any unit: say what was found
                // in the drawing's own unit.
                None => {
                    let u = insunits_m(d.units).unwrap_or(0.001);
                    (u, etk_rooms::find(&plan, &Settings::new(u)), true)
                }
            },
        };
        Outcome::Measured(Measured { found, lines: plan.lines.len(), labels: plan.labels, unit_m, guessed })
    };
    // A geometry library panic on an odd drawing ends as a message, not a crash.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_or_else(|panic| {
        let why = panic
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "an internal error".into());
        Outcome::Failed(why)
    })
}

/// "1 unit = 1 m".
pub(crate) fn unit_label(unit_m: f64) -> &'static str {
    if unit_m >= 0.5 {
        "1 unit = 1 m"
    } else if unit_m >= 0.005 {
        "1 unit = 1 cm"
    } else {
        "1 unit = 1 mm"
    }
}

/// Where an export goes by default: "<drawing> rooms.xlsx" beside the drawing.
pub(crate) fn export_name(drawing: &Path) -> (PathBuf, String) {
    let stem = drawing.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Drawing".into());
    let dir = drawing.parent().filter(|d| d.is_dir()).map(Path::to_path_buf);
    let dir = dir.or_else(dirs::document_dir).or_else(dirs::home_dir).unwrap_or_default();
    (dir, format!("{stem} rooms.xlsx"))
}

/// A click on the plan: the row of the room there, for the table to select
/// and scroll to, or `None` to clear it.
pub(crate) struct Picked(pub Option<usize>);

struct Running {
    /// Past `REVEAL_AFTER`: the status bar says so.
    shown: bool,
    _task: Task<()>,
    _reveal: Task<()>,
}

/// The rooms of the open drawing: the last detection, the selected row and
/// the unit to measure in.
pub struct Rooms {
    outcome: Option<Arc<Outcome>>,
    selected: Option<Row>,
    /// Metres per drawing unit chosen by the user; `None` guesses.
    unit: Option<f64>,
    /// Where the last detection looked, to detect again in another unit.
    area: Option<Rect>,
    running: Option<Running>,
}

impl EventEmitter<Picked> for Rooms {}

impl Rooms {
    pub fn new() -> Self {
        Self { outcome: None, selected: None, unit: None, area: None, running: None }
    }

    pub(crate) fn outcome(&self) -> Option<&Arc<Outcome>> {
        self.outcome.as_ref()
    }

    pub(crate) fn measured(&self) -> Option<&Measured> {
        match self.outcome.as_deref() {
            Some(Outcome::Measured(m)) => Some(m),
            _ => None,
        }
    }

    pub(crate) fn selected(&self) -> Option<Row> {
        self.selected
    }

    pub(crate) fn unit(&self) -> Option<f64> {
        self.unit
    }

    pub(crate) fn area(&self) -> Option<Rect> {
        self.area
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Running long enough to show in the status bar.
    pub(crate) fn shows_progress(&self) -> bool {
        self.running.as_ref().is_some_and(|r| r.shown)
    }

    pub fn has_rooms(&self) -> bool {
        self.measured().is_some_and(|m| !m.found.rooms.is_empty())
    }

    /// Detect the rooms of `drawing` inside `area`. A newer detection
    /// replaces a running one; its result is dropped.
    pub(crate) fn detect(&mut self, drawing: Arc<Drawing>, area: Rect, cx: &mut Context<Self>) {
        let unit = self.unit;
        self.area = Some(area);
        let task = cx.spawn(async move |this, cx| {
            let outcome = cx.background_spawn(async move { detect(&drawing, area, unit) }).await;
            let _ = this.update(cx, |rooms, cx| {
                rooms.running = None;
                rooms.outcome = Some(Arc::new(outcome));
                rooms.selected = None;
                cx.notify();
            });
        });
        let reveal = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REVEAL_AFTER).await;
            let _ = this.update(cx, |rooms, cx| {
                if let Some(r) = &mut rooms.running {
                    r.shown = true;
                    cx.notify();
                }
            });
        });
        self.running = Some(Running { shown: false, _task: task, _reveal: reveal });
        cx.notify();
    }

    /// Stop a running detection; the last result stays.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.running.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn set_unit(&mut self, unit: Option<f64>, cx: &mut Context<Self>) {
        self.unit = unit;
        cx.notify();
    }

    pub(crate) fn select(&mut self, row: Option<Row>, cx: &mut Context<Self>) {
        if self.selected != row {
            self.selected = row;
            cx.notify();
        }
    }

    /// A click on the plan at `p`: select the room there, or nothing.
    pub(crate) fn pick_at(&mut self, p: [f64; 2], cx: &mut Context<Self>) {
        let Some(m) = self.measured() else { return };
        let row = m.room_at(p).map(Row::Room);
        let index = row.map(|r| m.index(r));
        self.select(row, cx);
        cx.emit(Picked(index));
    }
}

impl Default for Rooms {
    fn default() -> Self {
        Self::new()
    }
}

/// Two clicks on one row this close together are a double-click (Windows' default).
const DOUBLE_CLICK: Duration = Duration::from_millis(500);

/// The rooms table: one row per room, then the tags not measured.
pub(crate) struct RoomList {
    rooms: Entity<Rooms>,
    canvas: WeakEntity<DrawingCanvas>,
    /// The last row clicked and when: the List reports a click like Enter.
    last_click: Option<(Row, Instant)>,
}

impl RoomList {
    pub fn new(rooms: Entity<Rooms>, canvas: &Entity<DrawingCanvas>) -> Self {
        Self { rooms, canvas: canvas.downgrade(), last_click: None }
    }
}

impl ListDelegate for RoomList {
    type Item = ListItem;

    fn items_count(&self, _: usize, cx: &App) -> usize {
        self.rooms.read(cx).measured().map_or(0, Measured::rows)
    }

    fn render_item(&mut self, ix: IndexPath, _: &mut Window, cx: &mut Context<ListState<Self>>) -> Option<ListItem> {
        let rooms = self.rooms.read(cx);
        let m = rooms.measured()?;
        let row = m.row(ix.row)?;
        let selected = rooms.selected() == Some(row);
        let theme = cx.theme();
        let (muted, warning) = (theme.muted_foreground, theme.warning);
        let (number, name, area, perimeter, label): (SharedString, SharedString, String, String, String) = match row {
            Row::Room(i) => {
                let r = &m.found.rooms[i];
                let area = number(r.area_m2, 2);
                let who =
                    [r.number.as_str(), r.name.as_str()].iter().filter(|t| !t.is_empty()).copied().collect::<Vec<_>>();
                let label = format!("{}: {area} m²", who.join(" "));
                (r.number.clone().into(), r.name.clone().into(), area, number(r.perimeter_m, 2), label)
            }
            Row::OpenTag(i) => {
                let text = m.labels[m.found.open_tags[i]].text.trim().to_string();
                let is_number = etk_rooms::is_room_number(&text);
                let label = format!("{text}: not measured, no closed outline around its tag");
                let (number, name) = if is_number { (text, String::new()) } else { (String::new(), text) };
                (number.into(), name.into(), "—".into(), "—".into(), label)
            }
        };
        let open = matches!(row, Row::OpenTag(_));
        Some(
            ListItem::new(("room", ix.row)).selected(selected).h_7().py_0().px_3().child(
                h_flex()
                    .id(("room-row", ix.row))
                    .test_support()
                    .aria_label(label)
                    .w_full()
                    .gap_2()
                    .child(
                        div().w(ICON_W).flex_none().when(open, |this| {
                            this.child(Icon::new(Lucide::TriangleAlert).small().text_color(warning))
                        }),
                    )
                    .child(div().w(NUMBER_W).flex_none().truncate().child(number))
                    .child(div().flex_1().min_w_0().truncate().when(open, |this| this.text_color(muted)).child(name))
                    .child(div().w(AREA_W).flex_none().text_right().font_features(tnum()).child(area))
                    .child(div().w(PERIMETER_W).flex_none().text_right().font_features(tnum()).child(perimeter)),
            ),
        )
    }

    fn set_selected_index(&mut self, ix: Option<IndexPath>, _: &mut Window, cx: &mut Context<ListState<Self>>) {
        let (row, bounds) = {
            let m = self.rooms.read(cx).measured();
            let row = ix.and_then(|ix| m.and_then(|m| m.row(ix.row)));
            (row, row.and_then(|r| m.map(|m| m.bounds(r))))
        };
        self.rooms.update(cx, |r, cx| r.select(row, cx));
        // The plan follows the table: the room comes into view.
        if let (Some(b), Some(canvas)) = (bounds, self.canvas.upgrade()) {
            canvas.update(cx, |c, cx| c.reveal(b, cx));
        }
        cx.notify();
    }

    /// Enter or double-click: zoom to the room. A single click only selects
    /// it (DESIGN §8); the List reports clicks here too.
    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let (row, bounds) = {
            let rooms = self.rooms.read(cx);
            let row = rooms.selected();
            (row, row.zip(rooms.measured()).map(|(row, m)| m.bounds(row)))
        };
        if !window.last_input_was_keyboard() {
            let now = Instant::now();
            let double =
                matches!((self.last_click, row), (Some((r, t)), Some(row)) if r == row && now - t < DOUBLE_CLICK);
            self.last_click = if double { None } else { row.map(|r| (r, now)) };
            if !double {
                return;
            }
        }
        if let (Some(b), Some(canvas)) = (bounds, self.canvas.upgrade()) {
            let pad = b.width().max(b.height()) * 0.15;
            let framed = Rect::new([b.min[0] - pad, b.min[1] - pad], [b.max[0] + pad, b.max[1] + pad]);
            canvas.update(cx, |c, cx| c.zoom_to(framed, cx));
        }
    }

    fn render_empty(&mut self, _: &mut Window, _: &mut Context<ListState<Self>>) -> impl IntoElement {
        // The panel explains an empty result above the list.
        div()
    }
}

/// The rooms of a drawing made in code, for tests: the unit, the room
/// numbers and their areas.
pub(crate) fn summary(m: &Measured) -> (f64, Vec<(String, f64)>) {
    (m.unit_m, m.found.rooms.iter().map(|r| (r.number.clone(), r.area_m2)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walls_and_tags() -> Drawing {
        // Two rooms side by side in millimetres, 4 × 3 m and 6 × 3 m, and a
        // tag outside both.
        Drawing::from_polylines(
            &[("A-WALL", [255, 255, 255]), ("A-AREA-IDEN", [255, 255, 255])],
            &[
                (0, vec![[0.0, 0.0], [10_000.0, 0.0], [10_000.0, 3_000.0], [0.0, 3_000.0], [0.0, 0.0]]),
                (0, vec![[4_000.0, 0.0], [4_000.0, 3_000.0]]),
            ],
        )
        .with_labels(&[
            (1, "G-1", [2_000.0, 1_500.0], 300.0),
            (1, "G-2", [7_000.0, 1_500.0], 300.0),
            (1, "مستودع", [12_000.0, 1_500.0], 300.0),
        ])
    }

    #[test]
    fn detection_measures_rooms_in_a_guessed_unit_and_keeps_open_tags() {
        let d = walls_and_tags();
        let Outcome::Measured(m) = detect(&d, Rect::new([-1_000.0, -1_000.0], [13_000.0, 4_000.0]), None) else {
            panic!("measured");
        };
        assert_eq!(m.unit_m, 0.001);
        assert!(m.guessed);
        let (_, rooms) = summary(&m);
        assert_eq!(rooms.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["G-2", "G-1"]);
        assert!((rooms[0].1 - 18.0).abs() < 0.01 && (rooms[1].1 - 12.0).abs() < 0.01, "{rooms:?}");
        assert_eq!(m.rows(), 3);
        assert_eq!(m.row(2), Some(Row::OpenTag(0)));
        assert_eq!(m.index(Row::OpenTag(0)), 2);
        assert_eq!(m.row(3), None);
        // A point picks the room around it.
        assert_eq!(m.room_at([1_000.0, 1_000.0]), Some(1));
        assert_eq!(m.room_at([20_000.0, 1_000.0]), None);
        let b = m.bounds(Row::OpenTag(0));
        assert!(b.min[0] < 12_000.0 && b.max[0] > 12_000.0 && b.min[1] < 1_500.0 && b.max[1] > 1_500.0);
    }

    #[test]
    fn a_click_in_a_room_inside_another_picks_the_inner_one() {
        // A 20 × 10 m hall with a 4 × 3 m store inside, in metres.
        let d = Drawing::from_polylines(
            &[("A-WALL", [255, 255, 255]), ("A-AREA-IDEN", [255, 255, 255])],
            &[
                (0, vec![[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 10.0], [0.0, 0.0]]),
                (0, vec![[8.0, 3.0], [12.0, 3.0], [12.0, 6.0], [8.0, 6.0], [8.0, 3.0]]),
            ],
        )
        .with_labels(&[(1, "G-1", [3.0, 8.0], 0.3), (1, "G-2", [10.0, 4.5], 0.3)]);
        let Outcome::Measured(m) = detect(&d, Rect::new([-1.0, -1.0], [21.0, 11.0]), Some(1.0)) else {
            panic!("measured");
        };
        let (_, rooms) = summary(&m);
        assert_eq!(rooms.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["G-1", "G-2"]);
        assert_eq!(m.room_at([10.0, 4.0]), Some(1), "the store");
        assert_eq!(m.room_at([3.0, 3.0]), Some(0), "the hall around it");
    }

    #[test]
    fn a_chosen_unit_is_used_as_is() {
        let d = walls_and_tags();
        let Outcome::Measured(m) = detect(&d, Rect::new([-1_000.0, -1_000.0], [13_000.0, 4_000.0]), Some(0.01)) else {
            panic!("measured");
        };
        assert!(!m.guessed);
        assert!((m.found.rooms[0].area_m2 - 1_800.0).abs() < 1.0);
    }

    #[test]
    fn units_and_file_names_read_plainly() {
        assert_eq!(unit_label(1.0), "1 unit = 1 m");
        assert_eq!(unit_label(0.01), "1 unit = 1 cm");
        assert_eq!(unit_label(0.001), "1 unit = 1 mm");
        let (_, name) = export_name(Path::new("/nowhere/A102 plan.dwg"));
        assert_eq!(name, "A102 plan rooms.xlsx");
    }
}
