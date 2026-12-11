//! Rooms (docs/DESIGN.md §5.2a, §5.2b; ADR-0005, ADR-0006): detect the rooms
//! of the floor in view, list them with their areas, show the outline each
//! one was measured by, and export them to Excel. Detection runs off the UI
//! thread.
//!
//! The engineer's setup lives here too: boundaries and tags drawn on the
//! plan, room types with their finishes, and each room's type. Every change
//! to it is one undo step; the quantities follow from it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use etk_drawing::{Drawing, Rect};
use etk_rooms::boq::{Finish, Measure, RoomKey, RoomType, Setup, TakeOff, default_height, measure_for, take_off};
use etk_rooms::items::{BillRow, UnitKind, item_key, pick_text};
use etk_rooms::repeats::{Repeat, repeated_numbers, repeats_text};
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
use crate::document::Latest;
use crate::format::number;

/// Background work shows nothing for its first 300 ms (DESIGN §7).
const REVEAL_AFTER: Duration = Duration::from_millis(300);
/// More wall lines than this in view take too long to measure (a whole D01
/// sheet, 142,635 lines, takes about 17 s); the user is asked to zoom in to
/// one floor.
pub(crate) const MAX_LINES: usize = 150_000;

/// Column widths of the rooms table, shared by its header and rows.
pub(crate) const NUMBER_W: Rems = Rems(7.0);
pub(crate) const AREA_W: Rems = Rems(7.0);
pub(crate) const PERIMETER_W: Rems = Rems(7.0);
pub(crate) const TYPE_W: Rems = Rems(10.0);
pub(crate) const WALLS_W: Rems = Rems(6.0);
pub(crate) const ICON_W: Rems = Rems(1.25);

/// Tabular figures, so decimal points line up (DESIGN §4.4).
pub(crate) fn tnum() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

/// What a detection found.
pub(crate) enum Outcome {
    Measured(Box<Measured>),
    /// Too many wall lines in view.
    TooMuch(usize),
    /// Detection stopped with this reason.
    Failed(String),
}

pub(crate) struct Measured {
    pub found: Found,
    /// The tags in view and those the engineer placed; rooms and open tags
    /// point into it.
    pub labels: Vec<Label>,
    /// Wall lines in view.
    pub lines: usize,
    /// The wall lines themselves, for boundaries to snap to.
    pub walls: Vec<[[f64; 2]; 2]>,
    pub unit_m: f64,
    /// How far across the view measured is, in metres in the unit measured.
    pub span_m: f64,
    /// The unit was guessed from the room tags, not chosen.
    pub guessed: bool,
    /// Room numbers found more than once: another copy of the floor in view.
    pub repeated: Vec<Repeat>,
    /// Where the rooms were measured: what was in view.
    pub area: Rect,
    /// Where the room tags were read from.
    pub names: NamesFrom,
}

/// Where a detection read the room tags from (DESIGN §5.2e): the names
/// layer, by layer name.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum NamesFrom {
    /// Layers named like AREA or ROOM, the most tags first.
    Named(Vec<String>),
    /// The layer with the most room names inside closed spaces.
    Guessed(String),
    /// The layer the engineer chose.
    Chosen(String),
    /// The layer the engineer chose isn't in this drawing.
    Missing(String),
    /// No layer has room names.
    NotFound,
}

/// The part of a layer name to show: an xref's layer without the xref's
/// file name ("A-ANNOTATION-IDEN" for "005-X-MU-FIRST FLOOR PLAN$0$A-ANNOTATION-IDEN").
pub(crate) fn short_layer(name: &str) -> &str {
    etk_rooms::own_layer_name(name)
}

/// One line of the Room names menu (DESIGN §5.2e), in the Rooms header and
/// in Rooms > Room names alike.
#[derive(Clone, Debug, PartialEq)]
pub struct NamesItem {
    pub label: String,
    /// The layer to read room names from; `None` finds it.
    pub layer: Option<String>,
    pub checked: bool,
    /// A line that says something rather than does something.
    pub disabled: bool,
}

/// What Rooms > Room names lists for the open drawing (DESIGN §5.2e): the
/// workspace keeps it up to date, and the app builds its menus from it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoomNamesMenu {
    /// The layer chosen in the room setup.
    pub chosen: Option<String>,
    /// The layers with room names in the last view ([`names_items`]).
    pub layers: Option<Vec<(String, usize)>>,
    /// They are being found.
    pub finding: bool,
}

impl gpui_kit::Global for RoomNamesMenu {}

/// Most layers the Room names menu lists.
const MAX_NAME_LAYERS: usize = 8;

/// The Room names menu: "Find automatically", then the layers with room
/// names in the last view, the most first (`layers`; `None` before any
/// detection or while `finding` them), with the chosen one checked. A chosen
/// layer that isn't among them is listed too, so the menu shows what is in
/// use. The second list follows a separator.
pub fn names_items(
    chosen: Option<&str>,
    layers: Option<&[(String, usize)]>,
    finding: bool,
) -> (NamesItem, Vec<NamesItem>) {
    let auto =
        NamesItem { label: "Find automatically".into(), layer: None, checked: chosen.is_none(), disabled: false };
    let note = |label: &str| NamesItem { label: label.into(), layer: None, checked: false, disabled: true };
    let mut listed: Vec<(&str, Option<usize>)> =
        layers.unwrap_or_default().iter().take(MAX_NAME_LAYERS).map(|(l, n)| (l.as_str(), Some(*n))).collect();
    if let Some(c) = chosen.filter(|c| !listed.iter().any(|(l, _)| l == c)) {
        listed.push((c, None));
    }
    // An xref's layers show without the xref, unless two would look alike.
    let label = |name: &str| {
        let own = short_layer(name);
        let alike = listed.iter().filter(|(l, _)| short_layer(l) == own).count() > 1;
        crate::format::ltr(if alike { name } else { own })
    };
    let mut items: Vec<NamesItem> = listed
        .iter()
        .map(|&(name, n)| NamesItem {
            label: match n {
                Some(n) => format!("{} ({})", label(name), crate::format::plural(n, "room name", "room names")),
                None => label(name).to_string(),
            },
            layer: Some(name.to_string()),
            checked: chosen == Some(name),
            disabled: false,
        })
        .collect();
    match layers {
        None if finding => items.push(note("Finding the layers with room names…")),
        None => items.push(note("Detect rooms to list the layers with room names")),
        Some([]) => items.push(note("No room names inside closed spaces in view")),
        Some(_) => {}
    }
    (auto, items)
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

    /// Detection stopped at wall lines packed together (ADR-0005), and no
    /// outline the engineer drew closed a space: nothing in view was
    /// measured, so its tags aren't "not measured" for want of a closed
    /// outline. Outlined spaces, named or not, show as usual.
    pub fn stopped_crowded(&self) -> bool {
        self.found.crowded && self.found.rooms.is_empty() && self.found.untagged.is_empty()
    }

    /// No room fits in the view in the unit measured: it is less than 1 m
    /// across in it. The unit is wrong (a plan drawn in metres read as
    /// millimetres) or the view far too close; [`detect`] dropped what it
    /// measured. A unit that small also packs a floor's walls like hatching.
    pub fn tiny_in_unit(&self) -> bool {
        self.span_m < 1.0
    }

    /// The Rooms tab lists rows, not a note (render_rooms).
    pub fn shows_rows(&self) -> bool {
        self.rows() > 0 && !self.stopped_crowded()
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

    /// What a set of rooms covers in the drawing.
    pub fn bounds_of(&self, rooms: impl IntoIterator<Item = usize>) -> Rect {
        let mut r = Rect::EMPTY;
        for i in rooms {
            for p in self.found.rooms[i].outline.iter().flatten() {
                r.include(*p);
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

/// Find the rooms of `d` inside `area`, in `unit_m` metres per drawing unit
/// or a unit guessed from the room tags, with the engineer's boundaries and
/// tags (`setup`) added. A guessed unit is guessed from the drawing's own
/// tags; the setup is added in it.
pub(crate) fn detect(d: &Drawing, area: Rect, unit_m: Option<f64>, setup: &Setup) -> Outcome {
    let run = || {
        let chosen = setup.names_layer.as_deref();
        let (plan, names) = etk_rooms::plan_named(d, area, chosen, MAX_LINES);
        // The drawing's own tags; the engineer's come after them.
        let drawn = plan.labels.len();
        if plan.lines.len() > MAX_LINES {
            return Outcome::TooMuch(plan.lines.len());
        }
        let (unit_m, guessed, found) = match unit_m {
            Some(u) => (u, false, None),
            None => match etk_rooms::guess_unit(&plan) {
                Some((u, found)) => (u, true, Some(found)),
                // Nothing looks like a room in any unit: say what was found
                // in the drawing's own unit.
                None => (etk_rooms::insunits_m(d.units).unwrap_or(0.001), true, None),
            },
        };
        let (plan, mut found) = match found {
            Some(found) if !setup.changes_plan() => (plan, found),
            _ => {
                let plan = if setup.changes_plan() { setup.apply(&plan, unit_m, area) } else { plan };
                let found = etk_rooms::find(&plan, &Settings::new(unit_m));
                (plan, found)
            }
        };
        // Titles and notes beside the plan aren't rooms to list.
        found.open_tags = etk_rooms::open_to_list(&found.open_tags, &plan, drawn, &names, d);
        let layer = |l: usize| d.layers[l].name.clone();
        let names = match names {
            etk_rooms::Names::Named(ls) => NamesFrom::Named(ls.into_iter().map(layer).collect()),
            etk_rooms::Names::Guessed(l) => NamesFrom::Guessed(layer(l)),
            etk_rooms::Names::Chosen(Some(l)) => NamesFrom::Chosen(layer(l)),
            etk_rooms::Names::Chosen(None) => NamesFrom::Missing(chosen.unwrap_or_default().to_string()),
            etk_rooms::Names::NotFound => NamesFrom::NotFound,
        };
        let span_m = if area.is_empty() { f64::INFINITY } else { area.width().max(area.height()) * unit_m };
        // No room fits in a view less than 1 m across in this unit: what was
        // measured in it is dropped, so nothing is drawn, listed, counted or
        // exported until the unit is chosen (DESIGN §5.2a).
        if span_m < 1.0 {
            found = Found { crowded: found.crowded, ..Found::default() };
        }
        Outcome::Measured(Box::new(Measured {
            repeated: repeated_numbers(&found, &plan.labels, &setup.tags),
            found,
            span_m,
            lines: plan.lines.len(),
            walls: plan.lines,
            labels: plan.labels,
            unit_m,
            guessed,
            names,
            area,
        }))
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

/// Where an export goes by default, beside the drawing: "<drawing>
/// quantities.xlsx" for a bill of quantities, else "<drawing> rooms.xlsx".
pub(crate) fn export_name(drawing: &Path, quantities: bool) -> (PathBuf, String) {
    beside(drawing, if quantities { "quantities.xlsx" } else { "rooms.xlsx" })
}

/// A file about the drawing, by default in its folder as "<drawing>
/// <what>"; in Documents when its folder is gone.
pub(crate) fn beside(drawing: &Path, what: &str) -> (PathBuf, String) {
    let stem = drawing.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Drawing".into());
    let dir = drawing.parent().filter(|d| d.is_dir()).map(Path::to_path_buf);
    let dir = dir.or_else(dirs::document_dir).or_else(dirs::home_dir).unwrap_or_default();
    (dir, format!("{stem} {what}"))
}

/// A click on the plan: the row of the room there, for the table to select
/// and scroll to, or `None` to clear it.
pub(crate) struct Picked(pub Option<usize>);

/// The setup changed and is to be saved. `replan`: its boundaries, tags or
/// names layer did, so the rooms are to be found again.
pub(crate) struct SetupChanged {
    pub replan: bool,
}

/// The engineer clicked where a room tag goes: ask for its number and name.
pub(crate) struct TagAt(pub [f64; 2]);

/// A tool running on the plan (DESIGN §5.2b, §5.2d).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Tool {
    /// Draw boundary: the points placed so far.
    Boundary(Vec<[f64; 2]>),
    /// Add room tag: waiting for the click.
    Tag,
    /// Give rooms a type: each room clicked takes the type named `name`.
    Paint { name: String, last: Option<Painted> },
}

/// What the last click of Give rooms a type did, for the status bar.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Painted {
    /// These rooms took the type.
    Given(Typed),
    /// These rooms lost it (Shift+click).
    TakenOff(Typed),
    /// Shift+click on rooms that don't have the type.
    NotThisType(Typed),
    /// The room has neither number nor name, so it can't take a type.
    NoKey,
}

/// The rooms one type choice reaches: the room with a number, or every room
/// with a name and no number ([`RoomKey`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Typed {
    /// The number, or the name as the first such room has it.
    pub name: String,
    /// How many measured rooms it reaches.
    pub count: usize,
    pub by_name: bool,
}

impl Typed {
    /// "G-12", "Bath", or "3 rooms named Bath".
    pub(crate) fn who(&self) -> String {
        if self.count > 1 { format!("{} rooms named {}", self.count, self.name) } else { self.name.clone() }
    }

    /// "is" or "are", "has" or "have" and so on: the plural form or not.
    pub(crate) fn many(&self) -> bool {
        self.count > 1
    }

    /// The Room type menu's first line for a room typed by name.
    pub(crate) fn reach(&self) -> Option<String> {
        self.by_name.then(|| match self.count {
            0 | 1 => format!("Applies to every room named {}", self.name),
            n => format!("Applies to {n} rooms named {}", self.name),
        })
    }
}

/// Something of the setup picked on the plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    Boundary(usize),
    Tag(usize),
}

/// A field of the room type editor. Typing into one field is one undo step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    TypeName(usize),
    Item(usize, usize),
    Height(usize, usize),
    /// A run of Give rooms a type, as one AutoCAD command is one step.
    Paint,
}

struct Running {
    /// Past `REVEAL_AFTER`: the status bar says so.
    shown: bool,
    _task: Task<()>,
    _reveal: Task<()>,
}

/// The rooms of the open drawing: the last detection, the selected row and
/// the unit to measure in; the engineer's setup and what it counts.
pub struct Rooms {
    outcome: Option<Arc<Outcome>>,
    selected: Option<Row>,
    /// Metres per drawing unit chosen by the user; `None` guesses.
    unit: Option<f64>,
    /// Where the last detection looked, to detect again in another unit.
    area: Option<Rect>,
    running: Option<Running>,
    setup: Setup,
    /// Earlier setups, each with its step number, the latest last.
    undo: Vec<(u64, Setup)>,
    /// Each also with the latest change when it was undone.
    redo: Vec<(u64, u64, Setup)>,
    /// Shared with the drawing's layer history (DrawingDoc).
    latest: Latest,
    /// The field being typed into, whose first change made the last undo step.
    typing: Option<Field>,
    tool: Option<Tool>,
    mark: Option<Mark>,
    /// The quantities of the measured rooms.
    takeoff: TakeOff,
    /// The item selected in the Quantities tab.
    item: Option<usize>,
    /// The room type selected in Room types.
    type_ix: Option<usize>,
    /// The layers with room names in the last view, the most first, by
    /// name; `None` while they are being found or before any detection.
    name_layers: Option<Vec<(String, usize)>>,
    /// Finding them, after the rooms show.
    listing: Option<Task<()>>,
    /// Where and in what unit (`None`: guessed) they were last found: they
    /// don't change with the room setup, so they are found again only for
    /// a new view or unit.
    listed_for: Option<(Rect, Option<f64>)>,
}

impl EventEmitter<Picked> for Rooms {}
impl EventEmitter<SetupChanged> for Rooms {}
impl EventEmitter<TagAt> for Rooms {}

impl Rooms {
    pub(crate) fn new(setup: Setup, latest: Latest) -> Self {
        Self {
            outcome: None,
            selected: None,
            unit: None,
            area: None,
            running: None,
            setup,
            undo: Vec::new(),
            redo: Vec::new(),
            latest,
            typing: None,
            tool: None,
            mark: None,
            takeoff: TakeOff::default(),
            item: None,
            type_ix: None,
            name_layers: None,
            listing: None,
            listed_for: None,
        }
    }

    /// The layers with room names in the last view (DESIGN §5.2e).
    pub(crate) fn name_layers(&self) -> Option<&[(String, usize)]> {
        self.name_layers.as_deref()
    }

    /// The layers with room names are being found.
    pub(crate) fn finding_name_layers(&self) -> bool {
        self.listing.is_some()
    }

    /// Read room names from `layer`, or find them (`None`): one undo step,
    /// and the rooms are detected again where they last were.
    pub(crate) fn set_names_layer(&mut self, layer: Option<String>, cx: &mut Context<Self>) {
        self.change(None, cx, |s| s.names_layer = layer);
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

    pub fn setup(&self) -> &Setup {
        &self.setup
    }

    pub(crate) fn takeoff(&self) -> &TakeOff {
        &self.takeoff
    }

    pub(crate) fn tool(&self) -> Option<&Tool> {
        self.tool.as_ref()
    }

    pub(crate) fn mark(&self) -> Option<Mark> {
        self.mark
    }

    pub(crate) fn item(&self) -> Option<usize> {
        self.item
    }

    /// The rooms counted in the selected item.
    pub(crate) fn item_rooms(&self) -> Vec<usize> {
        let Some(line) = self.item.and_then(|i| self.takeoff.lines.get(i)) else { return Vec::new() };
        let mut rooms: Vec<usize> = line.parts.iter().map(|p| p.room).collect();
        rooms.dedup();
        rooms
    }

    /// Whether any measured room has a type, so an export is a bill of quantities.
    pub(crate) fn has_types_in_use(&self) -> bool {
        self.measured().is_some_and(|m| m.found.rooms.iter().any(|r| self.setup.type_of(r).is_some()))
    }

    /// Detect the rooms of `drawing` inside `area`. A newer detection
    /// replaces a running one; its result is dropped.
    pub(crate) fn detect(&mut self, drawing: Arc<Drawing>, area: Rect, cx: &mut Context<Self>) {
        let unit = self.unit;
        let setup = self.setup.clone();
        self.area = Some(area);
        let task = cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_spawn({
                    let drawing = drawing.clone();
                    async move { detect(&drawing, area, unit, &setup) }
                })
                .await;
            let _ = this.update(cx, |rooms, cx| {
                rooms.running = None;
                // The layers are listed in the unit measured in, unless it
                // couldn't be guessed (no room names, say from a wrong layer):
                // then from their own room names.
                let unit = match &outcome {
                    Outcome::Measured(m) if m.guessed && m.found.rooms.is_empty() => Some(None),
                    Outcome::Measured(m) => Some(Some(m.unit_m)),
                    _ => None,
                };
                rooms.outcome = Some(Arc::new(outcome));
                rooms.selected = None;
                rooms.refresh_takeoff();
                rooms.list_name_layers(drawing, area, unit, cx);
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

    /// Find the layers with room names in `area` after the rooms show: it
    /// takes as long again as detecting (DESIGN §5.2e). `unit`: none to
    /// list (nothing was measured), or the unit, or `Some(None)` to guess it.
    fn list_name_layers(
        &mut self,
        drawing: Arc<Drawing>,
        area: Rect,
        unit: Option<Option<f64>>,
        cx: &mut Context<Self>,
    ) {
        let key = unit.map(|u| (area, u));
        if key.is_some() && key == self.listed_for && self.name_layers.is_some() {
            return;
        }
        self.name_layers = None;
        self.listed_for = key;
        self.listing = unit.map(|unit_m| {
            cx.spawn(async move |this, cx| {
                let list = cx
                    .background_spawn(async move {
                        let run = || {
                            etk_rooms::name_layers(&drawing, area, unit_m)
                                .into_iter()
                                .map(|(l, n)| (drawing.layers[l].name.clone(), n))
                                .collect::<Vec<_>>()
                        };
                        // As detection: an odd drawing ends with no list, not a crash.
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_or_default()
                    })
                    .await;
                let _ = this.update(cx, |rooms, cx| {
                    rooms.name_layers = Some(list);
                    rooms.listing = None;
                    cx.notify();
                });
            })
        });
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

    /// A click on the plan at `p`, `tolerance` drawing units being a few
    /// pixels: pick the boundary or tag there, else the room, else nothing.
    pub(crate) fn pick_at(&mut self, p: [f64; 2], tolerance: f64, cx: &mut Context<Self>) {
        let mark = crate::boundary::mark_at(&self.setup, p, tolerance);
        if mark != self.mark {
            self.mark = mark;
            cx.notify();
        }
        let Some(m) = self.measured() else { return };
        let row = if mark.is_some() { None } else { m.room_at(p).map(Row::Room) };
        let index = row.map(|r| m.index(r));
        self.select(row, cx);
        cx.emit(Picked(index));
    }

    pub(crate) fn select_item(&mut self, item: Option<usize>, cx: &mut Context<Self>) {
        if self.item != item {
            self.item = item;
            cx.notify();
        }
    }

    fn refresh_takeoff(&mut self) {
        self.takeoff = match self.measured() {
            Some(m) => take_off(&m.found, &self.setup),
            None => TakeOff::default(),
        };
        if self.item.is_some_and(|i| i >= self.takeoff.lines.len()) {
            self.item = None;
        }
    }

    // Changing the setup.

    /// Change the setup as one undo step, or as part of the last one while
    /// the same field is typed into.
    pub(crate) fn change(&mut self, field: Option<Field>, cx: &mut Context<Self>, f: impl FnOnce(&mut Setup)) {
        let mut next = self.setup.clone();
        f(&mut next);
        if next == self.setup {
            return;
        }
        // Typing on in one field adds to its step, as long as nothing else,
        // such as a layer change, came after it. Either way this is the
        // latest change: what was undone elsewhere can't be redone.
        let before = self.latest.get();
        let step = self.latest.new_change();
        match self.undo.last_mut() {
            Some((last, _)) if field.is_some() && field == self.typing && *last == before => *last = step,
            _ => self.undo.push((step, self.setup.clone())),
        }
        self.typing = field;
        self.redo.clear();
        self.replace(next, cx);
    }

    /// Typing into `field` ended: the next change is a new undo step.
    pub(crate) fn end_typing(&mut self) {
        self.typing = None;
    }

    fn replace(&mut self, next: Setup, cx: &mut Context<Self>) {
        let replan = next.boundaries != self.setup.boundaries
            || next.tags != self.setup.tags
            || next.names_layer != self.setup.names_layer;
        self.setup = next;
        if let Some(Mark::Boundary(i)) = self.mark
            && i >= self.setup.boundaries.len()
        {
            self.mark = None;
        }
        if let Some(Mark::Tag(i)) = self.mark
            && i >= self.setup.tags.len()
        {
            self.mark = None;
        }
        if self.type_ix.is_some_and(|t| t >= self.setup.types.len()) {
            self.type_ix = self.setup.types.len().checked_sub(1);
        }
        self.refresh_takeoff();
        cx.emit(SetupChanged { replan });
        cx.notify();
    }

    pub fn undo_step(&self) -> Option<u64> {
        self.undo.last().map(|(step, _)| *step)
    }

    pub fn redo_step(&self) -> Option<u64> {
        self.redo.last().filter(|(_, at, _)| *at == self.latest.get()).map(|(step, ..)| *step)
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if let Some((step, prev)) = self.undo.pop() {
            self.typing = None;
            self.redo.push((step, self.latest.get(), self.setup.clone()));
            self.replace(prev, cx);
        }
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        if self.redo_step().is_none() {
            self.redo.clear();
            return;
        }
        if let Some((step, _, next)) = self.redo.pop() {
            self.typing = None;
            self.undo.push((step, self.setup.clone()));
            self.replace(next, cx);
        }
    }

    /// Give the rooms kept under `key` the type named `name`, or none.
    pub(crate) fn set_type(&mut self, key: &RoomKey, name: Option<&str>, cx: &mut Context<Self>) {
        self.change(None, cx, |s| s.set_type(key, name));
    }

    /// Measured room `i`'s key, and the rooms a type given to it reaches.
    pub(crate) fn key_of(&self, i: usize) -> Option<(RoomKey, Typed)> {
        let m = self.measured()?;
        let key = RoomKey::of(m.found.rooms.get(i)?)?;
        let typed = match &key {
            RoomKey::Number(n) => Typed { name: n.clone(), count: 1, by_name: false },
            RoomKey::Name(_) => {
                let same: Vec<&etk_rooms::Room> =
                    m.found.rooms.iter().filter(|r| RoomKey::of(r).as_ref() == Some(&key)).collect();
                let name =
                    same.first().map_or_else(String::new, |r| r.name.split_whitespace().collect::<Vec<_>>().join(" "));
                Typed { name, count: same.len(), by_name: true }
            }
        };
        Some((key, typed))
    }

    /// Delete the boundary or tag picked on the plan.
    pub(crate) fn delete_mark(&mut self, cx: &mut Context<Self>) {
        let Some(mark) = self.mark.take() else { return };
        self.change(None, cx, |s| match mark {
            Mark::Boundary(i) if i < s.boundaries.len() => {
                s.boundaries.remove(i);
            }
            Mark::Tag(i) if i < s.tags.len() => {
                s.tags.remove(i);
            }
            _ => {}
        });
        cx.notify();
    }

    pub(crate) fn clear_mark(&mut self, cx: &mut Context<Self>) -> bool {
        let had = self.mark.take().is_some();
        if had {
            cx.notify();
        }
        had
    }

    // The tools.

    pub(crate) fn start_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.tool = Some(tool);
        self.mark = None;
        self.typing = None;
        cx.notify();
    }

    /// Esc: stop the tool. False if none was running. What Give rooms a
    /// type did stays, as in AutoCAD.
    pub(crate) fn cancel_tool(&mut self, cx: &mut Context<Self>) -> bool {
        let had = self.tool.take().is_some();
        if had {
            self.typing = None;
            cx.notify();
        }
        had
    }

    /// A click on the plan while a tool runs, at `p`: snapped for a
    /// boundary or tag, as clicked for Give rooms a type, where `shift`
    /// takes the type off. Clicking the first point of a boundary again
    /// closes it.
    pub(crate) fn tool_click(&mut self, p: [f64; 2], shift: bool, cx: &mut Context<Self>) {
        match &mut self.tool {
            Some(Tool::Boundary(points)) => {
                if points.len() >= 3 && points.first() == Some(&p) {
                    self.close_boundary(cx);
                    return;
                }
                if points.last() != Some(&p) {
                    points.push(p);
                }
                cx.notify();
            }
            Some(Tool::Tag) => {
                self.tool = None;
                cx.emit(TagAt(p));
                cx.notify();
            }
            Some(Tool::Paint { name, .. }) => {
                let name = name.clone();
                self.paint(p, &name, shift, cx);
            }
            None => {}
        }
    }

    /// Give the room at `p` the type `name`, or take it off. The whole run
    /// of the tool is one undo step.
    fn paint(&mut self, p: [f64; 2], name: &str, take_off: bool, cx: &mut Context<Self>) {
        if !self.setup.types.iter().any(|t| t.name == name) {
            // Renamed or deleted meanwhile: the tool has nothing to give.
            self.cancel_tool(cx);
            return;
        }
        let Some(i) = self.measured().and_then(|m| m.room_at(p)) else {
            return;
        };
        let last = match self.key_of(i) {
            None => Painted::NoKey,
            Some((key, who)) if take_off && self.setup.assigned(&key).is_none_or(|t| t != name) => {
                Painted::NotThisType(who)
            }
            Some((key, who)) if take_off => {
                self.change(Some(Field::Paint), cx, |s| s.set_type(&key, None));
                Painted::TakenOff(who)
            }
            Some((key, who)) => {
                self.change(Some(Field::Paint), cx, |s| s.set_type(&key, Some(name)));
                Painted::Given(who)
            }
        };
        if let Some(Tool::Paint { last: shown, .. }) = &mut self.tool {
            *shown = Some(last);
        }
        cx.notify();
    }

    /// Backspace: take back the last point.
    pub(crate) fn undo_point(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(Tool::Boundary(points)) = &mut self.tool
            && points.pop().is_some()
        {
            cx.notify();
            return true;
        }
        false
    }

    /// Enter: end the boundary as an open line (with fewer than two points
    /// there is nothing to keep and the tool just stops), or end Give rooms
    /// a type. False for any other tool, or none.
    pub(crate) fn finish_tool(&mut self, cx: &mut Context<Self>) -> bool {
        match self.tool.take() {
            Some(Tool::Boundary(points)) => {
                if points.len() >= 2 {
                    self.change(None, cx, |s| s.boundaries.push(points));
                }
            }
            Some(Tool::Paint { .. }) => self.typing = None,
            other => {
                self.tool = other;
                return false;
            }
        }
        cx.notify();
        true
    }

    /// Close the boundary into an outline, if it has three points or more.
    pub(crate) fn close_boundary(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(Tool::Boundary(points)) = &self.tool else { return false };
        if points.len() < 3 {
            return false;
        }
        let mut points = points.clone();
        points.push(points[0]);
        self.tool = None;
        self.change(None, cx, |s| s.boundaries.push(points));
        cx.notify();
        true
    }

    pub(crate) fn add_tag(&mut self, tag: etk_rooms::boq::Tag, cx: &mut Context<Self>) {
        self.change(None, cx, |s| s.tags.push(tag));
    }

    // Room types.

    pub(crate) fn selected_type(&self) -> Option<usize> {
        self.type_ix
    }

    pub(crate) fn select_type(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        let ix = ix.filter(|i| *i < self.setup.types.len());
        if self.type_ix != ix {
            self.type_ix = ix;
            self.typing = None;
            cx.notify();
        }
    }

    /// How many measured rooms have the type named `name`.
    pub(crate) fn rooms_of_type(&self, name: &str) -> usize {
        self.measured().map_or(0, |m| {
            m.found.rooms.iter().filter(|r| self.setup.type_of(r).is_some_and(|t| t.name == name)).count()
        })
    }

    /// Add "Room type N", the first such name not in use, and select it.
    pub(crate) fn add_type(&mut self, cx: &mut Context<Self>) -> usize {
        let taken = |n: &str| self.setup.types.iter().any(|t| t.name == n);
        let name =
            (self.setup.types.len() + 1..).map(|n| format!("Room type {n}")).find(|n| !taken(n)).unwrap_or_default();
        self.change(None, cx, |s| s.types.push(RoomType { name, finishes: Vec::new() }));
        let ix = self.setup.types.len() - 1;
        self.select_type(Some(ix), cx);
        ix
    }

    /// Delete a type; its rooms are left without one. Undoable.
    pub(crate) fn delete_type(&mut self, t: usize, cx: &mut Context<Self>) {
        let Some(name) = self.setup.types.get(t).map(|ty| ty.name.clone()) else { return };
        self.change(None, cx, |s| {
            s.types.remove(t);
            s.unassign(&name);
        });
        self.type_ix = if self.setup.types.is_empty() { None } else { Some(t.min(self.setup.types.len() - 1)) };
        cx.notify();
    }

    /// Rename a type, keeping its rooms. An empty name, or one another type
    /// has, is refused with the reason; the type keeps its old name.
    pub(crate) fn rename_type(&mut self, t: usize, name: &str, cx: &mut Context<Self>) -> Result<(), &'static str> {
        let name = name.trim();
        let Some(old) = self.setup.types.get(t).map(|ty| ty.name.clone()) else { return Ok(()) };
        if name.is_empty() {
            return Err("Name the room type.");
        }
        if self.setup.types.iter().enumerate().any(|(i, ty)| i != t && ty.name == name) {
            return Err("Another room type has this name.");
        }
        self.change(Some(Field::TypeName(t)), cx, |s| {
            s.types[t].name = name.to_string();
            for ty in s.assignments_mut().filter(|ty| **ty == old) {
                *ty = name.to_string();
            }
        });
        Ok(())
    }

    pub(crate) fn add_finish(&mut self, t: usize, cx: &mut Context<Self>) {
        self.change(None, cx, |s| {
            if let Some(ty) = s.types.get_mut(t) {
                ty.finishes.push(Finish { item: String::new(), measure: Measure::Floor });
            }
        });
    }

    pub(crate) fn remove_finish(&mut self, t: usize, f: usize, cx: &mut Context<Self>) {
        self.change(None, cx, |s| {
            if let Some(ty) = s.types.get_mut(t)
                && f < ty.finishes.len()
            {
                ty.finishes.remove(f);
            }
        });
    }

    fn edit_finish(
        &mut self,
        t: usize,
        f: usize,
        field: Option<Field>,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Finish),
    ) {
        self.change(field, cx, |s| {
            if let Some(finish) = s.types.get_mut(t).and_then(|ty| ty.finishes.get_mut(f)) {
                edit(finish);
            }
        });
    }

    pub(crate) fn set_item(&mut self, t: usize, f: usize, item: &str, cx: &mut Context<Self>) {
        let item = item.trim().to_string();
        self.edit_finish(t, f, Some(Field::Item(t, f)), cx, |finish| finish.item = item);
    }

    /// A finish takes the item list's item at `row`: its number and the
    /// start of its description, and the way such an item is measured. One
    /// undo step.
    pub(crate) fn pick_item(&mut self, t: usize, f: usize, row: usize, cx: &mut Context<Self>) {
        let Some(list) = self.setup.item_list.clone() else { return };
        let Some(BillRow::Item { number, text, .. }) = list.rows.get(row) else { return };
        let item = pick_text(number, text);
        let own = match self.setup.types.get(t).and_then(|ty| ty.finishes.get(f)).map(|finish| finish.measure) {
            Some(Measure::Walls { height_m }) => Some(height_m),
            _ => None,
        };
        let measure = measure_for(&self.setup, row, own);
        self.edit_finish(t, f, None, cx, |finish| {
            finish.item = item;
            if let Some(measure) = measure {
                finish.measure = measure;
            }
        });
    }

    /// How a finish is measured. A wall finish keeps the height it had, or
    /// starts at the height its item has elsewhere, else the one most wall
    /// finishes have, else 3 m.
    pub(crate) fn set_measure(&mut self, t: usize, f: usize, kind: MeasureKind, cx: &mut Context<Self>) {
        let finish = self.setup.types.get(t).and_then(|ty| ty.finishes.get(f));
        let start = default_height(&self.setup, finish.and_then(|finish| item_key(&finish.item)).as_ref(), None);
        self.edit_finish(t, f, None, cx, |finish| {
            let height_m = match finish.measure {
                Measure::Walls { height_m } => height_m,
                _ => start,
            };
            finish.measure = match kind {
                MeasureKind::Floor => Measure::Floor,
                MeasureKind::Ceiling => Measure::Ceiling,
                MeasureKind::Walls => Measure::Walls { height_m },
                MeasureKind::WallLength => Measure::WallLength,
            };
        });
    }

    pub(crate) fn set_height(&mut self, t: usize, f: usize, height_m: f64, cx: &mut Context<Self>) {
        self.edit_finish(t, f, Some(Field::Height(t, f)), cx, |finish| {
            if let Measure::Walls { height_m: h } = &mut finish.measure {
                *h = height_m;
            }
        });
    }
}

/// The ways a finish is measured, as the editor offers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MeasureKind {
    Floor,
    Ceiling,
    Walls,
    WallLength,
}

impl MeasureKind {
    pub const ALL: [MeasureKind; 4] =
        [MeasureKind::Floor, MeasureKind::Ceiling, MeasureKind::Walls, MeasureKind::WallLength];

    pub fn of(m: Measure) -> MeasureKind {
        match m {
            Measure::Floor => MeasureKind::Floor,
            Measure::Ceiling => MeasureKind::Ceiling,
            Measure::Walls { .. } => MeasureKind::Walls,
            Measure::WallLength => MeasureKind::WallLength,
        }
    }

    /// The kind of unit it gives: what an item's unit must be to fit.
    pub fn unit_kind(self) -> UnitKind {
        match self {
            MeasureKind::WallLength => UnitKind::Length,
            MeasureKind::Floor | MeasureKind::Ceiling | MeasureKind::Walls => UnitKind::Area,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            MeasureKind::Floor => "Floor area",
            MeasureKind::Ceiling => "Ceiling area",
            MeasureKind::Walls => "Walls × height",
            MeasureKind::WallLength => "Wall length",
        }
    }
}

/// A height typed by the engineer, in metres: "3.2" or "3,2", above 0 and
/// below 100 m.
pub(crate) fn parse_height(text: &str) -> Option<f64> {
    let h: f64 = text.trim().replace(',', ".").parse().ok()?;
    (h > 0.0 && h < 100.0).then_some(h)
}

impl Default for Rooms {
    fn default() -> Self {
        Self::new(Setup::default(), Latest::default())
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
                (r.number.clone().into(), crate::format::ltr(&r.name), area, number(r.perimeter_m, 2), label)
            }
            Row::OpenTag(i) => {
                let text = m.labels[m.found.open_tags[i]].text.trim().to_string();
                let is_number = etk_rooms::is_room_number(&text);
                let why = if m.found.crowded {
                    "wall lines in view are packed like hatching"
                } else {
                    "no closed outline around its tag"
                };
                let label = format!("{text}: not measured, {why}");
                let (number, name) = if is_number { (text, String::new()) } else { (String::new(), text) };
                (number.into(), crate::format::ltr(&name), "—".into(), "—".into(), label)
            }
        };
        // The room's type and wall length (DESIGN §5.2b).
        let (ty, walls) = match row {
            Row::Room(i) => {
                let r = &m.found.rooms[i];
                let setup = rooms.setup();
                let ty = setup.type_of(r).and_then(|t| setup.types.iter().position(|ty| ty.name == t.name));
                (ty.map(|ix| (ix, setup.types[ix].name.clone())), crate::format::number(r.wall_m, 2))
            }
            Row::OpenTag(_) => (None, "—".to_string()),
        };
        let border = theme.border;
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
                    .child(h_flex().w(TYPE_W).flex_none().min_w_0().gap_2().map(|this| {
                        match ty {
                            Some((ix, name)) => this
                                .child(
                                    div()
                                        .size_3()
                                        .flex_none()
                                        .bg(crate::types::swatch(ix, cx))
                                        .border_1()
                                        .border_color(border),
                                )
                                .child(div().min_w_0().truncate().child(crate::format::ltr(&name))),
                            None => this.text_color(muted).child("—"),
                        }
                    }))
                    .child(div().w(AREA_W).flex_none().text_right().font_features(tnum()).child(area))
                    .child(div().w(PERIMETER_W).flex_none().text_right().font_features(tnum()).child(perimeter))
                    .child(div().w(WALLS_W).flex_none().text_right().font_features(tnum()).child(walls)),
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

/// Add room tag: ask for the number and name of the space at `at`
/// (DESIGN §5.2b). The number has focus; Enter adds the tag, Esc cancels.
pub(crate) fn open_tag_dialog(rooms: Entity<Rooms>, at: [f64; 2], window: &mut Window, cx: &mut App) {
    use gpui_kit::component::{
        Disableable as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        input::{Input, InputEvent, InputState},
        v_flex,
    };
    let number = cx.new(|cx| InputState::new(window, cx).placeholder("G-40"));
    let name = cx.new(|cx| InputState::new(window, cx));
    let add = {
        // Weak: the fields' own subscriptions hold this, and strong handles
        // would keep the fields alive after the dialog closes.
        let (rooms, number, name) = (rooms.downgrade(), number.downgrade(), name.downgrade());
        move |window: &mut Window, cx: &mut App| {
            let (Some(rooms), Some(number), Some(name)) = (rooms.upgrade(), number.upgrade(), name.upgrade()) else {
                return;
            };
            let n = number.read(cx).value().trim().to_string();
            if n.is_empty() {
                return;
            }
            let tag = etk_rooms::boq::Tag { number: n, name: name.read(cx).value().trim().to_string(), at };
            rooms.update(cx, |r, cx| r.add_tag(tag, cx));
            window.close_dialog(cx);
        }
    };
    let add = std::rc::Rc::new(add);
    for input in [&number, &name] {
        // Typing shows whether the tag can be added. Enter in either field
        // reaches the dialog's OK, below.
        window
            .subscribe(input, cx, move |_, event: &InputEvent, window, _| {
                if let InputEvent::Change = event {
                    window.refresh();
                }
            })
            .detach();
    }
    let cancel = cx.focus_handle();
    let first_frame = std::cell::Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        // On the first frame, as for the shortcut sheet (help.rs).
        if first_frame.replace(false) {
            number.update(cx, |s, cx| s.focus(window, cx));
        }
        let ready = !number.read(cx).value().trim().is_empty();
        let muted = cx.theme().muted_foreground;
        // Enter runs the dialog's OK, in a field or on a button (before the
        // button sees it): on Cancel it closes, anywhere else it adds the
        // tag, which closes too.
        let ok = {
            let (add, cancel) = (add.clone(), cancel.clone());
            move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                if cancel.is_focused(window) {
                    return true;
                }
                add(window, cx);
                false
            }
        };
        let add = add.clone();
        dialog
            .w(gpui_kit::px(400.))
            .title("Room tag")
            .on_ok(ok)
            .child(
                v_flex()
                    .gap_3()
                    .child(div().text_sm().text_color(muted).child("Names the space where you clicked."))
                    .child(
                        v_flex()
                            .gap_1()
                            .child(div().text_sm().child("Number"))
                            .child(Input::new(&number).aria_label("Number")),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .child(div().text_sm().child("Name"))
                            .child(Input::new(&name).aria_label("Name")),
                    ),
            )
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("tag-cancel")
                            .label("Cancel")
                            .track_focus(&cancel)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("tag-add")
                            .primary()
                            .label("Add tag")
                            .disabled(!ready)
                            .on_click(move |_, window, cx| add(window, cx)),
                    ),
            )
    });
}

/// Before exporting rooms whose numbers repeat (DESIGN §5.2a): Cancel, the
/// default (Enter, Esc), or Export anyway, which runs `export`.
pub(crate) fn ask_to_export_repeats(
    repeated: &[Repeat],
    export: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    use gpui_kit::component::{
        WindowExt as _,
        button::{Button, ButtonVariants as _},
    };
    let text = format!(
        "{}, so some rooms may be counted twice. To measure one copy of the floor, cancel, zoom to it and press Ctrl+R.",
        repeats_text(repeated)
    );
    let export = std::rc::Rc::new(export);
    let [cancel, anyway] = [cx.focus_handle(), cx.focus_handle()];
    let first_frame = std::cell::Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        // On the first frame, as for the About dialog (help.rs).
        if first_frame.replace(false) {
            cancel.focus(window, cx);
        }
        // Enter runs the dialog's OK before the focused button sees it, so
        // OK does what the focused button does.
        let ok = {
            let (export, anyway) = (export.clone(), anyway.clone());
            move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                if anyway.is_focused(window) {
                    export(window, cx);
                }
                true
            }
        };
        let export = export.clone();
        dialog
            .w(gpui_kit::px(440.))
            .title("Export with repeated room numbers?")
            .on_ok(ok)
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(text.clone()))
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("export-cancel")
                            .primary()
                            .label("Cancel")
                            .track_focus(&cancel)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(Button::new("export-anyway").label("Export anyway").track_focus(&anyway).on_click(
                        move |_, window, cx| {
                            window.close_dialog(cx);
                            export(window, cx);
                        },
                    )),
            )
    });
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
        let Outcome::Measured(m) =
            detect(&d, Rect::new([-1_000.0, -1_000.0], [13_000.0, 4_000.0]), None, &Setup::default())
        else {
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

    /// Three 4 × 3 m rooms in metres, named on a layer not named for tags,
    /// a plan title beside them, and one room name on a note layer.
    fn names_on_a_text_layer() -> Drawing {
        Drawing::from_polylines(
            &[("A-WALL", [255, 255, 255]), ("A-TEXT", [255, 255, 255]), ("NOTES", [255, 255, 255])],
            &[
                (0, vec![[0.0, 0.0], [12.0, 0.0], [12.0, 3.0], [0.0, 3.0], [0.0, 0.0]]),
                (0, vec![[4.0, 0.0], [4.0, 3.0]]),
                (0, vec![[8.0, 0.0], [8.0, 3.0]]),
            ],
        )
        .with_labels(&[
            (1, "KITCHEN", [2.0, 1.5], 0.3),
            (1, "BED ROOM", [6.0, 1.5], 0.3),
            (1, "Bath", [10.0, 1.5], 0.3),
            (1, "GROUND FLOOR PLAN", [6.0, -2.0], 0.3),
            (2, "Store", [10.0, 2.5], 0.3),
        ])
    }

    #[test]
    fn room_names_come_from_the_guessed_or_the_chosen_layer() {
        let d = names_on_a_text_layer();
        let area = Rect::new([-1.0, -3.0], [13.0, 4.0]);
        let measured = |names_layer: Option<&str>| {
            let setup = Setup { names_layer: names_layer.map(String::from), ..Setup::default() };
            match detect(&d, area, None, &setup) {
                Outcome::Measured(m) => m,
                _ => panic!("measured"),
            }
        };
        let m = measured(None);
        assert_eq!(m.names, NamesFrom::Guessed("A-TEXT".into()));
        assert_eq!(m.found.rooms.len(), 3);
        // The plan title outside the rooms isn't a room to list.
        assert!(m.found.open_tags.is_empty(), "{:?}", m.found.open_tags);
        let m = measured(Some("NOTES"));
        assert_eq!(m.names, NamesFrom::Chosen("NOTES".into()));
        assert_eq!(m.found.rooms.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Store"]);
        let m = measured(Some("GONE"));
        assert_eq!(m.names, NamesFrom::Missing("GONE".into()));
        assert!(m.found.rooms.is_empty());
        // Layers named for tags still come first.
        let Outcome::Measured(m) =
            detect(&walls_and_tags(), Rect::new([-1_000.0, -1_000.0], [13_000.0, 4_000.0]), None, &Setup::default())
        else {
            panic!("measured");
        };
        assert_eq!(m.names, NamesFrom::Named(vec!["A-AREA-IDEN".into()]));
        // Their tags outside every room are still listed (mostly "مستودع").
        assert_eq!(m.found.open_tags.len(), 1);
    }

    #[test]
    fn the_room_names_menu_lists_layers_by_their_room_names() {
        let labels = |items: &[NamesItem]| items.iter().map(|i| i.label.clone()).collect::<Vec<_>>();
        let layers = vec![("X$0$A-ANNOTATION-IDEN".to_string(), 13), ("A_Text".to_string(), 1)];
        let (auto, items) = names_items(None, Some(&layers), false);
        assert_eq!((auto.label.as_str(), auto.layer.as_deref(), auto.checked), ("Find automatically", None, true));
        // An xref's layer shows without the xref's name.
        assert_eq!(labels(&items), ["A-ANNOTATION-IDEN (13 room names)", "A_Text (1 room name)"]);
        assert_eq!(items[0].layer.as_deref(), Some("X$0$A-ANNOTATION-IDEN"));
        assert!(items.iter().all(|i| !i.checked && !i.disabled));
        // The choice is checked; one that isn't listed is added, so it shows.
        let (auto, items) = names_items(Some("A_Text"), Some(&layers), false);
        assert!(!auto.checked && items[1].checked && !items[0].checked);
        let (_, items) = names_items(Some("NOTES"), Some(&layers), false);
        assert_eq!(labels(&items)[2], "NOTES");
        assert!(items[2].checked);
        // Two xrefs' layers alike keep their full names.
        let alike = vec![("X1$0$A-ANNO".to_string(), 2), ("X2$0$A-ANNO".to_string(), 1)];
        assert_eq!(
            labels(&names_items(None, Some(&alike), false).1),
            ["X1$0$A-ANNO (2 room names)", "X2$0$A-ANNO (1 room name)"]
        );
        // At most 8; Arabic layer names read left to right in the menu.
        let many: Vec<(String, usize)> = (0..12).map(|i| (format!("L{i}"), 12 - i)).collect();
        assert_eq!(names_items(None, Some(&many), false).1.len(), 8);
        let arabic = vec![("أسماء".to_string(), 4)];
        assert!(names_items(None, Some(&arabic), false).1[0].label.starts_with('\u{200E}'));
        // Before detecting, while finding, and when nothing has room names.
        let note = |layers: Option<&[(String, usize)]>, finding: bool| {
            let (_, items) = names_items(None, layers, finding);
            assert!(items.len() == 1 && items[0].disabled && items[0].layer.is_none());
            items[0].label.clone()
        };
        assert_eq!(note(None, false), "Detect rooms to list the layers with room names");
        assert_eq!(note(None, true), "Finding the layers with room names…");
        assert_eq!(note(Some(&[]), false), "No room names inside closed spaces in view");
        assert_eq!(short_layer("A$0$B$0$C"), "C");
        assert_eq!(short_layer("A$0$B$1$C"), "C");
        assert_eq!(short_layer("A-WALL"), "A-WALL");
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
        let Outcome::Measured(m) = detect(&d, Rect::new([-1.0, -1.0], [21.0, 11.0]), Some(1.0), &Setup::default())
        else {
            panic!("measured");
        };
        let (_, rooms) = summary(&m);
        assert_eq!(rooms.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["G-1", "G-2"]);
        assert_eq!(m.room_at([10.0, 4.0]), Some(1), "the store");
        assert_eq!(m.room_at([3.0, 3.0]), Some(0), "the hall around it");
    }

    #[test]
    fn the_engineers_boundaries_and_tags_apply_in_the_guessed_unit() {
        // G-2 (6 × 3 m) divided 2 m from its left wall, and the part named.
        let d = walls_and_tags();
        let setup = Setup {
            boundaries: vec![vec![[6_000.0, 0.0], [6_000.0, 3_000.0]]],
            tags: vec![etk_rooms::boq::Tag { number: "G-2a".into(), name: "Store".into(), at: [5_000.0, 1_500.0] }],
            ..Setup::default()
        };
        let Outcome::Measured(m) = detect(&d, Rect::new([-1_000.0, -1_000.0], [13_000.0, 4_000.0]), None, &setup)
        else {
            panic!("measured");
        };
        assert_eq!(m.unit_m, 0.001, "guessed from the drawing's own tags");
        let (_, rooms) = summary(&m);
        let area = |n: &str| rooms.iter().find(|r| r.0 == n).map(|r| r.1);
        assert!((area("G-2").unwrap() - 12.0).abs() < 0.01, "{rooms:?}");
        assert!((area("G-2a").unwrap() - 6.0).abs() < 0.01, "{rooms:?}");
        assert!((area("G-1").unwrap() - 12.0).abs() < 0.01, "{rooms:?}");
        assert_eq!(m.walls.len(), m.lines);
        // The engineer's tag is among the labels, named as typed.
        let g2a = m.found.rooms.iter().find(|r| r.number == "G-2a").unwrap();
        assert_eq!(g2a.name, "Store");
    }

    #[test]
    fn a_chosen_unit_is_used_as_is() {
        let d = walls_and_tags();
        let Outcome::Measured(m) =
            detect(&d, Rect::new([-1_000.0, -1_000.0], [13_000.0, 4_000.0]), Some(0.01), &Setup::default())
        else {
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
        let (_, name) = export_name(Path::new("/nowhere/A102 plan.dwg"), false);
        assert_eq!(name, "A102 plan rooms.xlsx");
        let (_, name) = export_name(Path::new("/nowhere/A102 plan.dwg"), true);
        assert_eq!(name, "A102 plan quantities.xlsx");
        assert_eq!(parse_height(" 3,2 "), Some(3.2));
        assert_eq!(parse_height("4"), Some(4.0));
        assert_eq!(parse_height("0"), None);
        assert_eq!(parse_height("100"), None);
        assert_eq!(parse_height("tall"), None);
    }

    #[test]
    fn a_stop_at_hatching_gives_way_to_what_was_outlined() {
        // A 10 m square of wall lines, its tag unmeasured.
        let measured = |found: Found, span_m: f64| Measured {
            found,
            labels: vec![Label { text: "G-1".into(), at: [5.0, 5.0], height: 0.3 }],
            lines: 4,
            walls: vec![[[0.0, 0.0], [10.0, 0.0]], [[10.0, 0.0], [10.0, 10.0]], [[10.0, 10.0], [0.0, 10.0]]],
            unit_m: 1.0,
            span_m,
            guessed: true,
            repeated: Vec::new(),
            area: Rect::new([0.0, 0.0], [10.0, 10.0]),
            names: NamesFrom::NotFound,
        };
        let stopped = Found { crowded: true, open_tags: vec![0], ..Found::default() };
        let m = measured(stopped.clone(), 10.0);
        assert!(m.stopped_crowded() && !m.tiny_in_unit() && !m.shows_rows());
        // An outline without a name is a space to name: the stop note gives way.
        let space = etk_rooms::Space { outline: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]], area_m2: 1.0 };
        let m = measured(Found { untagged: vec![space], ..stopped.clone() }, 10.0);
        assert!(!m.stopped_crowded() && m.shows_rows());
        assert!(!measured(Found::default(), 10.0).stopped_crowded());
    }

    #[test]
    fn a_unit_far_too_small_drops_what_it_measured() {
        // Two rooms drawn in metres, the left one outlined by the engineer.
        let d = Drawing::from_polylines(
            &[("A-WALL", [255, 255, 255]), ("A-AREA-IDEN", [255, 255, 255])],
            &[
                (0, vec![[0.0, 0.0], [10.0, 0.0], [10.0, 3.0], [0.0, 3.0], [0.0, 0.0]]),
                (0, vec![[4.0, 0.0], [4.0, 3.0]]),
            ],
        )
        .with_labels(&[(1, "G-1", [2.0, 1.5], 0.3), (1, "G-2", [7.0, 1.5], 0.3)]);
        let area = Rect::new([-1.0, -1.0], [11.0, 4.0]);
        let mut setup = Setup::default();
        setup.boundaries.push(vec![[0.0, 0.0], [4.0, 0.0], [4.0, 3.0], [0.0, 3.0], [0.0, 0.0]]);
        let measure = |unit_m: f64| match detect(&d, area, Some(unit_m), &setup) {
            Outcome::Measured(m) => m,
            _ => panic!("measured"),
        };
        let m = measure(1.0);
        assert!(!m.tiny_in_unit());
        assert_eq!(m.found.rooms.len(), 2);
        // In millimetres the view is 12 mm across: nothing is kept, outline included.
        let m = measure(0.001);
        assert!(m.tiny_in_unit());
        assert!(m.found.rooms.is_empty() && m.found.untagged.is_empty() && m.found.open_tags.is_empty());
    }
}
