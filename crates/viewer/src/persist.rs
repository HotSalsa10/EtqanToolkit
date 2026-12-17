//! What the app remembers between runs (docs/DESIGN.md §5.3, §6.5): recent
//! drawings, the drawing open at exit, each drawing's view and layer changes,
//! the font folders chosen, the theme, the window and the docks.
//!
//! One small JSON file in the user's app-data folder, replaced atomically,
//! written half a second after the last change and again at quit. Without
//! [`init`] (tests), nothing is read or written.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::{App, BorrowAppContext as _, Global};
use serde::{Deserialize, Serialize};

/// 2 (office trial, 8 Dec 2026): drawings open with the Rooms panel.
const VERSION: u32 = 2;
/// Recent drawings kept and shown (DESIGN §6.5).
pub const RECENT_MAX: usize = 10;
/// Drawings whose view and layer changes are remembered.
const DRAWINGS_MAX: usize = 50;
/// Font folders kept; older ones drop off.
const FONT_DIRS_MAX: usize = 10;
const SAVE_AFTER: Duration = Duration::from_millis(500);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub version: u32,
    pub theme: Option<ThemeChoice>,
    pub window: Option<SavedWindow>,
    pub layout: Layout,
    /// Most recent first.
    pub recent: Vec<RecentDrawing>,
    /// The drawing open when the app last quit.
    pub session: Option<PathBuf>,
    /// Set while the session drawing is being reopened at start-up and
    /// cleared once it has been shown for a while. If it is still set at the
    /// next start, reopening crashed the app: don't try again.
    pub restoring: Option<PathBuf>,
    /// Most recent first.
    pub drawings: Vec<DrawingMemory>,
    /// Folders the user chose for SHX fonts, most recent first.
    pub font_dirs: Vec<PathBuf>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            version: VERSION,
            theme: None,
            window: None,
            layout: Layout::default(),
            recent: Vec::new(),
            session: None,
            restoring: None,
            drawings: Vec::new(),
            font_dirs: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    Dark,
    Light,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecentDrawing {
    pub path: PathBuf,
    /// When it was last opened, in Unix seconds.
    pub opened: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DrawingMemory {
    pub path: PathBuf,
    pub view: Option<SavedView>,
    /// Layers the user turned on or off, by name. Layers not listed follow
    /// the file, so changes made later in AutoCAD still show.
    pub layers: BTreeMap<String, bool>,
    /// The engineer's boundaries, tags and room types (DESIGN §5.2b).
    pub setup: etk_rooms::boq::Setup,
    /// The bills exported from it, the newest first: where each floor's
    /// went and what the floor was called, so the next export of that
    /// floor starts there (DESIGN §5.2f).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bills: Vec<ExportedBill>,
}

/// A bill exported from part of a drawing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportedBill {
    /// The floor's name as typed; may be empty.
    pub floor: String,
    /// Where its rooms were measured, in drawing units: x0, y0, x1, y1.
    pub area: [f64; 4],
    /// The workbook it went to.
    pub file: PathBuf,
}

/// The most bills remembered of one drawing.
const BILLS_MAX: usize = 20;

/// A bill was exported: among `bills` it is the newest, and the one
/// remembered for its file.
pub fn add_bill(bills: &mut Vec<ExportedBill>, bill: ExportedBill) {
    bills.retain(|b| !same_path(&b.file, &bill.file));
    bills.insert(0, bill);
    bills.truncate(BILLS_MAX);
}

/// The newest of `bills` measured where `area` is and exported as `floor`.
pub fn bill_named<'a>(bills: &'a [ExportedBill], area: [f64; 4], floor: &str) -> Option<&'a ExportedBill> {
    bills.iter().find(|b| b.floor == floor && etk_rooms::previous::same_place(b.area, area))
}

/// The newest of `bills` measured where `area` is.
pub fn bill_of(bills: &[ExportedBill], area: [f64; 4]) -> Option<&ExportedBill> {
    bills.iter().find(|b| etk_rooms::previous::same_place(b.area, area))
}

/// A view independent of window size and display scaling.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedView {
    pub center: [f64; 2],
    /// Logical pixels per drawing unit.
    pub scale: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    pub layers_open: bool,
    pub issues_open: bool,
    pub left_tab: usize,
    /// The bottom panel's tab: 0 Rooms (the default since the office
    /// trial), 1 Issues (the default in M0), 2 Quantities.
    pub bottom_tab: usize,
    /// Logical pixels.
    pub left_width: Option<f32>,
    pub bottom_height: Option<f32>,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            layers_open: true,
            // The Rooms panel, with what to do first (DESIGN §5.2a).
            issues_open: true,
            left_tab: 0,
            bottom_tab: 0,
            left_width: None,
            bottom_height: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowMode {
    Windowed,
    Maximized,
    Fullscreen,
}

/// Window placement in logical pixels; for maximised and full-screen
/// windows, the size they restore to.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedWindow {
    pub mode: WindowMode,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl State {
    /// Put `path` first in the recent list.
    pub fn add_recent(&mut self, path: &Path, now: i64) {
        self.recent.retain(|r| !same_path(&r.path, path));
        self.recent.insert(0, RecentDrawing { path: path.to_path_buf(), opened: now });
        self.recent.truncate(RECENT_MAX);
    }

    pub fn remove_recent(&mut self, path: &Path) {
        self.recent.retain(|r| !same_path(&r.path, path));
    }

    pub fn memory(&self, path: &Path) -> Option<&DrawingMemory> {
        self.drawings.iter().find(|d| same_path(&d.path, path))
    }

    /// Put `dir` first among the font folders.
    pub fn add_font_dir(&mut self, dir: &Path) {
        self.font_dirs.retain(|d| !same_path(d, dir));
        self.font_dirs.insert(0, dir.to_path_buf());
        self.font_dirs.truncate(FONT_DIRS_MAX);
    }

    /// Store what the user did to a drawing, replacing older memory of it.
    /// Views and layers of the oldest drawings drop off past
    /// [`DRAWINGS_MAX`]; a drawing's room setup is hours of the engineer's
    /// work, so a memory holding one is never dropped.
    pub fn remember(&mut self, memory: DrawingMemory) {
        self.drawings.retain(|d| !same_path(&d.path, &memory.path));
        self.drawings.insert(0, memory);
        let mut plain = 0;
        self.drawings.retain(|d| {
            if d.setup != etk_rooms::boq::Setup::default() {
                return true;
            }
            plain += 1;
            plain <= DRAWINGS_MAX
        });
    }
}

/// What to remember of the window's placement.
pub fn saved_window(bounds: gpui_kit::WindowBounds) -> SavedWindow {
    let (mode, b) = match bounds {
        gpui_kit::WindowBounds::Windowed(b) => (WindowMode::Windowed, b),
        gpui_kit::WindowBounds::Maximized(b) => (WindowMode::Maximized, b),
        gpui_kit::WindowBounds::Fullscreen(b) => (WindowMode::Fullscreen, b),
    };
    SavedWindow {
        mode,
        x: f32::from(b.origin.x),
        y: f32::from(b.origin.y),
        width: f32::from(b.size.width),
        height: f32::from(b.size.height),
    }
}

/// Windows paths ignore case; elsewhere they don't.
pub fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) { a.as_os_str().eq_ignore_ascii_case(b.as_os_str()) } else { a == b }
}

/// The app's remembered state, as a GPUI global so views can observe it.
pub struct Persist {
    state: State,
    file: Option<PathBuf>,
    /// Where a file an export replaces is copied first: "backups" beside
    /// the state file.
    backups: Option<PathBuf>,
    /// A write is scheduled. (A flag, not a task handle: the write task
    /// clearing its own handle would cancel itself before writing.)
    pending: bool,
}

impl Global for Persist {}

/// Load the state file. Call once at start-up, before opening the window.
pub fn init(cx: &mut App) {
    let file = state_file();
    init_at(file, cx);
}

fn init_at(file: Option<PathBuf>, cx: &mut App) {
    let state = file.as_deref().map(load).unwrap_or_default();
    let backups = file.as_deref().and_then(Path::parent).map(|folder| folder.join("backups"));
    cx.set_global(Persist { state, file, backups, pending: false });
}

/// Where a file an export replaces is copied first: in the app's own data
/// folder, not the office's shared project folder, which the copies would
/// clutter. `None` when nothing is kept on disk (tests).
pub fn backups_dir(cx: &App) -> Option<PathBuf> {
    cx.try_global::<Persist>().and_then(|p| p.backups.clone())
}

/// Keep those copies in `dir` instead (tests).
pub fn keep_backups_in(cx: &mut App, dir: PathBuf) {
    if cx.try_global::<Persist>().is_some() {
        cx.global_mut::<Persist>().backups = Some(dir);
    }
}

/// Remember things for this run only (tests).
pub fn init_in_memory(cx: &mut App) {
    init_at(None, cx);
}

/// The remembered state, if persistence is on.
pub fn state(cx: &App) -> Option<&State> {
    cx.try_global::<Persist>().map(|p| &p.state)
}

/// Change the state; it is written to disk shortly after.
pub fn update(cx: &mut App, f: impl FnOnce(&mut State)) {
    let Some(p) = cx.try_global::<Persist>() else { return };
    let schedule = p.file.is_some() && !p.pending;
    cx.update_global::<Persist, _>(|p, _| {
        f(&mut p.state);
        p.pending |= schedule;
    });
    if !schedule {
        return;
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(SAVE_AFTER).await;
        // Nothing to do if a save_now already wrote it.
        let job = cx.update(|cx| {
            let p = cx.global_mut::<Persist>();
            let due = std::mem::take(&mut p.pending);
            due.then(|| Some((p.file.clone()?, serde_json::to_vec_pretty(&p.state).ok()?))).flatten()
        });
        if let Some((file, json)) = job {
            cx.background_executor().spawn(async move { report(write_atomic(&file, &json)) }).await;
        }
    })
    .detach();
}

/// Write now, on this thread: at quit, and before a risky step.
pub fn save_now(cx: &mut App) {
    if !cx.has_global::<Persist>() {
        return;
    }
    let p = cx.global_mut::<Persist>();
    p.pending = false;
    if let (Some(file), Ok(json)) = (p.file.clone(), serde_json::to_vec_pretty(&p.state)) {
        report(write_atomic(&file, &json));
    }
}

fn report(result: std::io::Result<()>) {
    if let Err(e) = result {
        eprintln!("could not save settings: {e}");
    }
}

/// `ETK_STATE_DIR` if set (development), else the per-user app-data folder:
/// `%LOCALAPPDATA%\Etqan Toolkit` on Windows, `~/.local/state/etqan-toolkit`
/// on Linux.
fn state_file() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("ETK_STATE_DIR") {
        return Some(PathBuf::from(dir).join("state.json"));
    }
    let base = dirs::state_dir().or_else(dirs::data_local_dir)?;
    let folder = if cfg!(windows) { "Etqan Toolkit" } else { "etqan-toolkit" };
    Some(base.join(folder).join("state.json"))
}

/// Read the state file. A missing file is a first run; a damaged one is set
/// aside as `state.json.broken` (never silently overwritten) and the app
/// starts fresh.
fn load(file: &Path) -> State {
    let Ok(bytes) = std::fs::read(file) else { return State::default() };
    match serde_json::from_slice(&bytes) {
        Ok(state) => migrate(state),
        Err(e) => {
            eprintln!("settings file {} is damaged ({e}); starting fresh", file.display());
            let _ = std::fs::rename(file, file.with_extension("json.broken"));
            State::default()
        }
    }
}

/// A state saved by an older build, brought up to date.
fn migrate(mut state: State) -> State {
    // Before 2, drawings opened without the bottom dock, so the Rooms
    // panel's hint was never seen before measuring: show it once.
    if state.version < 2 {
        state.layout.issues_open = true;
        state.layout.bottom_tab = 0;
    }
    state.version = VERSION;
    state
}

/// Write to a temporary file, then rename it over the old one, so a crash
/// mid-write never leaves a half-written file.
fn write_atomic(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_list_puts_the_latest_first_without_duplicates_and_keeps_ten() {
        let mut s = State::default();
        for i in 0..12 {
            s.add_recent(Path::new(&format!("/d/{i}.dwg")), i);
        }
        s.add_recent(Path::new("/d/5.dwg"), 99);
        assert_eq!(s.recent.len(), RECENT_MAX);
        assert_eq!(s.recent[0], RecentDrawing { path: "/d/5.dwg".into(), opened: 99 });
        assert_eq!(s.recent.iter().filter(|r| r.path == Path::new("/d/5.dwg")).count(), 1);
        s.remove_recent(Path::new("/d/5.dwg"));
        assert!(s.recent.iter().all(|r| r.path != Path::new("/d/5.dwg")));
    }

    #[test]
    fn exported_bills_are_remembered_by_file_and_found_by_place() {
        let bill = |floor: &str, x: f64, file: &str| ExportedBill {
            floor: floor.into(),
            area: [x, 0.0, x + 100.0, 50.0],
            file: file.into(),
        };
        let mut bills = Vec::new();
        add_bill(&mut bills, bill("Ground", 0.0, "/p/D01 quantities Ground.xlsx"));
        add_bill(&mut bills, bill("First", 200.0, "/p/D01 quantities First.xlsx"));
        // The ground floor measured again, a little wider.
        assert_eq!(bill_of(&bills, [-5.0, -5.0, 105.0, 55.0]).map(|b| b.floor.as_str()), Some("Ground"));
        assert_eq!(bill_of(&bills, [210.0, 0.0, 290.0, 50.0]).map(|b| b.floor.as_str()), Some("First"));
        assert_eq!(bill_of(&bills, [500.0, 0.0, 600.0, 50.0]), None);
        // Exported again under another floor's name to the same file: one
        // entry for the file, now the newest.
        add_bill(&mut bills, bill("Ground floor", 0.0, "/p/D01 quantities Ground.xlsx"));
        assert_eq!(bills.len(), 2);
        assert_eq!(bills[0].floor, "Ground floor");
        // Exported later as "GF" to another file: that floor's name still
        // finds its own file.
        add_bill(&mut bills, bill("GF", 0.0, "/p/GF.xlsx"));
        assert_eq!(bill_of(&bills, [0.0, 0.0, 100.0, 50.0]).map(|b| b.floor.as_str()), Some("GF"));
        let named = |floor: &str| bill_named(&bills, [0.0, 0.0, 100.0, 50.0], floor).map(|b| b.file.clone());
        assert_eq!(named("Ground floor"), Some(PathBuf::from("/p/D01 quantities Ground.xlsx")));
        assert_eq!(named("First"), None);
        // Only the newest are kept.
        for i in 0..30 {
            add_bill(&mut bills, bill("F", 1000.0 * f64::from(i), &format!("/p/{i}.xlsx")));
        }
        assert_eq!(bills.len(), BILLS_MAX);
        assert_eq!(bills[0].file, PathBuf::from("/p/29.xlsx"));
        // A drawing without bills is written as before.
        let plain = serde_json::to_string(&DrawingMemory::default()).unwrap();
        assert!(!plain.contains("bills"), "{plain}");
        let with = DrawingMemory { bills, ..DrawingMemory::default() };
        let back: DrawingMemory = serde_json::from_str(&serde_json::to_string(&with).unwrap()).unwrap();
        assert_eq!(back, with);
    }

    #[test]
    fn font_folders_put_the_latest_first_without_duplicates() {
        let mut s = State::default();
        for i in 0..12 {
            s.add_font_dir(Path::new(&format!("/fonts/{i}")));
        }
        s.add_font_dir(Path::new("/fonts/5"));
        assert_eq!(s.font_dirs.len(), FONT_DIRS_MAX);
        assert_eq!(s.font_dirs[0], Path::new("/fonts/5"));
        assert_eq!(s.font_dirs.iter().filter(|d| *d == Path::new("/fonts/5")).count(), 1);
    }

    #[test]
    fn old_views_drop_off_but_room_setups_stay() {
        let mut s = State::default();
        let mut setup = etk_rooms::boq::Setup::default();
        setup.tags.push(etk_rooms::boq::Tag { number: "G-1".into(), name: String::new(), at: [0.0, 0.0] });
        s.remember(DrawingMemory { path: "/d/setup.dwg".into(), setup, ..DrawingMemory::default() });
        for i in 0..DRAWINGS_MAX + 5 {
            s.remember(DrawingMemory { path: format!("/d/{i}.dwg").into(), ..DrawingMemory::default() });
        }
        assert_eq!(s.drawings.len(), DRAWINGS_MAX + 1);
        assert!(s.memory(Path::new("/d/setup.dwg")).is_some(), "the oldest, but it holds a setup");
        assert!(s.memory(Path::new("/d/0.dwg")).is_none(), "the oldest plain one dropped off");
        assert!(s.memory(Path::new(&format!("/d/{}.dwg", DRAWINGS_MAX + 4))).is_some());
    }

    #[test]
    fn state_survives_a_round_trip_and_tolerates_missing_and_unknown_fields() {
        let mut s = State::default();
        s.theme = Some(ThemeChoice::Light);
        s.add_recent(Path::new("/d/a.dwg"), 1);
        s.add_font_dir(Path::new("/fonts"));
        s.remember(DrawingMemory {
            path: "/d/a.dwg".into(),
            view: Some(SavedView { center: [1.5, -2.0], scale: 0.25 }),
            layers: BTreeMap::from([("WALL".to_string(), false)]),
            setup: etk_rooms::boq::Setup { boundaries: vec![vec![[0.0, 0.0], [5.0, 0.0]]], ..Default::default() },
            bills: vec![ExportedBill {
                floor: "Ground".into(),
                area: [0.0, 0.0, 40.0, 30.0],
                file: "/d/a quantities Ground.xlsx".into(),
            }],
        });
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<State>(&json).unwrap(), s);

        let older: State = serde_json::from_str(r#"{"version":1,"theme":"dark","future":true}"#).unwrap();
        assert_eq!(older.theme, Some(ThemeChoice::Dark));
        assert!(older.layout.layers_open);
    }

    #[test]
    fn a_state_from_before_the_rooms_panel_shows_it_once() {
        let dir = std::env::temp_dir().join(format!("etk-persist-migrate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("state.json");
        // As the office trial's build left it: the bottom dock hidden, on Issues.
        let trial = r#"{"version":1,"layout":{"layers_open":true,"issues_open":false,"bottom_tab":1}}"#;
        std::fs::write(&file, trial).unwrap();
        let s = load(&file);
        assert!(s.layout.issues_open, "the bottom dock shows");
        assert_eq!(s.layout.bottom_tab, 0, "on Rooms");
        assert_eq!(s.version, VERSION);
        // Closed after that, it stays closed.
        let closed = State { layout: Layout { issues_open: false, ..Layout::default() }, ..State::default() };
        std::fs::write(&file, serde_json::to_vec(&closed).unwrap()).unwrap();
        assert_eq!(load(&file), closed);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[gpui_kit::test]
    fn changes_reach_the_disk_shortly_after_and_at_once_when_asked(cx: &mut gpui_kit::TestAppContext) {
        let dir = std::env::temp_dir().join(format!("etk-persist-save-{}", std::process::id()));
        let file = dir.join("state.json");
        cx.update(|cx| init_at(Some(file.clone()), cx));
        let on_disk = || load(&file);

        cx.update(|cx| update(cx, |s| s.add_recent(Path::new("/d/a.dwg"), 1)));
        cx.run_until_parked();
        assert!(on_disk().recent.is_empty(), "not written at once: changes come in bursts");
        cx.executor().advance_clock(SAVE_AFTER * 2);
        cx.run_until_parked();
        assert_eq!(on_disk().recent.len(), 1, "written half a second later");

        // Later changes are written too (each burst gets its own write).
        cx.update(|cx| update(cx, |s| s.session = Some("/d/a.dwg".into())));
        cx.executor().advance_clock(SAVE_AFTER * 2);
        cx.run_until_parked();
        assert_eq!(on_disk().session, Some(PathBuf::from("/d/a.dwg")));

        cx.update(|cx| {
            update(cx, |s| s.session = None);
            save_now(cx);
        });
        assert_eq!(on_disk().session, None, "save_now writes immediately");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn damaged_files_are_set_aside_not_lost() {
        let dir = std::env::temp_dir().join(format!("etk-persist-{}", std::process::id()));
        let file = dir.join("state.json");
        write_atomic(&file, b"{ not json").unwrap();
        assert_eq!(load(&file), State::default());
        assert!(file.with_extension("json.broken").exists());
        write_atomic(&file, br#"{"theme":"light"}"#).unwrap();
        assert_eq!(load(&file).theme, Some(ThemeChoice::Light));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
