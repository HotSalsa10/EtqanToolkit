//! The window's content (docs/DESIGN.md §5.1, §5.2a, §10): title bar with
//! menus, Layers and Sheets on the left, the canvas, Rooms and Issues at the
//! bottom and the status bar. Owns the open drawing and the work of opening one.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use etk_drawing::{Cancelled, Drawing, Stage};
use etk_viewport::CanvasStyle;
use futures::StreamExt as _;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IndexPath, Sizable as _, StyledExt as _, Theme, TitleBar, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    list::{List, ListState},
    menu::{AppMenuBar, ContextMenuExt as _, DropdownMenu as _, PopupMenu},
    notification::Notification,
    progress::Progress,
    resizable::{ResizableState, h_resizable, resizable_panel, v_resizable},
    tab::{Tab, TabBar},
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, ClipboardItem, Context, Div, Entity, ExternalPaths, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Pixels, Render,
    ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _, px,
};

use crate::actions::*;
use crate::canvas::{DrawingCanvas, focus_ring};
use crate::document::{DrawingDoc, LoadEvent, STAGES, file_name, font_dirs, overall_progress, start_load};
use crate::export::{Ask, NoBackup, Replaced, back_up, checklist, kept_lines, open_export_dialog, repeats_line};
use crate::format::{count, number, plural, units};
use crate::issues::{Effect, Issue, fonts_missing, issues, summary};
use crate::layers::LayerList;
use crate::persist::{self, DrawingMemory, Layout, Persist, RecentDrawing, same_path};
use crate::quantities::{ItemList, QUANTITY_W, UNIT_W};
use crate::recent::{RecentList, check_exist};
use crate::rooms::{
    AREA_W, ICON_W, NUMBER_W, NamesFrom, NamesItem, Outcome, PERIMETER_W, Painted, Picked, RoomList, RoomNamesMenu,
    Rooms, Row, SetupChanged, TYPE_W, TagAt, Tool, Typed, WALLS_W, export_name, names_items, short_layer, tnum,
    unit_label,
};
use crate::setup_file::{Take, ask_what_to_take, made_here, setup_name};
use crate::sheets::SheetList;
use crate::types::RoomTypes;

pub const APP_NAME: &str = "Etqan Toolkit";

/// Background work shows nothing for its first 300 ms (DESIGN §7).
const REVEAL_AFTER: Duration = Duration::from_millis(300);
/// What to do before detecting rooms (DESIGN §5.2a): drawings open with it.
const ROOMS_HINT: &str = "Zoom to one floor, with no other plan in view, then press Ctrl+R.";
/// The regions F6 and Shift+F6 move between (DESIGN §11), in order. The
/// right dock comes later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    MenuBar,
    LeftPanel,
    Drawing,
    BottomPanel,
}

/// Tabs of the bottom panel, by what is remembered (Issues was the second
/// before Quantities came). They show as Rooms, Quantities, Issues.
const ROOMS_TAB: usize = 0;
const ISSUES_TAB: usize = 1;
const QUANTITIES_TAB: usize = 2;
const BOTTOM_TABS: [usize; 3] = [ROOMS_TAB, QUANTITIES_TAB, ISSUES_TAB];
/// Tabs of the left panel.
const LAYERS_TAB: usize = 0;
const TYPES_TAB: usize = 2;

/// A drawing reopened at start-up counts as safe after this long on screen.
const RESTORE_SAFE_AFTER: Duration = Duration::from_secs(5);

struct Open {
    path: PathBuf,
    doc: Entity<DrawingDoc>,
    canvas: Entity<DrawingCanvas>,
    layers: Entity<ListState<LayerList>>,
    sheets: Entity<ListState<SheetList>>,
    rooms: Entity<Rooms>,
    room_list: Entity<ListState<RoomList>>,
    types: Entity<RoomTypes>,
    items: Entity<ListState<ItemList>>,
    issues: Vec<Issue>,
    summary: Option<String>,
    banner_dismissed: bool,
    /// The bills exported from the drawing, the newest first.
    bills: Vec<persist::ExportedBill>,
    _subscriptions: Vec<Subscription>,
}

struct Opening {
    path: PathBuf,
    stage: Stage,
    fraction: f32,
    /// Past `REVEAL_AFTER`: show the loading view.
    shown: bool,
    cancel: Arc<AtomicBool>,
    _load: Task<()>,
    _reveal: Task<()>,
}

struct Failure {
    path: PathBuf,
    reason: String,
    details: String,
    /// The file is gone, so the recent list can drop it.
    not_found: bool,
}

pub struct Workspace {
    focus: FocusHandle,
    /// One per region, on its container; not tab stops themselves.
    regions: [FocusHandle; 4],
    menu_bar: Entity<AppMenuBar>,
    open: Option<Open>,
    opening: Option<Opening>,
    failure: Option<Failure>,
    failure_details: bool,
    layers_open: bool,
    issues_open: bool,
    left_tab: usize,
    bottom_tab: usize,
    window_title: SharedString,
    recent: Entity<ListState<RecentList>>,
    /// The recent list as last shown, to refresh only on change.
    recent_seen: Vec<RecentDrawing>,
    columns: Entity<ResizableState>,
    rows: Entity<ResizableState>,
    /// Whether each dock (left, bottom) was on screen at the last render.
    docks_shown: (bool, bool),
    /// Each dock's size (left width, bottom height) when last on screen; a
    /// hidden dock keeps it for when it comes back.
    dock_sizes: (Option<f32>, Option<f32>),
    /// The drawing being reopened at start-up, until it proves safe.
    restoring: Option<PathBuf>,
    /// Reopening this drawing at the last start-up closed the app, so it was
    /// not reopened this time.
    skipped_restore: Option<PathBuf>,
    _restore_guard: Task<()>,
    _check_recent: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub fn new(menu_bar: Entity<AppMenuBar>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let layout = persist::state(cx).map(|s| s.layout.clone()).unwrap_or_default();
        let this = cx.weak_entity();
        let recent = cx.new(|cx| ListState::new(RecentList::new(this), window, cx));
        let regions: [FocusHandle; 4] = std::array::from_fn(|_| cx.focus_handle());
        let subscriptions = vec![
            cx.observe_global::<Theme>(|ws, cx| ws.apply_canvas_style(cx)),
            cx.observe_global::<Persist>(|ws, cx| ws.sync_recent(false, cx)),
            cx.observe_window_bounds(window, |_, window, cx| {
                let saved = persist::saved_window(window.window_bounds());
                persist::update(cx, |s| s.window = Some(saved));
            }),
            // Exit quits with the window open; closing the window releases
            // the workspace first. Either way, write what the user did.
            cx.on_app_quit(|ws, cx| {
                ws.remember(cx);
                persist::save_now(cx);
                async {}
            }),
            cx.on_release(|ws, cx| {
                ws.remember(cx);
                persist::save_now(cx);
            }),
            // Focus never goes nowhere: when what had it is gone (a dialog
            // opened from a menu gives focus back to the closed menu), it
            // goes to the drawing, or the start screen.
            cx.on_focus_lost(window, |ws, window, cx| ws.focus_region(Region::Drawing, window, cx)),
            // Rooms > Room names waits while the menu bar has focus (see
            // `sync_names_menu`); it catches up as focus leaves, or as the
            // window comes back (focus moves unannounced while it's inactive).
            cx.on_focus_out(&regions[Region::MenuBar as usize], window, |ws, _, window, cx| {
                ws.sync_names_menu(window, cx)
            }),
            cx.observe_window_activation(window, |ws, window, cx| ws.sync_names_menu(window, cx)),
        ];
        let mut ws = Self {
            focus,
            regions,
            menu_bar,
            open: None,
            opening: None,
            failure: None,
            failure_details: false,
            layers_open: layout.layers_open,
            issues_open: layout.issues_open,
            left_tab: layout.left_tab.min(TYPES_TAB),
            bottom_tab: layout.bottom_tab.min(QUANTITIES_TAB),
            window_title: SharedString::default(),
            recent,
            recent_seen: Vec::new(),
            columns: cx.new(|_| ResizableState::default()),
            rows: cx.new(|_| ResizableState::default()),
            docks_shown: (false, false),
            dock_sizes: (None, None),
            restoring: None,
            skipped_restore: None,
            _restore_guard: Task::ready(()),
            _check_recent: Task::ready(()),
            _subscriptions: subscriptions,
        };
        ws.sync_recent(true, cx);
        ws.focus_recent(window, cx);
        ws
    }

    /// In the empty state, focus starts on the most recent drawing, so Enter
    /// reopens it and the arrows move through the list.
    fn focus_recent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.recent.read(cx).delegate().is_empty() {
            window.focus(&self.focus, cx);
            return;
        }
        self.recent.update(cx, |l, cx| {
            if l.selected_index().is_none() {
                l.set_selected_index(Some(IndexPath::default()), window, cx);
            }
            l.focus(window, cx);
        });
    }

    fn region_handle(&self, region: Region) -> &FocusHandle {
        &self.regions[region as usize]
    }

    /// The region holding keyboard focus, if any.
    pub fn focused_region(&self, window: &Window, cx: &App) -> Option<Region> {
        [Region::MenuBar, Region::LeftPanel, Region::Drawing, Region::BottomPanel]
            .into_iter()
            .find(|r| self.region_handle(*r).contains_focused(window, cx))
    }

    /// Regions on screen, in F6 order.
    fn visible_regions(&self) -> Vec<Region> {
        let mut regions = vec![Region::MenuBar];
        if self.layers_open {
            regions.push(Region::LeftPanel);
        }
        regions.push(Region::Drawing);
        if self.open.is_some() && self.issues_open {
            regions.push(Region::BottomPanel);
        }
        regions
    }

    /// F6 and Shift+F6. From outside every region, both go to the drawing.
    fn cycle_regions(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let regions = self.visible_regions();
        let n = regions.len();
        let next = match self.focused_region(window, cx).and_then(|r| regions.iter().position(|x| *x == r)) {
            Some(i) if forward => regions[(i + 1) % n],
            Some(i) => regions[(i + n - 1) % n],
            None => Region::Drawing,
        };
        self.focus_region(next, window, cx);
    }

    /// Focus the region's main control: the drawing, the active list, or
    /// else its first focusable control.
    pub fn focus_region(&mut self, region: Region, window: &mut Window, cx: &mut Context<Self>) {
        match (region, &self.open) {
            (Region::Drawing, Some(open)) if self.opening.is_none() => {
                return window.focus(&open.canvas.focus_handle(cx), cx);
            }
            (Region::Drawing, None)
                if self.opening.is_none() && self.failure.is_none() && !self.recent_seen.is_empty() =>
            {
                return self.focus_recent(window, cx);
            }
            (Region::LeftPanel, Some(open)) if self.opening.is_none() => {
                return match self.left_tab {
                    LAYERS_TAB => open.layers.update(cx, |l, cx| l.focus(window, cx)),
                    TYPES_TAB if !open.rooms.read(cx).setup().types.is_empty() => {
                        open.types.read(cx).list().update(cx, |l, cx| l.focus(window, cx))
                    }
                    TYPES_TAB => {}
                    _ => open.sheets.update(cx, |l, cx| l.focus(window, cx)),
                };
            }
            (Region::BottomPanel, Some(open))
                if self.bottom_tab == QUANTITIES_TAB && !open.rooms.read(cx).takeoff().lines.is_empty() =>
            {
                return open.items.update(cx, |l, cx| {
                    if l.selected_index().is_none() {
                        l.set_selected_index(Some(IndexPath::new(0)), window, cx);
                    }
                    l.focus(window, cx)
                });
            }
            (Region::BottomPanel, Some(open))
                if self.bottom_tab == ROOMS_TAB && open.rooms.read(cx).measured().is_some_and(|m| m.shows_rows()) =>
            {
                return open.room_list.update(cx, |l, cx| {
                    if l.selected_index().is_none() {
                        l.set_selected_index(Some(IndexPath::new(0)), window, cx);
                    }
                    l.focus(window, cx)
                });
            }
            _ => {}
        }
        // The container is in the tab order (not as a stop), so the next stop
        // after it is the region's first control.
        let container = self.region_handle(region).clone();
        window.focus(&container, cx);
        window.focus_next(cx);
        if !container.contains_focused(window, cx) {
            window.focus(&container, cx);
        }
    }

    /// Esc, when nothing closer used it: back to the drawing.
    fn focus_drawing(&mut self, _: &FocusDrawing, window: &mut Window, cx: &mut Context<Self>) {
        if self.focused_region(window, cx) != Some(Region::Drawing) {
            self.focus_region(Region::Drawing, window, cx);
        }
    }

    /// Reopen the drawing that was open when the app last quit (DESIGN §6.5),
    /// unless doing so closed the app last time.
    pub fn restore_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = persist::state(cx) else { return };
        let Some(path) = state.session.clone() else { return };
        if state.restoring.as_ref().is_some_and(|r| same_path(r, &path)) {
            self.skipped_restore = Some(path);
            persist::update(cx, |s| {
                s.restoring = None;
                s.session = None;
            });
            persist::save_now(cx);
            cx.notify();
            return;
        }
        // Written before opening: if this drawing takes the app down, the
        // next start sees the mark and does not try again.
        persist::update(cx, |s| s.restoring = Some(path.clone()));
        persist::save_now(cx);
        self.open_path(path.clone(), window, cx);
        self.restoring = Some(path);
    }

    /// Stop treating the drawing being opened as the restored session.
    fn end_restore(&mut self, cx: &mut Context<Self>) {
        if self.restoring.take().is_some() {
            persist::update(cx, |s| s.restoring = None);
        }
    }

    /// Refresh the recent list when the remembered one changed (or always,
    /// with `force`, so "5 minutes ago" stays true), then check off the UI
    /// thread which files still exist.
    fn sync_recent(&mut self, force: bool, cx: &mut Context<Self>) {
        let recent = persist::state(cx).map(|s| s.recent.clone()).unwrap_or_default();
        if !force && recent == self.recent_seen {
            return;
        }
        let paths: Vec<PathBuf> = recent.iter().map(|r| r.path.clone()).collect();
        self.recent.update(cx, |l, cx| {
            l.delegate_mut().set_recent(&recent);
            cx.notify();
        });
        self.recent_seen = recent;
        self._check_recent = cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async move { check_exist(paths) }).await;
            let _ = this.update(cx, |ws, cx| {
                ws.recent.update(cx, |l, cx| {
                    l.delegate_mut().set_exists(&found);
                    cx.notify();
                })
            });
        });
        cx.notify();
    }

    /// Store what the user did to the open drawing (view, layer changes) and
    /// the dock layout.
    fn remember(&self, cx: &mut App) {
        let layout = self.layout(cx);
        let memory = self.open.as_ref().map(|open| DrawingMemory {
            path: open.path.clone(),
            view: open.canvas.read(cx).saved_view(),
            layers: open.doc.read(cx).layer_changes(),
            setup: open.rooms.read(cx).setup().clone(),
            bills: open.bills.clone(),
        });
        persist::update(cx, |s| {
            s.layout = layout;
            if let Some(memory) = memory {
                s.remember(memory);
            }
        });
    }

    fn layout(&self, cx: &App) -> Layout {
        let mut layout = persist::state(cx).map(|s| s.layout.clone()).unwrap_or_default();
        layout.layers_open = self.layers_open;
        layout.issues_open = self.issues_open;
        layout.left_tab = self.left_tab;
        layout.bottom_tab = self.bottom_tab;
        // Docks that were never on screen keep their last saved size.
        if let Some(w) = self.dock_sizes.0 {
            layout.left_width = Some(w);
        }
        if let Some(h) = self.dock_sizes.1 {
            layout.bottom_height = Some(h);
        }
        layout
    }

    fn canvas_style(cx: &App) -> CanvasStyle {
        crate::canvas::canvas_style(cx)
    }

    fn apply_canvas_style(&mut self, cx: &mut Context<Self>) {
        let style = Self::canvas_style(cx);
        if let Some(open) = &self.open {
            open.canvas.update(cx, |c, cx| c.set_style(style, cx));
            open.layers.update(cx, |l, cx| {
                l.delegate_mut().set_style(style);
                cx.notify();
            });
        }
    }

    /// Open a drawing chosen by the user, a dropped file or a command-line path.
    pub fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // Remembered paths must not depend on the folder the app started in.
        let path = std::path::absolute(&path).unwrap_or(path);
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dwg")) {
            self.failure = Some(Failure {
                reason: "Only .dwg files can be opened.".into(),
                details: path.display().to_string(),
                path,
                not_found: false,
            });
            cx.notify();
            return;
        }
        self.cancel_open(cx);
        self.failure = None;
        let cancel = Arc::new(AtomicBool::new(false));
        let chosen = persist::state(cx).map(|s| s.font_dirs.clone()).unwrap_or_default();
        let mut events = start_load(path.clone(), font_dirs(&chosen), cancel.clone());
        let token = cancel.clone();
        let load = cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = events.next().await {
                let done = matches!(event, LoadEvent::Done(_));
                let alive = this.update_in(cx, |ws, window, cx| ws.on_load_event(&token, event, window, cx));
                if done || alive.is_err() {
                    break;
                }
            }
        });
        let token = cancel.clone();
        let reveal = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REVEAL_AFTER).await;
            let _ = this.update(cx, |ws, cx| {
                if let Some(o) = ws.opening.as_mut().filter(|o| Arc::ptr_eq(&o.cancel, &token)) {
                    o.shown = true;
                    cx.notify();
                }
            });
        });
        self.opening = Some(Opening {
            path,
            stage: Stage::Reading,
            fraction: 0.0,
            shown: false,
            cancel,
            _load: load,
            _reveal: reveal,
        });
        cx.notify();
    }

    fn cancel_open(&mut self, cx: &mut Context<Self>) {
        if let Some(o) = self.opening.take() {
            o.cancel.store(true, Ordering::Relaxed);
            self.end_restore(cx);
            cx.notify();
        }
    }

    fn on_load_event(
        &mut self,
        token: &Arc<AtomicBool>,
        event: LoadEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Events from a cancelled or replaced opening are dropped.
        let Some(opening) = self.opening.as_mut().filter(|o| Arc::ptr_eq(&o.cancel, token)) else {
            return;
        };
        match event {
            LoadEvent::Progress(stage, fraction) => {
                opening.stage = stage;
                opening.fraction = fraction;
                cx.notify();
            }
            LoadEvent::Done(result) => {
                let path = opening.path.clone();
                self.opening = None;
                match result {
                    Ok(drawing) => self.show_drawing(path, drawing, window, cx),
                    Err(e) if e.is::<Cancelled>() => {}
                    Err(e) => {
                        let not_found = io_error(&e).is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound);
                        let was_restoring = self.restoring.is_some();
                        if was_restoring {
                            self.end_restore(cx);
                            persist::update(cx, |s| s.session = None);
                        }
                        // A last-session drawing that is gone just leaves the
                        // start screen, where the recent list says "Not found".
                        if !(was_restoring && not_found) {
                            self.failure = Some(Failure {
                                reason: explain(&e, &path),
                                details: format!("{e:#}"),
                                path,
                                not_found,
                            });
                            self.failure_details = false;
                        }
                    }
                }
                cx.notify();
            }
        }
    }

    /// Show a drawing that is already loaded (tests, and drawings made in code).
    pub fn open_drawing(&mut self, drawing: Drawing, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_open(cx);
        self.failure = None;
        self.show_drawing(drawing.path.clone(), drawing, window, cx);
    }

    /// Whether a layer of the open drawing is on.
    pub fn is_layer_on(&self, layer: usize, cx: &App) -> Option<bool> {
        self.open.as_ref()?.doc.read(cx).visible().get(layer).copied()
    }

    fn show_drawing(&mut self, path: PathBuf, drawing: Drawing, window: &mut Window, cx: &mut Context<Self>) {
        // Keep what the user did to the drawing being replaced.
        self.remember(cx);
        let memory = persist::state(cx).and_then(|s| s.memory(&path)).cloned().unwrap_or_default();
        let style = Self::canvas_style(cx);
        let found_issues = issues(&drawing);
        let found_summary = summary(&drawing);
        let doc = cx.new(|_| DrawingDoc::new(drawing, &memory.layers));
        let latest = doc.read(cx).latest();
        let rooms = cx.new(|_| Rooms::new(memory.setup.clone(), latest));
        let canvas = cx.new(|cx| DrawingCanvas::new(doc.clone(), rooms.clone(), style, memory.view, cx));
        let room_list = cx.new(|cx| ListState::new(RoomList::new(rooms.clone(), &canvas), window, cx));
        let types = cx.new(|cx| RoomTypes::new(rooms.clone(), window, cx));
        let items = cx.new(|cx| ListState::new(ItemList::new(rooms.clone(), &canvas), window, cx));
        let layer_list = LayerList::new(doc.clone(), style, cx);
        let layers = cx.new(|cx| ListState::new(layer_list, window, cx).searchable(true));
        let sheet_list = SheetList::new(doc.read(cx).drawing(), &canvas);
        let sheets = cx.new(|cx| ListState::new(sheet_list, window, cx).searchable(true));
        let subscriptions = vec![
            // The status bar shows the canvas's cursor and zoom.
            cx.observe(&canvas, |_, _, cx| cx.notify()),
            cx.observe(&doc, {
                let layers = layers.clone();
                move |_, _, cx| {
                    layers.update(cx, |_, cx| cx.notify());
                    cx.notify();
                }
            }),
            // The panel and status bar show the rooms and the running detection.
            cx.observe_in(&rooms, window, {
                let (room_list, items) = (room_list.clone(), items.clone());
                move |ws, _, window, cx| {
                    room_list.update(cx, |_, cx| cx.notify());
                    items.update(cx, |_, cx| cx.notify());
                    ws.sync_names_menu(window, cx);
                    cx.notify();
                }
            }),
            // The setup is saved as it changes; boundaries and tags change
            // the rooms, found again where they last were.
            cx.subscribe_in(&rooms, window, |ws, rooms, SetupChanged { replan }, window, cx| {
                ws.remember(cx);
                if *replan && let Some(area) = rooms.read(cx).area() {
                    ws.start_detection(area, window, cx);
                }
            }),
            cx.subscribe_in(&rooms, window, |_, rooms, TagAt(at), window, cx| {
                crate::rooms::open_tag_dialog(rooms.clone(), *at, window, cx);
            }),
            // A room picked on the plan is selected in the table and scrolled to.
            cx.subscribe_in(&rooms, window, {
                let room_list = room_list.clone();
                move |ws, _, Picked(row), window, cx| {
                    let Some(row) = *row else {
                        // A click outside every room clears the table too.
                        room_list.update(cx, |l, cx| l.set_selected_index(None, window, cx));
                        return;
                    };
                    ws.issues_open = true;
                    ws.bottom_tab = ROOMS_TAB;
                    room_list.update(cx, |l, cx| {
                        l.set_selected_index(Some(IndexPath::new(row)), window, cx);
                        l.scroll_to_item(IndexPath::new(row), ScrollStrategy::Nearest, window, cx);
                    });
                    cx.notify();
                }
            }),
        ];
        window.focus(&canvas.focus_handle(cx), cx);
        let now = chrono::Utc::now().timestamp();
        persist::update(cx, |s| {
            s.add_recent(&path, now);
            s.session = Some(path.clone());
        });
        if self.restoring.as_ref().is_some_and(|r| same_path(r, &path)) {
            // Reopened; it counts as safe once it has been on screen a while.
            self._restore_guard = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(RESTORE_SAFE_AFTER).await;
                let _ = this.update(cx, |ws, cx| ws.end_restore(cx));
            });
        }
        self.open = Some(Open {
            path,
            doc,
            canvas,
            layers,
            sheets,
            rooms,
            room_list,
            types,
            items,
            issues: found_issues,
            summary: found_summary,
            banner_dismissed: false,
            bills: memory.bills,
            _subscriptions: subscriptions,
        });
        self.sync_names_menu(window, cx);
        cx.notify();
    }

    fn prompt_open(&mut self, _: &OpenDrawing, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open drawing".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = paths.await
                && let Some(path) = paths.pop()
            {
                let _ = this.update_in(cx, |ws, window, cx| ws.open_path(path, window, cx));
            }
        })
        .detach();
    }

    /// File > Choose fonts folder…
    fn choose_fonts_folder(&mut self, _: &ChooseFontsFolder, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose fonts folder".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = paths.await
                && let Some(dir) = paths.pop()
            {
                let _ = this.update_in(cx, |ws, window, cx| ws.add_fonts_folder(dir, window, cx));
            }
        })
        .detach();
    }

    /// Use the SHX fonts in `dir` (and its subfolders). If the open drawing
    /// misses fonts that are there, it reopens with them, keeping its view
    /// and layers. If it misses fonts and none are there, the folder isn't
    /// kept, and a notification says so.
    fn add_fonts_folder(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let missing = self.open.as_ref().map(|o| o.doc.read(cx).drawing().report.missing_fonts.clone());
        let missing = missing.unwrap_or_default();
        let look = cx.background_spawn({
            let dir = dir.clone();
            async move { (etk_drawing::fonts::found_in(&dir, &missing).len(), missing.len()) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let (found, missing) = look.await;
            let _ = this.update_in(cx, |ws, window, cx| ws.use_fonts_folder(dir, found, missing, window, cx));
        })
        .detach();
    }

    fn use_fonts_folder(
        &mut self,
        dir: PathBuf,
        found: usize,
        missing: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // One notification about fonts at a time.
        struct FontsNote;
        if missing > 0 && found == 0 {
            let note = format!("None of the missing fonts are in {}.", dir.display());
            window.push_notification(Notification::warning(note).id::<FontsNote>(), cx);
            return;
        }
        persist::update(cx, |s| s.add_font_dir(&dir));
        match self.open.as_ref() {
            // Reopening shows the result: fewer issues, real letters.
            Some(open) if missing > 0 => self.open_path(open.path.clone(), window, cx),
            _ => {
                let note = format!("Fonts in {} will be used for the drawings you open.", dir.display());
                window.push_notification(Notification::info(note).id::<FontsNote>(), cx);
            }
        }
    }

    fn close(&mut self, _: &CloseDrawing, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_open(cx);
        self.remember(cx);
        persist::update(cx, |s| s.session = None);
        self.open = None;
        self.sync_names_menu(window, cx);
        self.failure = None;
        self.sync_recent(true, cx);
        self.focus_recent(window, cx);
        cx.notify();
    }

    fn open_recent(&mut self, action: &OpenRecent, window: &mut Window, cx: &mut Context<Self>) {
        self.open_path(action.path.clone(), window, cx);
    }

    fn reset_layout(&mut self, _: &ResetLayout, _: &mut Window, cx: &mut Context<Self>) {
        let layout = Layout::default();
        self.layers_open = layout.layers_open;
        self.issues_open = layout.issues_open;
        self.left_tab = layout.left_tab;
        self.bottom_tab = layout.bottom_tab;
        // Fresh split states take the panels' starting sizes again.
        self.columns = cx.new(|_| ResizableState::default());
        self.rows = cx.new(|_| ResizableState::default());
        self.dock_sizes = (None, None);
        persist::update(cx, |s| s.layout = Layout::default());
        cx.notify();
    }

    /// Rooms > Detect rooms in view (Ctrl+R): measure the rooms of what is on
    /// screen, off the UI thread, and show them in the Rooms panel. A closed
    /// panel opens below the plan, which then shows less of it, around its
    /// centre: only what stays in view is measured (DESIGN §5.2a).
    fn detect_rooms(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let covered = if self.issues_open { px(0.) } else { self.bottom_height(window, cx) };
        let Some(area) = open.canvas.read(cx).view_rect_less(covered) else { return };
        self.start_detection(area, window, cx);
    }

    /// The bottom dock's height when it shows: as last on screen, else as
    /// remembered, within its limits and 60% of the window (DESIGN §5.3).
    fn bottom_height(&self, window: &Window, cx: &App) -> Pixels {
        let r = f32::from(window.rem_size());
        let saved = persist::state(cx).and_then(|s| s.layout.bottom_height);
        let most = (60.0 * r).min(f32::from(window.viewport_size().height) * 0.6).max(8.0 * r);
        px(self.dock_sizes.1.or(saved).unwrap_or(16.0 * r).clamp(8.0 * r, most))
    }

    fn start_detection(&mut self, area: etk_drawing::Rect, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let drawing = open.doc.read(cx).drawing().clone();
        open.room_list.update(cx, |l, cx| l.set_selected_index(None, window, cx));
        open.rooms.update(cx, |r, cx| r.detect(drawing, area, cx));
        self.issues_open = true;
        if self.bottom_tab == ISSUES_TAB {
            self.bottom_tab = ROOMS_TAB;
        }
        cx.notify();
    }

    /// Rooms > Draw boundary or Add room tag: start the tool on the plan,
    /// which takes the keys (Enter, Backspace, Esc).
    fn start_tool(&mut self, tool: Tool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        open.rooms.update(cx, |r, cx| r.start_tool(tool, cx));
        window.focus(&open.canvas.focus_handle(cx), cx);
    }

    /// Rooms > Give rooms a type: the type selected in Room types, else the
    /// first, which the tab then shows selected (DESIGN §5.2d).
    fn give_rooms_type(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let rooms = open.rooms.read(cx);
        let ix = rooms.selected_type().unwrap_or(0);
        let Some(name) = rooms.setup().types.get(ix).map(|t| t.name.clone()) else { return };
        open.rooms.update(cx, |r, cx| r.select_type(Some(ix), cx));
        self.layers_open = true;
        self.left_tab = TYPES_TAB;
        self.start_tool(Tool::Paint { name, last: None }, window, cx);
        cx.notify();
    }

    /// Rooms > Add room type: in the Room types tab.
    fn add_room_type(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        self.layers_open = true;
        self.left_tab = TYPES_TAB;
        open.types.update(cx, |t, cx| t.add_type(window, cx));
        cx.notify();
    }

    /// What Undo takes back: the latest change, to layers or to rooms.
    fn undo_target(&self, cx: &App) -> Option<UndoTarget> {
        let open = self.open.as_ref()?;
        match (open.doc.read(cx).undo_step(), open.rooms.read(cx).undo_step()) {
            (Some(a), Some(b)) if a > b => Some(UndoTarget::Layers),
            (_, Some(_)) => Some(UndoTarget::Rooms),
            (Some(_), None) => Some(UndoTarget::Layers),
            (None, None) => None,
        }
    }

    /// What Redo puts back: the change undone last, the earliest of the two.
    fn redo_target(&self, cx: &App) -> Option<UndoTarget> {
        let open = self.open.as_ref()?;
        match (open.doc.read(cx).redo_step(), open.rooms.read(cx).redo_step()) {
            (Some(a), Some(b)) if a < b => Some(UndoTarget::Layers),
            (_, Some(_)) => Some(UndoTarget::Rooms),
            (Some(_), None) => Some(UndoTarget::Layers),
            (None, None) => None,
        }
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        match self.undo_target(cx) {
            Some(UndoTarget::Layers) => open.doc.update(cx, |d, cx| d.undo(cx)),
            Some(UndoTarget::Rooms) => open.rooms.update(cx, |r, cx| r.undo(cx)),
            None => {}
        }
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        match self.redo_target(cx) {
            Some(UndoTarget::Layers) => open.doc.update(cx, |d, cx| d.redo(cx)),
            Some(UndoTarget::Rooms) => open.rooms.update(cx, |r, cx| r.redo(cx)),
            None => {}
        }
    }

    /// Rooms > Drawing unit: measure in this unit (`None`: guess it), again
    /// where the last detection looked.
    fn set_rooms_unit(&mut self, unit: Option<f64>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let area = open.rooms.read(cx).area();
        open.rooms.update(cx, |r, cx| r.set_unit(unit, cx));
        if let Some(area) = area {
            self.start_detection(area, window, cx);
        }
    }

    /// Rooms > Room names: read them from `layer`, or find them (`None`). One
    /// undo step; the rooms are detected again where they last were.
    fn read_room_names(&mut self, layer: Option<String>, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        open.rooms.update(cx, |r, cx| r.set_names_layer(layer, cx));
    }

    /// What Rooms > Room names lists, for the app's menus: the open
    /// drawing's choice and the layers with room names in its last view.
    /// Not while the menu bar has focus: the app rebuilds its menus on a
    /// change, and gpui-kit's `AppMenuBar::reload` closes the open menu and
    /// drops focus. Background work would close a menu under the pointer.
    fn sync_names_menu(&self, window: &Window, cx: &mut App) {
        if self.region_handle(Region::MenuBar).contains_focused(window, cx) {
            return;
        }
        let menu = match &self.open {
            Some(open) => {
                let rooms = open.rooms.read(cx);
                RoomNamesMenu {
                    chosen: rooms.setup().names_layer.clone(),
                    layers: rooms.name_layers().map(<[_]>::to_vec),
                    finding: rooms.finding_name_layers(),
                }
            }
            None => RoomNamesMenu::default(),
        };
        if cx.try_global::<RoomNamesMenu>() != Some(&menu) {
            cx.set_global(menu);
        }
    }

    /// Rooms > Export rooms to Excel… (Ctrl+Shift+E). A bill first asks for
    /// its floor and lists what to check (DESIGN §5.2f, §8). Rooms alone go
    /// straight to the save dialog, unless room numbers repeat (§5.2a).
    /// Frames the next opening to check with 4 m of plan around it, enough
    /// to see the rooms either side (DESIGN §5.2g).
    fn next_room_check(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let Some(([a, b], unit_m)) = open.rooms.update(cx, |rooms, cx| rooms.next_check(cx)) else { return };
        let pad = 4.0 / unit_m;
        let framed = etk_drawing::Rect::new(
            [a[0].min(b[0]) - pad, a[1].min(b[1]) - pad],
            [a[0].max(b[0]) + pad, a[1].max(b[1]) + pad],
        );
        open.canvas.update(cx, |canvas, cx| canvas.zoom_to(framed, cx));
    }

    fn export_rooms(&mut self, _: &ExportRooms, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let rooms = open.rooms.read(cx);
        let ask = match rooms.measured() {
            Some(m) if rooms.has_types_in_use() => Some(Ask {
                lines: checklist(&m.found, &m.repeated, rooms.setup(), rooms.takeoff()),
                // The name this floor was last exported under.
                floor: Some(persist::bill_of(&open.bills, area_of(m)).map(|b| b.floor.clone()).unwrap_or_default()),
                repeats: !m.repeated.is_empty(),
                import: rooms.setup().item_list.is_none(),
            }),
            Some(m) if !m.repeated.is_empty() => Some(Ask {
                lines: repeats_line(&m.repeated).into_iter().collect(),
                floor: None,
                repeats: true,
                import: false,
            }),
            _ => None,
        };
        let Some(ask) = ask else {
            self.choose_export_file(String::new(), window, cx);
            return;
        };
        let ws = cx.weak_entity();
        let export = move |floor: String, window: &mut Window, cx: &mut App| {
            let _ = ws.update(cx, |ws, cx| ws.choose_export_file(floor, window, cx));
        };
        open_export_dialog(ask, export, window, cx);
    }

    /// The save dialog for the export. A bill's file is named after its
    /// floor and proposed beside the drawing; a floor exported before, under
    /// the same name, goes where it went then, so what was typed in that
    /// file is kept.
    fn choose_export_file(&mut self, floor: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let rooms = open.rooms.read(cx);
        let bill = rooms.has_types_in_use();
        let before = rooms
            .measured()
            .filter(|_| bill)
            .and_then(|m| persist::bill_named(&open.bills, area_of(m), &floor))
            .and_then(|b| {
                Some((b.file.parent().filter(|dir| dir.is_dir())?.to_path_buf(), file_name(&b.file).to_string()))
            });
        let (dir, name) = before.unwrap_or_else(|| export_name(&open.path, bill, &floor));
        let chosen = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(path))) = chosen.await {
                let _ = this.update_in(cx, |ws, window, cx| ws.export_to(path, floor, window, cx));
            }
        })
        .detach();
    }

    /// A bill of `drawing` was exported: remember it, if the drawing is
    /// still the one open.
    fn exported_bill(&mut self, drawing: &Path, bill: persist::ExportedBill, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        if same_path(&open.path, drawing) {
            persist::add_bill(&mut open.bills, bill);
            self.remember(cx);
        }
    }

    /// Write the measured rooms to `path`, a bill for no floor in
    /// particular.
    pub fn export_rooms_to(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.export_to(path, String::new(), window, cx);
    }

    /// Write the measured rooms to `path` off the UI thread, then say where
    /// they went (or why they didn't). `floor` is the bill's, or empty.
    fn export_to(&mut self, path: PathBuf, floor: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let rooms = open.rooms.read(cx);
        let Some(outcome) = rooms.outcome().cloned() else { return };
        // With room types in use, the bill of quantities; else the rooms.
        let setup = rooms.has_types_in_use().then(|| rooms.setup().clone());
        let source = file_name(&open.path).to_string();
        // On the bill's source line and footer, so printed copies can be
        // told apart.
        let now = chrono::Local::now();
        let date = now.format("%Y-%m-%d %H:%M").to_string();
        // In the name of the copy made of a file this export replaces.
        let stamp = now.format("%Y-%m-%d %H%M%S").to_string();
        let backups = persist::backups_dir(cx);
        // A new file starts from the drawing's last bill that can be read:
        // its prices at least, typed once for every floor.
        let others: Vec<PathBuf> =
            open.bills.iter().map(|b| b.file.clone()).filter(|file| !persist::same_path(file, &path)).collect();
        let drawing = open.path.clone();
        let write = cx.background_spawn({
            let path = path.clone();
            let floor = floor.clone();
            async move {
                // Rooms detected again while the save dialog was open can be none.
                let m = match &*outcome {
                    Outcome::Measured(m) if !m.found.rooms.is_empty() => m,
                    _ => return Err(anyhow::anyhow!("no rooms were measured")),
                };
                let area = area_of(m);
                let mut replaced = Replaced::default();
                // What the engineer typed in the bill being replaced stays
                // in the new one (ADR-0007).
                let old = std::fs::read(&path).ok();
                let mut previous = etk_rooms::bill::Previous::default();
                let read = |bytes: &[u8]| {
                    let mut book = etk_rooms::xlsx_read::open(bytes)?;
                    etk_rooms::previous::OldBill::read(&mut book)
                };
                if setup.is_some() {
                    match old.as_deref().map(read) {
                        Some(Ok(Some(bill))) => {
                            let (typed, kept) = bill.kept_for(&source, Some(area));
                            (previous, replaced.kept) = (typed, Some(kept));
                        }
                        // Not one of the app's bills: nothing typed in it is
                        // this bill's.
                        Some(Ok(None)) => {}
                        Some(Err(why)) => replaced.unreadable = Some(why.to_string()),
                        None => {
                            let last =
                                others.iter().find_map(|last| Some((last, read(&std::fs::read(last).ok()?).ok()??)));
                            if let Some((last, bill)) = last {
                                let (typed, kept) = bill.kept_for(&source, Some(area));
                                (previous, replaced.kept) = (typed, Some(kept));
                                replaced.last = Some(file_name(last).to_string());
                            }
                        }
                    }
                }
                // Whatever is there is copied first, and without the copy
                // nothing is written. A read-only file is refused below.
                let read_only = std::fs::metadata(&path).is_ok_and(|m| m.permissions().readonly());
                if let (Some(_), Some(dir), false) = (&old, &backups, read_only) {
                    let copy = back_up(&path, dir, &stamp).map_err(|e| NoBackup(e.to_string()))?;
                    replaced.backup = Some(copy);
                }
                match setup {
                    Some(setup) => {
                        let options = etk_rooms::bill::Options {
                            source: &source,
                            floor: &floor,
                            date: Some(&date),
                            repeats: &m.repeated,
                            area: Some(area),
                            from_other_bill: replaced.last.is_some(),
                            ..Default::default()
                        };
                        replaced.carried =
                            etk_rooms::xlsx::write_bill(&m.found, &m.labels, &setup, &previous, &options, &path)?;
                        Ok((replaced, Some(area)))
                    }
                    None => {
                        etk_rooms::xlsx::write(&m.found, &m.labels, &m.repeated, &source, &path)?;
                        Ok((replaced, None))
                    }
                }
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result: anyhow::Result<(Replaced, Option<[f64; 4]>)> = write.await;
            // A bill is remembered with its drawing: its floor's name and
            // where it went, for the next export of that floor.
            let result = result.map(|(replaced, bill)| {
                if let Some(area) = bill {
                    let bill = persist::ExportedBill { floor: floor.clone(), area, file: path.clone() };
                    let _ = this.update(cx, |ws, cx| ws.exported_bill(&drawing, bill, cx));
                }
                replaced
            });
            let _ = cx.update(|window, cx| {
                // One notification about exports at a time.
                struct ExportNote;
                let name = file_name(&path);
                let note = match result {
                    Ok(replaced) => {
                        // The workbook opens in Excel from here; its folder
                        // is one more click away. Under it, what was kept
                        // of the file it replaced, and what wasn't.
                        let folder = path.clone();
                        let lines = kept_lines(&replaced);
                        let lost = !matches!(replaced.kept, None | Some(etk_rooms::previous::Kept::All))
                            || !replaced.carried.unmatched.is_empty()
                            || replaced.unreadable.is_some();
                        let old_copy = replaced.backup.filter(|_| lost);
                        Notification::success(format!("Exported to {name}"))
                            .id::<ExportNote>()
                            .action(move |_, _, _| {
                                let path = path.clone();
                                Button::new("open-export")
                                    .small()
                                    .label("Open")
                                    .on_click(move |_, _, cx| cx.open_with_system(&path))
                            })
                            .content(move |_, _, _| {
                                let path = folder.clone();
                                let said: SharedString = lines.join(" ").into();
                                v_flex()
                                    .gap_1()
                                    .when(!lines.is_empty(), |this| {
                                        this.child(
                                            v_flex()
                                                .id("export-kept")
                                                .test_support()
                                                .aria_label(said)
                                                .gap_1()
                                                .text_sm()
                                                .children(lines.iter().map(|line| div().child(crate::format::ltr(line)))),
                                        )
                                    })
                                    .child(
                                        h_flex()
                                            .gap_3()
                                            .child(
                                                Button::new("show-in-folder")
                                                    .small()
                                                    .link()
                                                    .label("Show in folder")
                                                    .on_click(move |_, _, cx| cx.reveal_path(&path)),
                                            )
                                            .when_some(old_copy.clone(), |this, copy| {
                                                this.child(
                                                    Button::new("show-old-copy")
                                                        .small()
                                                        .link()
                                                        .label("Show old copy")
                                                        .on_click(move |_, _, cx| cx.reveal_path(&copy)),
                                                )
                                            }),
                                    )
                                    .into_any_element()
                            })
                    }
                    Err(e) if e.downcast_ref::<NoBackup>().is_some() => {
                        Notification::error(format!("Couldn't replace {name}: {e}. Nothing was changed."))
                            .id::<ExportNote>()
                    }
                    // A file someone marked read-only is never replaced.
                    Err(e) if e.downcast_ref::<etk_rooms::xlsx::ReadOnly>().is_some() => Notification::error(format!(
                        "Couldn't save {name}: the file is marked read-only. Export under another name, or clear Read-only in the file's properties."
                    ))
                    .id::<ExportNote>(),
                    Err(e) => Notification::error(format!(
                        "Couldn't save {name}: {}. If it is open in Excel, close it and export again.",
                        e.root_cause()
                    ))
                    .id::<ExportNote>(),
                };
                window.push_notification(note, cx);
            });
        })
        .detach();
    }

    /// Rooms > Save room setup…: choose where, beside the drawing by
    /// default (DESIGN §5.2c).
    fn save_room_setup(&mut self, _: &SaveRoomSetup, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        if *open.rooms.read(cx).setup() == etk_rooms::boq::Setup::default() {
            let note =
                format!("Nothing to save yet: {} has no boundaries, room tags or room types.", file_name(&open.path));
            window.push_notification(Notification::info(note).id::<SetupNote>(), cx);
            return;
        }
        let (dir, name) = setup_name(&open.path);
        let chosen = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(path))) = chosen.await {
                let _ = this.update_in(cx, |ws, window, cx| ws.save_room_setup_to(path, window, cx));
            }
        })
        .detach();
    }

    /// Write the drawing's room setup to `path`, with the drawing's name,
    /// off the UI thread.
    pub fn save_room_setup_to(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let saved = etk_rooms::boq::Saved {
            setup: open.rooms.read(cx).setup().clone(),
            drawing: Some(file_name(&open.path).to_string()),
        };
        let write = cx.background_spawn({
            let path = path.clone();
            async move { saved.write(&path) }
        });
        cx.spawn_in(window, async move |_, cx| {
            let result = write.await;
            let _ = cx.update(|window, cx| {
                let name = file_name(&path);
                let note = match result {
                    Ok(()) => {
                        Notification::success(format!("Saved {name}")).id::<SetupNote>().action(move |_, _, _| {
                            let path = path.clone();
                            Button::new("show-setup-in-folder")
                                .small()
                                .label("Show in folder")
                                .on_click(move |_, _, cx| cx.reveal_path(&path))
                        })
                    }
                    Err(e) => {
                        Notification::error(format!("Couldn't save {name}: {}.", e.root_cause())).id::<SetupNote>()
                    }
                };
                window.push_notification(note, cx);
            });
        })
        .detach();
    }

    /// Rooms > Open room setup…: choose the file.
    fn open_room_setup(&mut self, _: &OpenRoomSetup, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.is_none() {
            return;
        }
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open room setup".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = paths.await
                && let Some(path) = paths.pop()
            {
                let _ = this.update_in(cx, |ws, window, cx| ws.open_room_setup_from(path, window, cx));
            }
        })
        .detach();
    }

    /// Read the room setup at `path` off the UI thread, then use it on the
    /// drawing that was open when it was asked for. One made on another
    /// drawing asks what to take first.
    pub fn open_room_setup_from(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let drawing = open.path.clone();
        let read = cx.background_spawn({
            let path = path.clone();
            async move { etk_rooms::boq::Saved::read(&path) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            let _ = this.update_in(cx, |ws, window, cx| {
                if ws.open.as_ref().is_none_or(|o| o.path != drawing) {
                    return;
                }
                let name = file_name(&path);
                let saved = match result {
                    Ok(saved) => saved,
                    Err(e) => {
                        let note = format!("Can't open {name}: {}.", e.root_cause());
                        window.push_notification(Notification::error(note).id::<SetupNote>(), cx);
                        return;
                    }
                };
                let here = file_name(&drawing);
                match saved.drawing {
                    Some(made_on) if !made_here(Some(&made_on), &here) => {
                        let ws = cx.entity().downgrade();
                        let setup = saved.setup;
                        let take = move |take: Take, window: &mut Window, cx: &mut App| {
                            let _ = ws.update(cx, |ws, cx| ws.use_room_setup(&name, setup.clone(), take, window, cx));
                        };
                        ask_what_to_take(file_name(&path), made_on, take, window, cx);
                    }
                    _ => ws.use_room_setup(&name, saved.setup, Take::Everything, window, cx),
                }
            });
        })
        .detach();
    }

    /// Put `setup`, opened from the file `name`, on the open drawing as one
    /// undo step: all of it, or its room types only.
    fn use_room_setup(
        &mut self,
        name: &str,
        setup: etk_rooms::boq::Setup,
        take: Take,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = &self.open else { return };
        let changed = open.rooms.update(cx, |r, cx| {
            let before = r.setup().clone();
            r.change(None, cx, |s| match take {
                Take::Everything => *s = setup,
                Take::RoomTypes => s.take_types(&setup.types, setup.item_list.as_ref()),
            });
            *r.setup() != before
        });
        let note = if changed {
            format!("Opened {name}. Ctrl+Z puts back the setup you had.")
        } else {
            format!("Opened {name}. It is the same as the drawing's setup.")
        };
        window.push_notification(Notification::success(note).id::<SetupNote>(), cx);
    }

    /// Rooms > Import item list…: choose the office's bill workbook.
    fn import_item_list(&mut self, _: &ImportItemList, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.is_none() {
            return;
        }
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import item list".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = paths.await
                && let Some(path) = paths.pop()
            {
                let _ = this.update_in(cx, |ws, window, cx| ws.import_item_list_from(path, window, cx));
            }
        })
        .detach();
    }

    /// Read the office's item list from the workbook at `path` off the UI
    /// thread, then put it on the drawing that was open when it was asked
    /// for (DESIGN §5.2f).
    pub fn import_item_list_from(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let drawing = open.path.clone();
        let read = cx.background_spawn({
            let path = path.clone();
            async move { etk_rooms::import::import_file(&path) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            let _ = this.update_in(cx, |ws, window, cx| {
                if ws.open.as_ref().is_none_or(|o| o.path != drawing) {
                    return;
                }
                match result {
                    Ok(list) => ws.use_item_list(list, window, cx),
                    Err(e) => {
                        let note = Notification::error(e.message(&file_name(&path))).id::<ItemListNote>();
                        window.push_notification(note, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Make `list` the open drawing's item list as one undo step, and say
    /// what came in and what the finishes already set up make of it.
    fn use_item_list(&mut self, list: etk_rooms::items::ItemList, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let list = Arc::new(list);
        let said = open.rooms.update(cx, |r, cx| {
            let old = r.setup().item_list.clone();
            r.change(None, cx, |s| s.item_list = Some(list.clone()));
            crate::item_list::imported(&list, old.as_deref(), r.takeoff())
        });
        let mut note = Notification::success(said.message).id::<ItemListNote>();
        if !said.lines.is_empty() {
            let lines = said.lines;
            note = note.content(move |_, _, cx| {
                let muted = cx.theme().muted_foreground;
                let lines = lines.iter().map(|line| div().text_sm().text_color(muted).child(line.clone()));
                v_flex().gap_1().children(lines).into_any_element()
            });
        }
        if said.issues > 0 {
            let ws = cx.weak_entity();
            note = note.action(move |_, _, _| {
                let ws = ws.clone();
                Button::new("show-item-list-issues").small().label("Show issues").on_click(move |_, _, cx| {
                    let _ = ws.update(cx, |ws, cx| {
                        ws.issues_open = true;
                        ws.bottom_tab = ISSUES_TAB;
                        cx.notify();
                    });
                })
            });
        }
        window.push_notification(note, cx);
    }

    /// Take the item list off the open drawing, as one undo step. Finishes
    /// keep their text, and the bill goes back to the measured items only.
    /// The command is always there (the menus don't follow the setup while
    /// the menu bar has focus), so with no list it says so.
    fn remove_item_list(&mut self, _: &RemoveItemList, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let had = open.rooms.update(cx, |r, cx| {
            let had = r.setup().item_list.is_some();
            r.change(None, cx, |s| s.item_list = None);
            had
        });
        let note = if had {
            Notification::success("Removed the item list. Ctrl+Z puts it back.")
        } else {
            Notification::info(format!("Nothing to remove: {} has no item list.", file_name(&open.path)))
        };
        window.push_notification(note.id::<ItemListNote>(), cx);
    }

    /// The drawing's issues, then its item list's (DESIGN §5.2f).
    fn all_issues(&self, cx: &App) -> Vec<Issue> {
        let Some(open) = &self.open else { return Vec::new() };
        let mut all = open.issues.clone();
        if let Some(list) = &open.rooms.read(cx).setup().item_list {
            all.extend(crate::item_list::issues(list));
        }
        all
    }

    /// The rooms measured last, for tests: the unit and each room's number
    /// and area.
    pub fn measured_rooms(&self, cx: &App) -> Option<(f64, Vec<(String, f64)>)> {
        self.open.as_ref()?.rooms.read(cx).measured().map(crate::rooms::summary)
    }

    /// Show this part of the drawing, as zooming to it does (tests).
    pub fn show_part(&mut self, part: etk_drawing::Rect, cx: &mut Context<Self>) {
        if let Some(open) = &self.open {
            open.canvas.update(cx, |canvas, cx| canvas.zoom_to(part, cx));
        }
    }

    /// The part of the drawing in view (tests).
    pub fn view_rect(&self, cx: &App) -> Option<etk_drawing::Rect> {
        self.open.as_ref()?.canvas.read(cx).view_rect()
    }

    /// Where the rooms shown were measured (tests).
    pub fn measured_area(&self, cx: &App) -> Option<etk_drawing::Rect> {
        self.open.as_ref()?.rooms.read(cx).measured().map(|m| m.area)
    }

    /// Where a drawing point is on the canvas, from its top left corner (tests).
    pub fn plan_offset(&self, p: [f64; 2], cx: &App) -> Option<gpui_kit::Point<gpui_kit::Pixels>> {
        self.open.as_ref()?.canvas.read(cx).offset_of(p)
    }

    /// Rooms are being detected (tests).
    pub fn detecting_rooms(&self, cx: &App) -> bool {
        self.open.as_ref().is_some_and(|o| o.rooms.read(cx).is_running())
    }

    /// The open drawing's room setup (tests).
    pub fn room_setup(&self, cx: &App) -> Option<etk_rooms::boq::Setup> {
        Some(self.open.as_ref()?.rooms.read(cx).setup().clone())
    }

    /// The quantities of the measured rooms: each item and its quantity (tests).
    pub fn quantities(&self, cx: &App) -> Vec<(String, f64)> {
        let Some(open) = &self.open else { return Vec::new() };
        open.rooms.read(cx).takeoff().lines.iter().map(|l| (l.item.clone(), l.quantity)).collect()
    }

    /// The number of the room selected in the table or on the plan.
    pub fn selected_room(&self, cx: &App) -> Option<String> {
        let rooms = self.open.as_ref()?.rooms.read(cx);
        match (rooms.selected()?, rooms.measured()?) {
            (crate::rooms::Row::Room(i), m) => Some(m.found.rooms[i].number.clone()),
            _ => None,
        }
    }

    fn with_canvas(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut DrawingCanvas, &mut Context<DrawingCanvas>)) {
        if let Some(open) = &self.open {
            open.canvas.update(cx, f);
        }
    }

    fn with_doc(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut DrawingDoc, &mut Context<DrawingDoc>)) {
        if let Some(open) = &self.open {
            open.doc.update(cx, f);
        }
    }

    /// A fact about the open drawing's document; false with none open.
    fn doc_state(&self, cx: &App, f: impl FnOnce(&DrawingDoc) -> bool) -> bool {
        self.open.as_ref().is_some_and(|o| f(o.doc.read(cx)))
    }

    fn canvas_state(&self, cx: &App, f: impl FnOnce(&DrawingCanvas) -> bool) -> bool {
        self.open.as_ref().is_some_and(|o| f(o.canvas.read(cx)))
    }

    /// Right-click on the drawing (DESIGN §8): view commands, then layer
    /// state. Names and shortcuts as in the menu bar; unavailable items are
    /// disabled, not hidden. Built from state, not from the last frame: the
    /// menu is built before the click's changes are drawn.
    fn drawing_menu(&self, menu: PopupMenu, cx: &App) -> PopupMenu {
        let Some(open) = &self.open else { return menu };
        let doc = open.doc.read(cx);
        self.view_items(menu, cx)
            .separator()
            .menu_with_disabled("Undo", Box::new(Undo), self.undo_target(cx).is_none())
            .menu_with_disabled("Redo", Box::new(Redo), self.redo_target(cx).is_none())
            .menu_with_disabled("Unisolate layers", Box::new(UnisolateLayers), !doc.is_isolated())
            .menu_with_disabled("Reset layers", Box::new(ResetLayers), doc.changed_layers() == (0, 0))
    }

    /// Right-click on the plan. While a tool runs: AutoCAD's command menu.
    /// Else what was picked comes first (a room's type, deleting a
    /// boundary or tag), then the drawing's commands.
    fn plan_menu(ws: &Entity<Self>, menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
        let this = ws.read(cx);
        let Some(open) = &this.open else { return menu };
        // Its commands run from the drawing, where the tool keys and Delete
        // are handled; the rest reach the workspace from there. Without
        // this they start from the menu, which isn't inside the drawing.
        let menu = menu.action_context(open.canvas.focus_handle(cx));
        let rooms = open.rooms.clone();
        let r = rooms.read(cx);
        match r.tool() {
            Some(Tool::Boundary(points)) => {
                let n = points.len();
                return menu
                    .menu("Enter", Box::new(FinishBoundary))
                    .menu_with_disabled("Close", Box::new(CloseBoundary), n < 3)
                    .menu_with_disabled("Undo point", Box::new(UndoPoint), n == 0)
                    .separator()
                    .menu("Cancel", Box::new(CancelTool));
            }
            Some(Tool::Tag) => return menu.menu("Cancel", Box::new(CancelTool)),
            // Right-click ends it, as Enter does in AutoCAD's commands.
            Some(Tool::Paint { .. }) => return menu.menu("Enter", Box::new(FinishBoundary)),
            None => {}
        }
        let mark = r.mark();
        let room = match r.selected() {
            Some(Row::Room(i)) => r.key_of(i),
            _ => None,
        };
        let mut menu = menu;
        // A room with neither number nor name can't take a type (RoomKey).
        if let Some((key, who)) = room {
            let types: Vec<String> = r.setup().types.iter().map(|t| t.name.clone()).collect();
            let current = r.setup().assigned(&key).cloned();
            let rooms = rooms.downgrade();
            menu = menu
                .submenu("Room type", window, cx, move |menu, _, _| {
                    type_items(menu, &rooms, &key, &who, &types, current.as_deref())
                })
                .separator();
        }
        if let Some(mark) = mark {
            let label = match mark {
                crate::rooms::Mark::Boundary(_) => "Delete boundary",
                crate::rooms::Mark::Tag(_) => "Delete room tag",
            };
            menu = menu.menu(label, Box::new(DeletePicked)).separator();
        }
        ws.read(cx).drawing_menu(menu, cx)
    }

    /// The view commands both drawing menus share, with Previous and Next
    /// view greyed when there is nowhere to go.
    fn view_items(&self, menu: PopupMenu, cx: &App) -> PopupMenu {
        let Some(open) = &self.open else { return menu };
        let canvas = open.canvas.read(cx);
        menu.menu("Zoom to main content", Box::new(ZoomToContent))
            .menu("Zoom extents", Box::new(ZoomExtents))
            .menu("Back to opening view", Box::new(BackToOpeningView))
            .menu_with_disabled("Previous view", Box::new(PreviousView), !canvas.can_go_back())
            .menu_with_disabled("Next view", Box::new(NextView), !canvas.can_go_forward())
    }

    /// Click on the zoom in the status bar: the zoom commands.
    fn zoom_menu(&self, menu: PopupMenu, cx: &App) -> PopupMenu {
        let menu = menu.menu("Zoom in", Box::new(ZoomIn)).menu("Zoom out", Box::new(ZoomOut)).separator();
        self.view_items(menu, cx)
    }

    /// Right-click on a layer row, which selects it: that layer's commands.
    fn layer_menu(&self, menu: PopupMenu, cx: &App) -> PopupMenu {
        let Some(open) = &self.open else { return menu };
        let doc = open.doc.read(cx);
        let layer = self.selected_layer(cx);
        let on = layer.and_then(|l| doc.visible().get(l).copied());
        menu.menu_with_disabled(
            if on == Some(false) { "Turn layer on" } else { "Turn layer off" },
            Box::new(ToggleSelectedLayer),
            layer.is_none(),
        )
        .menu_with_disabled("Isolate layer", Box::new(IsolateLayer), layer.is_none())
        .menu_with_disabled("Unisolate layers", Box::new(UnisolateLayers), !doc.is_isolated())
        .menu_with_disabled("Reset layers", Box::new(ResetLayers), doc.changed_layers() == (0, 0))
        .separator()
        .menu_with_disabled("Read room names from layer", Box::new(ReadRoomNamesFromLayer), layer.is_none())
        .separator()
        .menu_with_disabled("Undo", Box::new(Undo), self.undo_target(cx).is_none())
        .menu_with_disabled("Redo", Box::new(Redo), self.redo_target(cx).is_none())
    }

    fn selected_layer(&self, cx: &App) -> Option<usize> {
        self.open.as_ref()?.layers.read(cx).delegate().selected_layer()
    }

    fn layer_name(&self, layer: usize, cx: &App) -> Option<String> {
        self.open.as_ref()?.doc.read(cx).drawing().layers.get(layer).map(|l| l.name.clone())
    }

    /// The drawing the title names: the one opening, else the one open.
    fn shown_path(&self) -> Option<&PathBuf> {
        self.opening.as_ref().map(|o| &o.path).or(self.open.as_ref().map(|o| &o.path))
    }

    fn sync_title(&mut self, window: &mut Window) {
        let title: SharedString = match self.shown_path() {
            Some(p) => format!("{} - {APP_NAME}", file_name(p)).into(),
            None => APP_NAME.into(),
        };
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }
    }
}

/// A reason the user can act on (DESIGN §9): what happened and what to do.
/// Where rooms were measured, as a bill records it: x0, y0, x1, y1.
fn area_of(measured: &crate::rooms::Measured) -> [f64; 4] {
    let area = measured.area;
    [area.min[0], area.min[1], area.max[0], area.max[1]]
}

/// The I/O error behind `e`, if any, however deeply wrapped.
fn io_error(e: &anyhow::Error) -> Option<&std::io::Error> {
    e.chain().find_map(|c| c.downcast_ref::<std::io::Error>())
}

fn explain(e: &anyhow::Error, path: &Path) -> String {
    if let Some(io) = io_error(e) {
        return match io.kind() {
            std::io::ErrorKind::NotFound => "The file was not found. It may have been moved or renamed.".into(),
            std::io::ErrorKind::PermissionDenied => {
                "You don't have permission to read this file. Check its sharing settings or copy it to your PC.".into()
            }
            _ => format!("The file could not be read ({io}). Check that it is not open elsewhere, then try again."),
        };
    }
    let name = file_name(path);
    format!(
        "{name} could not be read as a DWG drawing. If it opens in AutoCAD, save a copy in an older DWG format (for example AutoCAD 2018) and open that."
    )
}

/// Whether a list itself (not its filter field) has focus from the keyboard.
fn keyboard_focused<D: gpui_kit::component::list::ListDelegate>(
    list: &Entity<ListState<D>>,
    window: &Window,
    cx: &App,
) -> bool {
    window.last_input_was_keyboard() && list.read(cx).focus_handle(cx).is_focused(window)
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_title(window);
        let theme = cx.theme();
        v_flex()
            .id("workspace")
            .key_context(WORKSPACE)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::prompt_open))
            .on_action(cx.listener(Self::choose_fonts_folder))
            .on_action(cx.listener(Self::open_recent))
            .on_action(cx.listener(Self::reset_layout))
            .on_action(cx.listener(|_, _: &ShowKeyboardShortcuts, window, cx| crate::help::open_shortcuts(window, cx)))
            .on_action(cx.listener(|_, _: &ShowWhatsNew, window, cx| crate::help::open_whats_new(window, cx)))
            .on_action(cx.listener(|_, _: &ShowAbout, window, cx| crate::help::open_about(window, cx)))
            .on_action(cx.listener(|ws, _: &NextRegion, window, cx| ws.cycle_regions(true, window, cx)))
            .on_action(cx.listener(|ws, _: &PreviousRegion, window, cx| ws.cycle_regions(false, window, cx)))
            .on_action(cx.listener(Self::focus_drawing))
            .when(!self.recent_seen.is_empty(), |this| {
                this.on_action(
                    cx.listener(|_, _: &ClearRecentDrawings, _, cx| persist::update(cx, |s| s.recent.clear())),
                )
            })
            // Commands that need a drawing exist only while one is open, so the
            // palette leaves them out and menus can show them unavailable.
            .when(self.open.is_some(), |this| {
                this.on_action(cx.listener(Self::close)).on_action(cx.listener(|ws, _: &ToggleIssuesPanel, _, cx| {
                    ws.issues_open = !ws.issues_open;
                    cx.notify();
                }))
            })
            .when(self.opening.is_some(), |this| {
                this.on_action(cx.listener(|ws, _: &CancelOpen, _, cx| ws.cancel_open(cx)))
            })
            .when(self.open.is_some(), |this| {
                this.on_action(cx.listener(|ws, _: &DetectRooms, window, cx| ws.detect_rooms(window, cx)))
                    .on_action(cx.listener(|ws, _: &NextRoomCheck, _, cx| ws.next_room_check(cx)))
                    .on_action(cx.listener(|ws, _: &GuessRoomsUnit, window, cx| ws.set_rooms_unit(None, window, cx)))
                    .on_action(
                        cx.listener(|ws, _: &RoomsInMetres, window, cx| ws.set_rooms_unit(Some(1.0), window, cx)),
                    )
                    .on_action(
                        cx.listener(|ws, _: &RoomsInCentimetres, window, cx| ws.set_rooms_unit(Some(0.01), window, cx)),
                    )
                    .on_action(
                        cx.listener(|ws, _: &RoomsInMillimetres, window, cx| {
                            ws.set_rooms_unit(Some(0.001), window, cx)
                        }),
                    )
            })
            .when(self.open.as_ref().is_some_and(|o| o.rooms.read(cx).has_rooms()), |this| {
                this.on_action(cx.listener(Self::export_rooms))
            })
            // Boundaries divide rooms found, so drawing needs them detected.
            .when(self.open.as_ref().is_some_and(|o| o.rooms.read(cx).measured().is_some()), |this| {
                this.on_action(
                    cx.listener(|ws, _: &DrawBoundary, window, cx| {
                        ws.start_tool(Tool::Boundary(Vec::new()), window, cx)
                    }),
                )
                .on_action(cx.listener(|ws, _: &AddRoomTag, window, cx| ws.start_tool(Tool::Tag, window, cx)))
            })
            .when(
                self.open.as_ref().is_some_and(|o| {
                    let r = o.rooms.read(cx);
                    r.measured().is_some() && !r.setup().types.is_empty()
                }),
                |this| this.on_action(cx.listener(|ws, _: &GiveRoomsType, window, cx| ws.give_rooms_type(window, cx))),
            )
            .when(self.open.is_some(), |this| {
                this.on_action(cx.listener(|ws, a: &ReadRoomNames, _, cx| ws.read_room_names(a.layer.clone(), cx)))
            })
            .when(self.open.is_some(), |this| {
                this.on_action(cx.listener(|ws, _: &AddRoomType, window, cx| ws.add_room_type(window, cx)))
                    .on_action(cx.listener(Self::open_room_setup))
                    .on_action(cx.listener(Self::save_room_setup))
                    .on_action(cx.listener(Self::import_item_list))
                    .on_action(cx.listener(Self::remove_item_list))
            })
            .when(self.open.is_some(), |this| {
                this.on_action(cx.listener(|ws, _: &ZoomIn, _, cx| ws.with_canvas(cx, |c, cx| c.zoom_in(cx))))
                    .on_action(cx.listener(|ws, _: &ZoomOut, _, cx| ws.with_canvas(cx, |c, cx| c.zoom_out(cx))))
                    .on_action(
                        cx.listener(|ws, _: &ZoomToContent, _, cx| ws.with_canvas(cx, |c, cx| c.zoom_to_content(cx))),
                    )
                    .on_action(cx.listener(|ws, _: &ZoomExtents, _, cx| ws.with_canvas(cx, |c, cx| c.zoom_extents(cx))))
                    .on_action(
                        cx.listener(|ws, _: &BackToOpeningView, _, cx| {
                            ws.with_canvas(cx, |c, cx| c.zoom_to_opening(cx))
                        }),
                    )
            })
            .when(self.canvas_state(cx, |c| c.can_go_back()), |this| {
                this.on_action(cx.listener(|ws, _: &PreviousView, _, cx| ws.with_canvas(cx, |c, cx| c.go_back(cx))))
            })
            .when(self.canvas_state(cx, |c| c.can_go_forward()), |this| {
                this.on_action(cx.listener(|ws, _: &NextView, _, cx| ws.with_canvas(cx, |c, cx| c.go_forward(cx))))
            })
            .when(self.undo_target(cx).is_some(), |this| this.on_action(cx.listener(|ws, _: &Undo, _, cx| ws.undo(cx))))
            .when(self.redo_target(cx).is_some(), |this| this.on_action(cx.listener(|ws, _: &Redo, _, cx| ws.redo(cx))))
            .when(self.doc_state(cx, |d| d.is_isolated()), |this| {
                this.on_action(cx.listener(|ws, _: &UnisolateLayers, _, cx| ws.with_doc(cx, |d, cx| d.unisolate(cx))))
            })
            .when(self.doc_state(cx, |d| d.changed_layers() != (0, 0)), |this| {
                this.on_action(cx.listener(|ws, _: &ResetLayers, _, cx| ws.with_doc(cx, |d, cx| d.reset_layers(cx))))
            })
            .when(self.selected_layer(cx).is_some(), |this| {
                this.on_action(cx.listener(|ws, _: &IsolateLayer, _, cx| {
                    if let Some(layer) = ws.selected_layer(cx) {
                        ws.with_doc(cx, |d, cx| d.isolate(&[layer], cx));
                    }
                }))
                .on_action(cx.listener(|ws, _: &ToggleSelectedLayer, _, cx| {
                    if let Some(layer) = ws.selected_layer(cx) {
                        ws.with_doc(cx, |d, cx| d.toggle_layer(layer, cx));
                    }
                }))
                .on_action(cx.listener(|ws, _: &ReadRoomNamesFromLayer, _, cx| {
                    let name = ws.selected_layer(cx).and_then(|l| ws.layer_name(l, cx));
                    if name.is_some() {
                        ws.read_room_names(name, cx);
                    }
                }))
            })
            .on_action(cx.listener(|ws, _: &OpenCommandPalette, window, cx| {
                // Commands run where focus was, as if their shortcut was pressed there.
                let context = window.focused(cx).unwrap_or_else(|| ws.focus.clone());
                crate::palette::open(context, window, cx);
            }))
            .on_action(cx.listener(|ws, _: &ToggleLayersPanel, _, cx| {
                ws.layers_open = !ws.layers_open;
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &ToggleAllPanels, _, cx| {
                let any = ws.layers_open || ws.issues_open;
                ws.layers_open = !any;
                ws.issues_open = false;
                cx.notify();
            }))
            .on_drop(cx.listener(|ws, paths: &ExternalPaths, window, cx| {
                if let Some(path) = paths.paths().first() {
                    ws.open_path(path.clone(), window, cx);
                }
            }))
            .drag_over::<ExternalPaths>(|style, _, _, cx| style.bg(cx.theme().drop_target))
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(self.render_title_bar(cx))
            .child(div().flex_1().min_h_0().child(self.render_body(window, cx)))
            .child(self.render_status_bar(cx))
    }
}

impl Workspace {
    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        // gpui-kit's default title bar background is a gradient; ours is flat (DESIGN §3).
        TitleBar::new().h(px(32.)).bg(theme.title_bar).child(
            h_flex()
                .flex_1()
                .h_full()
                .gap_2()
                .child(
                    div()
                        .h_full()
                        .flex_none()
                        .track_focus(self.region_handle(Region::MenuBar))
                        .child(self.menu_bar.clone()),
                )
                .child(
                    div()
                        .id("window-title")
                        .test_support()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(self.window_title.clone())
                        // Which "plan.dwg"? The folder tells drawings with
                        // the same name apart. Hovering does not stop the
                        // title from dragging the window (on Windows the
                        // caption area still gets pointer moves).
                        .when_some(self.shown_path().cloned(), |title, path| {
                            let path: SharedString = path.display().to_string().into();
                            title.tooltip(move |window, cx| {
                                let path = path.clone();
                                Tooltip::element(move |_, _| {
                                    div().id("title-path").test_support().aria_label(path.clone()).child(path.clone())
                                })
                                .build(window, cx)
                            })
                        }),
                ),
        )
    }

    /// A region's container: it holds the region's focus handle, so F6 knows
    /// where focus is and can step into it.
    fn region(&self, region: Region, content: AnyElement) -> Div {
        div().size_full().track_focus(self.region_handle(region)).child(content)
    }

    fn render_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let rem = window.rem_size();
        let has_drawing = self.open.is_some();
        let layout = persist::state(cx).map(|s| s.layout.clone()).unwrap_or_default();
        // Remembered sizes, kept within the panels' limits and the window.
        let window_size = window.viewport_size();
        let clamp = |saved: Option<f32>, default: f32, range: (f32, f32), room: f32| {
            px(saved.unwrap_or(default).clamp(range.0, range.1.min(room).max(range.0)))
        };
        let r = f32::from(rem);
        let (left_range, bottom_range) = ((14.0 * r, 34.0 * r), (8.0 * r, 60.0 * r));
        let shown = (self.layers_open, has_drawing && self.issues_open);
        // Each dock's size as last laid out, while it was on screen. Below its
        // smallest size it was not laid out yet.
        let laid_out = |state: &Entity<ResizableState>, ix: usize, min: f32| {
            state.read(cx).sizes().get(ix).map(|s| f32::from(*s)).filter(|s| *s >= min)
        };
        if self.docks_shown.0
            && let Some(w) = laid_out(&self.columns, 0, left_range.0)
        {
            self.dock_sizes.0 = Some(w);
        }
        if self.docks_shown.1
            && let Some(h) = laid_out(&self.rows, 1, bottom_range.0)
        {
            self.dock_sizes.1 = Some(h);
        }
        // A dock shown for the first time in a split comes up at its smallest
        // size (gpui-kit 0.13). A fresh split lays it out at its own size.
        if shown.0 && !self.docks_shown.0 {
            self.columns = cx.new(|_| ResizableState::default());
        }
        if shown.1 && !self.docks_shown.1 {
            self.rows = cx.new(|_| ResizableState::default());
        }
        self.docks_shown = shown;
        let left =
            clamp(self.dock_sizes.0.or(layout.left_width), 20.0 * r, left_range, f32::from(window_size.width) * 0.5);
        let bottom = self.bottom_height(window, cx);
        h_resizable("workspace-columns")
            .with_state(&self.columns)
            .child(
                resizable_panel()
                    .size(left)
                    .size_range(px(left_range.0)..px(left_range.1))
                    // Docks keep their size; the canvas takes window changes.
                    .fixed()
                    // Present in every state so the layout never jumps (DESIGN §10).
                    .visible(shown.0)
                    .child({
                        let dock = self.render_left_dock(window, cx);
                        self.region(Region::LeftPanel, dock)
                    }),
            )
            .child(
                resizable_panel().child(
                    v_resizable("workspace-rows")
                        .with_state(&self.rows)
                        .child(resizable_panel().child({
                            let center = self.render_center(window, cx);
                            self.region(Region::Drawing, center)
                        }))
                        .child(
                            resizable_panel()
                                .size(bottom)
                                .size_range(px(bottom_range.0)..px(bottom_range.1))
                                .fixed()
                                .visible(shown.1)
                                .child({
                                    let bottom = self.render_bottom(window, cx);
                                    self.region(Region::BottomPanel, bottom)
                                }),
                        ),
                ),
            )
            .into_any_element()
    }

    fn render_left_dock(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let tabs = TabBar::new("left-dock-tabs")
            .underline()
            .small()
            .selected_index(self.left_tab)
            .on_click(cx.listener(|ws, ix: &usize, _, cx| {
                ws.left_tab = *ix;
                cx.notify();
            }))
            .child(Tab::new().label("Layers"))
            .child(Tab::new().label("Sheets"))
            .child(Tab::new().label("Room types"));
        let theme = cx.theme();
        let loading = self.opening.as_ref().is_some_and(|o| o.shown);
        let placeholder = match (&self.open, loading) {
            (_, true) if self.left_tab == LAYERS_TAB => Some("Reading layers…"),
            (_, true) if self.left_tab == TYPES_TAB => Some("Opening…"),
            (_, true) => Some("Finding sheets…"),
            (None, false) => Some("No drawing open"),
            (Some(_), false) => None,
        };
        let (Some(open), None) = (&self.open, placeholder) else {
            return v_flex()
                .size_full()
                .bg(theme.sidebar)
                .child(tabs)
                .child(div().p_3().text_sm().text_color(theme.muted_foreground).child(placeholder.unwrap_or_default()))
                .into_any_element();
        };
        let isolated = open.doc.read(cx).is_isolated();
        let changed = layers_changed(open.doc.read(cx).changed_layers());
        let has_selection = open.layers.read(cx).delegate().selected_layer().is_some();
        let content = if self.left_tab == TYPES_TAB {
            div().size_full().child(open.types.clone()).into_any_element()
        } else if self.left_tab == LAYERS_TAB {
            v_flex()
                .size_full()
                .key_context("LayerList")
                .when(isolated, |this| {
                    let on = open.doc.read(cx).visible().iter().filter(|v| **v).count();
                    this.child(
                        h_flex()
                            .px_3()
                            .py_1()
                            .gap_2()
                            .border_b_1()
                            .border_color(theme.border)
                            .child(div().flex_1().text_sm().child(if on == 1 {
                                "1 layer isolated".to_string()
                            } else {
                                format!("{} layers isolated", count(on))
                            }))
                            .child(
                                Button::new("unisolate")
                                    .small()
                                    .label("Unisolate")
                                    .on_click(cx.listener(|ws, _, _, cx| ws.with_doc(cx, |d, cx| d.unisolate(cx)))),
                            ),
                    )
                })
                // Changed from the file: remembered, so seen again after a
                // restart, with the way back (DESIGN §6.3).
                .when_some(changed.filter(|_| !isolated), |this, text| {
                    this.child(
                        h_flex()
                            .px_3()
                            .py_1()
                            .gap_2()
                            .border_b_1()
                            .border_color(theme.border)
                            .child(
                                div()
                                    .id("layers-changed")
                                    .test_support()
                                    .aria_label(text.clone())
                                    .flex_1()
                                    .text_sm()
                                    .child(text),
                            )
                            .child(reset_layers_button("reset-layers", cx).small()),
                    )
                })
                .child(
                    div()
                        .id("layer-list")
                        .flex_1()
                        .min_h_0()
                        .relative()
                        .child(List::new(&open.layers).small().search_placeholder("Filter layers"))
                        .when(keyboard_focused(&open.layers, window, cx), |this| {
                            this.child(focus_ring("layers-focus-ring", theme.ring))
                        })
                        .context_menu({
                            let ws = cx.weak_entity();
                            move |menu, _, cx| match ws.upgrade() {
                                Some(ws) => ws.read(cx).layer_menu(menu, cx),
                                None => menu,
                            }
                        }),
                )
                .child(
                    h_flex().px_2().py_1().gap_2().border_t_1().border_color(theme.border).child(
                        Button::new("isolate")
                            .small()
                            .ghost()
                            .label("Isolate")
                            .disabled(!has_selection)
                            .tooltip(if has_selection {
                                "Turn off every layer except the selected one"
                            } else {
                                "Select a layer to isolate it"
                            })
                            .on_click(cx.listener(|ws, _, window, cx| ws.on_isolate(window, cx))),
                    ),
                )
                .into_any_element()
        } else {
            div()
                .size_full()
                .relative()
                .child(List::new(&open.sheets).small().search_placeholder("Filter sheets"))
                .when(keyboard_focused(&open.sheets, window, cx), |this| {
                    this.child(focus_ring("sheets-focus-ring", theme.ring))
                })
                .into_any_element()
        };
        v_flex()
            .size_full()
            .bg(theme.sidebar)
            .child(tabs)
            .child(div().flex_1().min_h_0().child(content))
            .into_any_element()
    }

    fn on_isolate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.dispatch_action(Box::new(IsolateLayer), cx);
    }

    fn render_center(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(opening) = self.opening.as_ref().filter(|o| o.shown) {
            return self.render_opening(opening, cx);
        }
        let Some(open) = &self.open else {
            return match &self.failure {
                Some(f) => self.render_failure(f, cx),
                None => self.render_empty(cx),
            };
        };
        let banner = if let Some(f) = &self.failure {
            Some((
                Icon::new(Lucide::CircleAlert),
                SharedString::from(format!("Can't open {}. {}", file_name(&f.path), f.reason)),
                false,
            ))
        } else if let Some(s) = open.summary.as_ref().filter(|_| !open.banner_dismissed) {
            Some((Icon::new(Lucide::TriangleAlert), SharedString::from(s.clone()), true))
        } else {
            None
        };
        let _ = window;
        v_flex()
            .size_full()
            .when_some(banner, |this, (icon, text, about_issues)| {
                this.child(self.render_banner(icon, text, about_issues, cx))
            })
            .child({
                let ws = cx.weak_entity();
                div().id("drawing-area").flex_1().min_h_0().child(open.canvas.clone()).context_menu(
                    move |menu, window, cx| match ws.upgrade() {
                        Some(ws) => Self::plan_menu(&ws, menu, window, cx),
                        None => menu,
                    },
                )
            })
            .into_any_element()
    }

    fn render_banner(
        &self,
        icon: Icon,
        text: SharedString,
        about_issues: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let fonts = about_issues && self.open.as_ref().is_some_and(|o| fonts_missing(o.doc.read(cx).drawing()));
        let theme = cx.theme();
        h_flex()
            .px_3()
            .py_1()
            .gap_2()
            .bg(theme.muted)
            .border_b_1()
            .border_color(theme.border)
            .child(icon.small().text_color(if about_issues { theme.warning } else { theme.danger }))
            .child(
                div()
                    .id("banner-text")
                    .test_support()
                    .aria_label(text.clone())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .child(text),
            )
            .when(about_issues, |this| {
                this.child(Button::new("show-issues").small().ghost().label("Show issues").on_click(cx.listener(
                    |ws, _, _, cx| {
                        ws.issues_open = true;
                        ws.bottom_tab = ISSUES_TAB;
                        cx.notify();
                    },
                )))
            })
            .when(fonts, |this| this.child(Self::choose_fonts_button("choose-fonts", cx)))
            .child(
                Button::new("dismiss-banner").small().ghost().icon(Icon::new(Lucide::X)).tooltip("Dismiss").on_click(
                    cx.listener(move |ws, _, _, cx| {
                        if about_issues {
                            if let Some(open) = &mut ws.open {
                                open.banner_dismissed = true;
                            }
                        } else {
                            ws.failure = None;
                        }
                        cx.notify();
                    }),
                ),
            )
    }

    fn choose_fonts_button(id: &'static str, cx: &mut Context<Self>) -> Button {
        Button::new(id)
            .small()
            .ghost()
            .label("Choose fonts folder…")
            .on_click(cx.listener(|ws, _, window, cx| ws.choose_fonts_folder(&ChooseFontsFolder, window, cx)))
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let rows = self.recent_seen.len();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .child(div().text_xl().font_semibold().child("No drawing open"))
            .child(div().text_color(theme.muted_foreground).child("Drop a .dwg file here or press Ctrl+O."))
            .when_some(self.skipped_restore.as_ref(), |this, path| {
                this.child(div().max_w(px(560.)).text_sm().text_color(theme.muted_foreground).child(format!(
                    "{} was not reopened, because the app closed while opening it last time.",
                    file_name(path)
                )))
            })
            .child(
                Button::new("open-drawing")
                    .primary()
                    .label("Open drawing…")
                    .on_click(cx.listener(|ws, _, window, cx| ws.prompt_open(&OpenDrawing, window, cx))),
            )
            .when(rows > 0, |this| {
                this.child(
                    v_flex()
                        .mt_6()
                        .w(px(640.))
                        .max_w_full()
                        .gap_1()
                        .child(
                            div()
                                .px_2()
                                .text_sm()
                                .font_semibold()
                                .text_color(theme.muted_foreground)
                                .child("Recent drawings"),
                        )
                        // Rows are 32 px; the list scrolls past what fits.
                        .child(div().h(px(32. * rows as f32)).max_h(px(32. * 10.)).child(List::new(&self.recent))),
                )
            })
            .into_any_element()
    }

    fn render_opening(&self, opening: &Opening, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let current = STAGES.iter().position(|(s, _)| *s == opening.stage).unwrap_or(0);
        let stages = STAGES.iter().enumerate().map(|(i, (_, label))| {
            let (icon, color) = if i < current {
                (Icon::new(Lucide::Check), theme.muted_foreground)
            } else if i == current {
                (Icon::new(Lucide::ChevronRight), theme.foreground)
            } else {
                (Icon::new(Lucide::Dot), theme.muted_foreground)
            };
            h_flex().gap_2().text_color(color).child(icon.small()).child(*label)
        });
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .child(
                v_flex()
                    .w(px(360.))
                    .gap_3()
                    .child(
                        div()
                            .text_xl()
                            .font_semibold()
                            .truncate()
                            .child(format!("Opening {}", file_name(&opening.path))),
                    )
                    .child(v_flex().gap_1().children(stages))
                    .child(
                        Progress::new("open-progress")
                            .value(overall_progress(opening.stage, opening.fraction) * 100.0)
                            .accessibility_label("Opening progress"),
                    )
                    .child(
                        h_flex().justify_end().child(
                            Button::new("cancel-open")
                                .label("Cancel")
                                .on_click(cx.listener(|ws, _, _, cx| ws.cancel_open(cx))),
                        ),
                    ),
            )
            .into_any_element()
    }

    fn render_failure(&self, failure: &Failure, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .child(
                v_flex()
                    .max_w(px(520.))
                    .gap_3()
                    .child(div().text_xl().font_semibold().child(format!("Can't open {}", file_name(&failure.path))))
                    .child(div().child(failure.reason.clone()))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("failure-open").primary().label("Open drawing…").on_click(
                                    cx.listener(|ws, _, window, cx| ws.prompt_open(&OpenDrawing, window, cx)),
                                ),
                            )
                            .when(
                                failure.not_found && self.recent_seen.iter().any(|r| same_path(&r.path, &failure.path)),
                                |this| {
                                    let path = failure.path.clone();
                                    this.child(Button::new("failure-remove").label("Remove from list").on_click(
                                        cx.listener(move |ws, _, _, cx| {
                                            let path = path.clone();
                                            persist::update(cx, |s| s.remove_recent(&path));
                                            ws.failure = None;
                                            cx.notify();
                                        }),
                                    ))
                                },
                            )
                            .child(
                                Button::new("failure-details")
                                    .label(if self.failure_details { "Hide details" } else { "Details" })
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.failure_details = !ws.failure_details;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(self.failure_details, |this| {
                        this.child(
                            div()
                                .p_2()
                                .rounded(theme.radius)
                                .bg(theme.muted)
                                .font_family(theme.mono_font_family.clone())
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(failure.details.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    /// The bottom panel: Rooms and Issues tabs, closed with Ctrl+J or ✕.
    fn render_bottom(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(open) = &self.open else {
            return div().into_any_element();
        };
        let background = cx.theme().background;
        let tabs = TabBar::new("bottom-tabs")
            .underline()
            .small()
            .selected_index(BOTTOM_TABS.iter().position(|t| *t == self.bottom_tab).unwrap_or(0))
            .on_click(cx.listener(|ws, ix: &usize, _, cx| {
                ws.bottom_tab = BOTTOM_TABS[*ix];
                cx.notify();
            }))
            .child(Tab::new().label("Rooms"))
            .child(Tab::new().label("Quantities"))
            .child(Tab::new().label(format!("Issues ({})", self.all_issues(cx).len())))
            .suffix(
                h_flex().h_full().px_1().child(
                    Button::new("close-bottom")
                        .small()
                        .ghost()
                        .icon(Icon::new(Lucide::X))
                        .tooltip("Close (Ctrl+J)")
                        .on_click(cx.listener(|ws, _, _, cx| {
                            ws.issues_open = false;
                            cx.notify();
                        })),
                ),
            );
        let content = match self.bottom_tab {
            ROOMS_TAB => self.render_rooms(open, window, cx),
            QUANTITIES_TAB => self.render_quantities(open, window, cx),
            _ => self.render_issues(cx),
        };
        v_flex()
            .size_full()
            .bg(background)
            .child(tabs)
            .child(div().flex_1().min_h_0().child(content))
            .into_any_element()
    }

    /// The Rooms tab (DESIGN §5.2a): what the last detection found, the unit
    /// it measured in, and the table; or what to do first.
    fn render_rooms(&self, open: &Open, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let rooms = open.rooms.read(cx);
        let running = rooms.is_running();
        let unit = rooms.unit();
        let measured = rooms.measured();
        let theme = cx.theme();
        let (muted, warning, border) = (theme.muted_foreground, theme.warning, theme.border);

        // Header: count and total, unmeasured tags, unit, commands.
        let mut summary = h_flex().gap_3().text_sm();
        if let Some(m) = measured.filter(|m| !m.found.rooms.is_empty()) {
            let n = m.found.rooms.len();
            let text: SharedString =
                format!("{}  {} m²", plural(n, "room", "rooms"), number(m.found.total_m2(), 2)).into();
            summary = summary.child(
                div().id("rooms-summary").test_support().aria_label(text.clone()).font_features(tnum()).child(text),
            );
        }
        if let Some(m) = measured.filter(|m| !m.found.open_tags.is_empty() && !m.stopped_crowded()) {
            let k = m.found.open_tags.len();
            let text = format!("{} not measured", plural(k, "tag", "tags"));
            let why = if m.found.crowded {
                // Detection stopped; the rooms shown are the engineer's outlines.
                "Wall lines in view are packed like hatching: only rooms you outlined (Draw boundary) were measured"
            } else {
                "No closed outline around these tags: an opening wider than 6 m, or a tag on a wall"
            };
            summary = summary.child(
                h_flex()
                    .id("rooms-open-tags")
                    .test_support()
                    .aria_label(SharedString::from(format!("{text}. {why}")))
                    .gap_1()
                    .child(Icon::new(Lucide::TriangleAlert).small().text_color(warning))
                    .child(text)
                    .tooltip(move |window, cx| Tooltip::new(why).build(window, cx)),
            );
        }
        // The openings to check: how many, or which one the plan shows.
        let checks = rooms.checks();
        if !checks.is_empty() {
            let text: SharedString = match rooms.check() {
                Some(i) => {
                    let what = match checks[i].kind {
                        etk_rooms::DoubtKind::NoDoor => "closed with no door drawn",
                        etk_rooms::DoubtKind::DoorOpen => "a door not closed",
                        etk_rooms::DoubtKind::Shared => "two rooms in one space",
                    };
                    format!("Opening {} of {}: {what}", i + 1, checks.len()).into()
                }
                None => format!("{} to check", plural(checks.len(), "opening", "openings")).into(),
            };
            summary = summary.child(
                Button::new("rooms-checks")
                    .ghost()
                    .small()
                    .icon(Icon::new(Lucide::TriangleAlert).text_color(warning))
                    .label(text)
                    .tooltip(
                        "Next opening to check (F8). Closed with no door drawn: see that no room is cut in two. \
                         A door not closed, or two rooms in one space: see that two rooms are not measured \
                         as one. Draw boundary corrects any of them.",
                    )
                    .on_click(cx.listener(|ws, _, _, cx| ws.next_room_check(cx))),
            );
        }
        // The unit the shown rooms were measured in; before any, the one chosen.
        let (unit_text, unit_tip): (SharedString, &'static str) = match (measured, unit) {
            (Some(m), _) if m.guessed => (
                format!("{} (guessed)", unit_label(m.unit_m)).into(),
                "Guessed from the size of the room tags. Change it if the areas look wrong.",
            ),
            (Some(m), _) => (unit_label(m.unit_m).into(), "Chosen in Rooms > Drawing unit"),
            (None, Some(u)) => (unit_label(u).into(), "Chosen in Rooms > Drawing unit"),
            (None, None) => ("Unit: guess".into(), "Guessed from the size of the room tags when rooms are detected"),
        };
        let ws = cx.weak_entity();
        let unit_button = Button::new("rooms-unit").ghost().small().label(unit_text).tooltip(unit_tip).dropdown_menu(
            move |menu, _, cx| {
                let unit = ws.upgrade().and_then(|ws| ws.read(cx).open.as_ref().map(|o| o.rooms.read(cx).unit()));
                let unit = unit.flatten();
                menu.menu_with_check("Guess from room tags", unit.is_none(), Box::new(GuessRoomsUnit))
                    .separator()
                    .menu_with_check("Metres", unit == Some(1.0), Box::new(RoomsInMetres))
                    .menu_with_check("Centimetres", unit == Some(0.01), Box::new(RoomsInCentimetres))
                    .menu_with_check("Millimetres", unit == Some(0.001), Box::new(RoomsInMillimetres))
            },
        );
        // Where the room tags were read from (DESIGN §5.2e); before any
        // detection, what will be used.
        let chosen = rooms.setup().names_layer.as_deref();
        let again = "Choose another layer if the names look wrong.";
        let (names_text, names_tip, names_missing): (String, String, bool) = match (measured.map(|m| &m.names), chosen) {
            (Some(NamesFrom::Named(layers)), _) => (
                format!("Names: {}", clip(short_layer(&layers[0]))),
                format!("Read from {}, named like AREA or ROOM. {again}", layers.join(", ")),
                false,
            ),
            (Some(NamesFrom::Guessed(l)), _) => (
                format!("Names: {} (guessed)", clip(short_layer(l))),
                format!("Guessed: {l} has the most room names inside closed spaces. {again}"),
                false,
            ),
            (Some(NamesFrom::Chosen(l)), _) => {
                (format!("Names: {}", clip(short_layer(l))), format!("{l}, chosen in Rooms > Room names"), false)
            }
            (Some(NamesFrom::Missing(l)), _) => (
                "Names: none found".into(),
                format!("This drawing has no layer {l}. Choose the layer with the room names."),
                true,
            ),
            (Some(NamesFrom::NotFound), _) => (
                "Names: none found".into(),
                "No layer named like AREA or ROOM, and no layer clearly holds the room names. Choose the layer with the room names.".into(),
                true,
            ),
            (None, Some(l)) => {
                (format!("Names: {}", clip(short_layer(l))), format!("{l}, chosen in Rooms > Room names"), false)
            }
            (None, None) => (
                "Names: automatic".into(),
                "Found when rooms are detected: layers named like AREA or ROOM, else the layer with the most room names inside closed spaces".into(),
                false,
            ),
        };
        let names_button = {
            let weak = open.rooms.downgrade();
            Button::new("rooms-names")
                .ghost()
                .small()
                .when(names_missing, |b| b.icon(Icon::new(Lucide::TriangleAlert).text_color(warning)))
                .label(names_text)
                .tooltip(names_tip)
                .dropdown_menu(move |menu, _, cx| {
                    let Some(rooms) = weak.upgrade() else { return menu };
                    let rooms = rooms.read(cx);
                    let (auto, layers) = names_items(
                        rooms.setup().names_layer.as_deref(),
                        rooms.name_layers(),
                        rooms.finding_name_layers(),
                    );
                    names_menu(menu, auto, layers)
                })
        };
        let has_rooms = rooms.has_rooms();
        let measured_any = measured.is_some();
        // The selected room's type (DESIGN §5.2b).
        let selected = match rooms.selected() {
            Some(Row::Room(i)) => Some(rooms.key_of(i)),
            _ => None,
        };
        let type_button = {
            let types: Vec<String> = rooms.setup().types.iter().map(|t| t.name.clone()).collect();
            let keyed = selected.clone().flatten();
            let current = keyed.as_ref().and_then(|(k, _)| rooms.setup().type_for(k)).map(|t| t.name.clone());
            let weak = open.rooms.downgrade();
            let tooltip: SharedString = match &selected {
                Some(Some((_, who))) if who.by_name => format!("Give every room named {} a type", who.name).into(),
                Some(Some(_)) => "Give the selected room a type".into(),
                // Types are kept by number, or by name (RoomKey).
                Some(None) => "This room has no number or name. Add a room tag first".into(),
                None => "Select a room to give it a type".into(),
            };
            Button::new("rooms-type")
                .ghost()
                .small()
                .label("Room type")
                .disabled(keyed.is_none())
                .tooltip(tooltip)
                .dropdown_menu(move |menu, _, _| match &keyed {
                    Some((key, who)) => type_items(menu, &weak, key, who, &types, current.as_deref()),
                    None => menu,
                })
        };
        // The commands sit on the right; when the dock is too narrow for one
        // line they move to the next, never over the count (DESIGN §5.3).
        let commands = h_flex()
            .ml_auto()
            .flex_wrap()
            .justify_end()
            .gap_x_2()
            .gap_y_0p5()
            .child(type_button)
            .child(
                Button::new("rooms-draw-boundary")
                    .ghost()
                    .small()
                    .label("Draw boundary")
                    .disabled(!measured_any)
                    .tooltip("Draw boundary (Ctrl+Shift+D): a line divides rooms, an outline makes one")
                    .on_click(cx.listener(|ws, _, window, cx| ws.start_tool(Tool::Boundary(Vec::new()), window, cx))),
            )
            .child(
                Button::new("rooms-add-tag")
                    .ghost()
                    .small()
                    .label("Add room tag")
                    .disabled(!measured_any)
                    .tooltip("Name a space the drawing leaves unnamed")
                    .on_click(cx.listener(|ws, _, window, cx| ws.start_tool(Tool::Tag, window, cx))),
            )
            .child(
                Button::new("rooms-detect")
                    .ghost()
                    .small()
                    .label("Detect rooms in view")
                    .disabled(running)
                    .tooltip("Detect rooms in view (Ctrl+R)")
                    .on_click(cx.listener(|ws, _, window, cx| ws.detect_rooms(window, cx))),
            )
            .child(
                Button::new("rooms-export")
                    .ghost()
                    .small()
                    .label("Export to Excel…")
                    .disabled(!has_rooms)
                    .tooltip("Export rooms to Excel (Ctrl+Shift+E)")
                    .on_click(cx.listener(|ws, _, window, cx| ws.export_rooms(&ExportRooms, window, cx))),
            );
        let header = h_flex()
            .flex_wrap()
            .px_3()
            .py_0p5()
            .min_h_7()
            .gap_x_2()
            .gap_y_0p5()
            .border_b_1()
            .border_color(border)
            .child(summary)
            .child(unit_button)
            .child(names_button)
            .child(commands);
        // Room numbers found more than once: another copy of the floor was
        // measured too, and its rooms count again (DESIGN §5.2a).
        let repeated = measured.filter(|m| !m.repeated.is_empty()).map(|m| {
            let text: SharedString = format!(
                "{}: another copy of this floor was in view. Zoom to one copy, then press Ctrl+R.",
                etk_rooms::repeats::repeats_text(&m.repeated)
            )
            .into();
            h_flex()
                .id("rooms-repeated")
                .test_support()
                .aria_label(text.clone())
                .px_3()
                .py_1()
                .gap_2()
                .bg(theme.muted)
                .border_b_1()
                .border_color(border)
                .child(Icon::new(Lucide::CircleAlert).small().text_color(theme.danger))
                .child(div().flex_1().min_w_0().text_sm().child(text))
        });

        // Body: the table, or a status and the next step (DESIGN §9).
        let note = |title: String, next: &'static str| {
            v_flex()
                .id("rooms-note")
                .test_support()
                .aria_label(SharedString::from(title.clone()))
                .p_3()
                .gap_1()
                .child(div().child(title))
                .child(div().text_sm().text_color(muted).child(next))
                .into_any_element()
        };
        let body = match (rooms.outcome().map(|o| &**o), running) {
            (None, true) => note("Detecting rooms…".into(), ""),
            (None, false) => v_flex()
                .p_3()
                .gap_2()
                .items_start()
                .child(div().child("No rooms detected yet."))
                .child(
                    div()
                        .id("rooms-hint")
                        .test_support()
                        .aria_label(ROOMS_HINT)
                        .text_sm()
                        .text_color(muted)
                        .child(ROOMS_HINT),
                )
                .child(
                    Button::new("rooms-detect-first")
                        .primary()
                        .label("Detect rooms in view")
                        .on_click(cx.listener(|ws, _, window, cx| ws.detect_rooms(window, cx))),
                )
                .into_any_element(),
            (Some(Outcome::TooMuch(lines)), _) => note(
                format!("Too much in view to detect rooms: {} wall lines.", count(*lines)),
                "Zoom in to one floor plan and detect again.",
            ),
            (Some(Outcome::Failed(why)), _) => {
                note(format!("Room detection stopped: {why}."), "Zoom in to one floor plan and detect again.")
            }
            (Some(Outcome::Measured(m)), _) if m.tiny_in_unit() => note(
                format!(
                    "With {}, the plan in view is less than 1 m across, too small to hold rooms.",
                    unit_label(m.unit_m)
                ),
                "Choose the drawing unit (Rooms > Drawing unit), or zoom out to a floor.",
            ),
            (Some(Outcome::Measured(m)), _) if m.stopped_crowded() => note(
                "Wall lines in view are packed like hatching, so no rooms could be found.".into(),
                "Zoom in to a part without it, or outline the rooms (Draw boundary).",
            ),
            (Some(Outcome::Measured(m)), _) if m.rows() == 0 => {
                if m.lines == 0 {
                    note(
                        "No wall lines in view.".into(),
                        "Rooms are found from walls on layers named like WALL, COLS or GLAZ.",
                    )
                } else if m.found.untagged.is_empty() {
                    note("No closed rooms in view.".into(), "Rooms need walls that close them and a room name inside.")
                } else {
                    note(
                        format!(
                            "{} without room names in view.",
                            plural(m.found.untagged.len(), "closed space", "closed spaces")
                        ),
                        "Choose the layer with the room names (Names), or add room tags.",
                    )
                }
            }
            (Some(Outcome::Measured(m)), _) => {
                let column = |text: &'static str| div().child(text);
                let head = h_flex()
                    .px_3()
                    .h_7()
                    .gap_2()
                    .border_b_1()
                    .border_color(border)
                    .bg(theme.table_head)
                    .text_xs()
                    .text_color(muted)
                    .child(div().w(ICON_W).flex_none())
                    .child(column("Room").w(NUMBER_W).flex_none())
                    .child(column("Name").flex_1())
                    .child(column("Type").w(TYPE_W).flex_none())
                    .child(column("Area (m²)").w(AREA_W).flex_none().text_right())
                    .child(column("Perimeter (m)").w(PERIMETER_W).flex_none().text_right())
                    .child(
                        div()
                            .id("walls-header")
                            .w(WALLS_W)
                            .flex_none()
                            .text_right()
                            .child("Walls (m)")
                            .tooltip(|window, cx| {
                                Tooltip::new(
                                    "What wall finishes are measured on: the perimeter less the boundaries you drew, plus partitions inside your outlines. Doors are not taken off.",
                                )
                                .build(window, cx)
                            }),
                    );
                let total = h_flex()
                    .id("rooms-total")
                    .test_support()
                    .px_3()
                    .h_7()
                    .gap_2()
                    .border_t_1()
                    .border_color(theme.input)
                    .font_semibold()
                    .font_features(tnum())
                    .child(div().w(ICON_W).flex_none())
                    .child(div().w(NUMBER_W).flex_none().child("Total"))
                    .child(div().flex_1())
                    .child(div().w(TYPE_W).flex_none())
                    .child(div().w(AREA_W).flex_none().text_right().child(number(m.found.total_m2(), 2)))
                    .child(div().w(PERIMETER_W).flex_none())
                    .child(div().w(WALLS_W).flex_none());
                v_flex()
                    .size_full()
                    .child(head)
                    .child(
                        div()
                            .id("room-list")
                            .flex_1()
                            .min_h_0()
                            .relative()
                            .child(List::new(&open.room_list).small())
                            .when(keyboard_focused(&open.room_list, window, cx), |this| {
                                this.child(focus_ring("rooms-focus-ring", theme.ring))
                            }),
                    )
                    .when(!m.found.rooms.is_empty(), |this| this.child(total))
                    .into_any_element()
            }
        };
        v_flex()
            .size_full()
            .child(header)
            .children(repeated)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    /// The Quantities tab (DESIGN §5.2b): the items the typed rooms count
    /// towards; or what to do first.
    fn render_quantities(&self, open: &Open, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let rooms = open.rooms.read(cx);
        let takeoff = rooms.takeoff();
        let theme = cx.theme();
        let (muted, warning, border) = (theme.muted_foreground, theme.warning, theme.border);
        let mut summary = h_flex().flex_1().min_w_0().gap_3().text_sm();
        if !takeoff.lines.is_empty() {
            let list = rooms.setup().item_list.as_deref();
            // With an item list: how many of its items the rooms count
            // towards.
            let text: SharedString = match list {
                Some(list) => {
                    let bound = |l: &&etk_rooms::boq::Line| matches!(l.binding, etk_rooms::boq::Binding::Bound { .. });
                    let measured = takeoff.lines.iter().filter(bound).count();
                    format!("{} of {} measured", count(measured), plural(list.counts()[3], "item", "items"))
                }
                None => plural(takeoff.lines.len(), "item", "items"),
            }
            .into();
            summary = summary.child(div().id("items-summary").test_support().aria_label(text.clone()).child(text));
            // And how many rows carry a warning.
            let mut checked: Vec<usize> = takeoff.checks(list).iter().map(|c| c.line()).collect();
            checked.dedup();
            if !checked.is_empty() {
                let text: SharedString = format!("{} to check", plural(checked.len(), "item", "items")).into();
                summary = summary.child(
                    h_flex()
                        .id("items-to-check")
                        .test_support()
                        .aria_label(text.clone())
                        .gap_1()
                        .child(Icon::new(Lucide::TriangleAlert).small().text_color(warning))
                        .child(text)
                        .tooltip(|window, cx| {
                            Tooltip::new("Each row with a warning says what to check").build(window, cx)
                        }),
                );
            }
        }
        if rooms.measured().is_some() && !takeoff.untyped.is_empty() && !rooms.setup().types.is_empty() {
            let k = takeoff.untyped.len();
            let text: SharedString = format!("{} without a type", plural(k, "room", "rooms")).into();
            summary = summary.child(
                h_flex()
                    .id("rooms-untyped")
                    .test_support()
                    .aria_label(text.clone())
                    .gap_1()
                    .child(Icon::new(Lucide::TriangleAlert).small().text_color(warning))
                    .child(text)
                    .tooltip(|window, cx| Tooltip::new("They count towards no item").build(window, cx)),
            );
        }
        let header = h_flex().px_3().h_7().gap_2().border_b_1().border_color(border).child(summary).child(
            Button::new("quantities-export")
                .ghost()
                .small()
                .label("Export to Excel…")
                .disabled(!rooms.has_rooms())
                .tooltip("Export rooms to Excel (Ctrl+Shift+E)")
                .on_click(cx.listener(|ws, _, window, cx| ws.export_rooms(&ExportRooms, window, cx))),
        );
        let note = |title: &'static str, next: &'static str| {
            v_flex()
                .id("quantities-note")
                .test_support()
                .aria_label(title)
                .p_3()
                .gap_2()
                .items_start()
                .child(div().child(title))
                .child(div().text_sm().text_color(muted).child(next))
        };
        let body = if rooms.measured().is_none() {
            note("No rooms detected yet.", "Detect the rooms in view first (Ctrl+R).").into_any_element()
        } else if rooms.measured().is_some_and(|m| m.tiny_in_unit()) {
            note(
                "The plan in view is too small to hold rooms in this unit.",
                "Choose the drawing unit (Rooms > Drawing unit), or zoom out to a floor.",
            )
            .into_any_element()
        } else if rooms.setup().types.is_empty() {
            note("No room types yet.", "Add room types and their finishes in Room types, then give each room a type.")
                .child(
                    Button::new("quantities-add-type")
                        .label("Add room type")
                        .on_click(cx.listener(|ws, _, window, cx| ws.add_room_type(window, cx))),
                )
                .into_any_element()
        } else if takeoff.lines.is_empty() {
            note("Nothing to count yet.", "Give room types their finishes, and rooms their types.").into_any_element()
        } else {
            let column = |text: &'static str| div().child(text);
            let head = h_flex()
                .px_3()
                .h_7()
                .gap_2()
                .border_b_1()
                .border_color(border)
                .bg(theme.table_head)
                .text_xs()
                .text_color(muted)
                .child(div().w(ICON_W).flex_none())
                .child(column("Item").flex_1())
                .child(column("Unit").w(UNIT_W).flex_none())
                .child(column("Quantity").w(QUANTITY_W).flex_none().text_right());
            v_flex()
                .size_full()
                .child(head)
                .child(
                    div()
                        .id("item-list")
                        .flex_1()
                        .min_h_0()
                        .relative()
                        .child(List::new(&open.items).small())
                        .when(keyboard_focused(&open.items, window, cx), |this| {
                            this.child(focus_ring("items-focus-ring", theme.ring))
                        }),
                )
                .into_any_element()
        };
        v_flex().size_full().child(header).child(div().flex_1().min_h_0().child(body)).into_any_element()
    }

    fn render_issues(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(open) = &self.open else {
            return div().into_any_element();
        };
        let choose_fonts =
            fonts_missing(open.doc.read(cx).drawing()).then(|| Self::choose_fonts_button("issues-choose-fonts", cx));
        let theme = cx.theme();
        let issues = self.all_issues(cx);
        let rows =
            issues.iter().enumerate().map(|(i, issue)| {
                let (icon, color) = match issue.effect {
                    Effect::Missing => (Lucide::CircleAlert, theme.danger),
                    Effect::Approximate => (Lucide::TriangleAlert, theme.warning),
                    Effect::Note => (Lucide::Info, theme.muted_foreground),
                };
                h_flex()
                    .id(("issue", i))
                    .test_support()
                    .aria_label(format!("{}: {}", issue.title, issue.consequence))
                    .px_3()
                    .h_7()
                    .gap_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(Icon::new(icon).small().text_color(color))
                    .child(div().flex_none().child(issue.title.clone()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(theme.muted_foreground)
                            .child(issue.consequence.clone()),
                    )
                    .when_some(issue.path.clone(), |this, path| {
                        this.child(
                            Button::new(("copy-path", i)).small().ghost().label("Copy path").on_click(
                                move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(path.clone())),
                            ),
                        )
                    })
            });
        v_flex()
            .size_full()
            .bg(theme.background)
            .when_some(choose_fonts, |this, button| {
                this.child(
                    h_flex().px_3().h_7().gap_2().border_b_1().border_color(theme.border).justify_end().child(button),
                )
            })
            .child(
                div()
                    .id("issue-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .when(issues.is_empty(), |this| {
                        this.child(
                            div()
                                .p_3()
                                .text_color(theme.muted_foreground)
                                .child("Everything in this drawing could be shown."),
                        )
                    })
                    .children(rows),
            )
            .into_any_element()
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let mut left = h_flex().gap_3();
        let mut right = h_flex().gap_3();
        let prompt = self.open.as_ref().and_then(|o| tool_prompt(o.rooms.read(cx).tool()));
        if let Some(open) = &self.open {
            let n = open.issues.iter().filter(|i| i.effect != Effect::Note).count();
            if n > 0 {
                left = left.child(
                    Button::new("status-issues")
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(Lucide::TriangleAlert))
                        .label(if n == 1 { "1 issue".to_string() } else { format!("{} issues", count(n)) })
                        .tooltip("Show issues")
                        .on_click(cx.listener(|ws, _, _, cx| {
                            let showing = ws.issues_open && ws.bottom_tab == ISSUES_TAB;
                            ws.issues_open = !showing;
                            ws.bottom_tab = ISSUES_TAB;
                            cx.notify();
                        })),
                );
            }
            // Not while a tool runs: its prompt needs the room.
            if let Some(text) = layers_changed(open.doc.read(cx).changed_layers()).filter(|_| prompt.is_none()) {
                left = left
                    .child(div().id("status-layers-changed").test_support().aria_label(text.clone()).child(text))
                    .child(reset_layers_button("status-reset-layers", cx).xsmall());
            }
            let canvas = open.canvas.read(cx);
            let drawing = open.doc.read(cx).drawing();
            let (unit, decimals) = units(drawing.units);
            if let Some([x, y]) = canvas.cursor() {
                right = right.child(format!("X {}  Y {}", number(x, decimals), number(y, decimals)));
            }
            right = right.child(unit);
            if let Some(z) = canvas.zoom_percent() {
                let zoom: SharedString = format!("{}%", number(z, if z < 10.0 { 1 } else { 0 })).into();
                let ws = cx.entity().downgrade();
                right = right.child(
                    Button::new("status-zoom")
                        .ghost()
                        .xsmall()
                        .label(zoom)
                        // The number alone does not say what 100% is.
                        .tooltip("Zoom (100% is the view the drawing opened at)")
                        // Opens above, right-aligned; closing gives focus
                        // back to what had it (usually the drawing).
                        .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, cx| match ws.upgrade() {
                            Some(ws) => ws.read(cx).zoom_menu(menu, cx),
                            None => menu,
                        }),
                );
            }
        }
        if let Some(prompt) = prompt {
            let shown = crate::format::ltr(&prompt);
            left = left.child(div().id("tool-prompt").test_support().aria_label(prompt).child(shown));
        }
        if let Some(open) = self.open.as_ref().filter(|o| o.rooms.read(cx).shows_progress()) {
            let rooms = open.rooms.clone();
            left = left.child("Detecting rooms…").child(
                Button::new("status-cancel-rooms")
                    .ghost()
                    .xsmall()
                    .label("Cancel")
                    .on_click(move |_, _, cx| rooms.update(cx, |r, cx| r.cancel(cx))),
            );
        }
        if let Some(opening) = self.opening.as_ref().filter(|o| o.shown) {
            left = left
                .child(format!("Opening {}…", file_name(&opening.path)))
                .child(div().w(px(120.)).child(
                    Progress::new("status-progress").value(overall_progress(opening.stage, opening.fraction) * 100.0),
                ))
                .child(
                    Button::new("status-cancel")
                        .ghost()
                        .xsmall()
                        .label("Cancel")
                        .on_click(cx.listener(|ws, _, _, cx| ws.cancel_open(cx))),
                );
        }
        h_flex()
            .h(px(24.))
            .px_2()
            .gap_3()
            .border_t_1()
            .border_color(theme.status_bar_border)
            .bg(theme.status_bar)
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(left)
            .child(div().flex_1())
            .child(right)
    }
}

/// One notification about room setup files at a time.
struct SetupNote;

/// One notification about the item list at a time.
struct ItemListNote;

/// Layers changed from the file, for the Layers tab and the status bar:
/// "Layers changed: 5 off", "Layers changed: 5 off, 1 on".
fn layers_changed((off, on): (usize, usize)) -> Option<String> {
    let changes = match (off, on) {
        (0, 0) => return None,
        (off, 0) => format!("{} off", count(off)),
        (0, on) => format!("{} on", count(on)),
        (off, on) => format!("{} off, {} on", count(off), count(on)),
    };
    Some(format!("Layers changed: {changes}"))
}

/// Reset layers, where the layers changed from the file show (DESIGN §6.3).
fn reset_layers_button(id: &'static str, cx: &Context<Workspace>) -> Button {
    Button::new(id)
        .ghost()
        .label("Reset layers")
        .tooltip("Turn every layer on or off as the file has it")
        .on_click(cx.listener(|ws, _, _, cx| ws.with_doc(cx, |d, cx| d.reset_layers(cx))))
}

/// Which undo history a step belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UndoTarget {
    Layers,
    Rooms,
}

/// The status bar's prompt while a tool runs (DESIGN §5.2b, §5.2d).
fn tool_prompt(tool: Option<&Tool>) -> Option<String> {
    Some(match tool? {
        Tool::Boundary(points) if points.is_empty() => "Draw boundary: click the first point. Esc cancels.".into(),
        Tool::Boundary(points) if points.len() < 3 => {
            "Draw boundary: click the next point. Enter ends a line; Backspace removes a point.".into()
        }
        Tool::Boundary(_) => {
            "Draw boundary: click the next point. Enter ends a line; click the first point to close an outline.".into()
        }
        Tool::Tag => "Add room tag: click in the space to name. Esc cancels.".into(),
        Tool::Paint { name, last } => match last {
            None => format!("Give rooms the type {name}: click rooms. Shift+click takes it off; Enter ends."),
            Some(Painted::Given(t)) => {
                let is = if t.many() { "are" } else { "is" };
                format!("{} {is} {name}. Click the next room; Enter ends.", t.who())
            }
            Some(Painted::TakenOff(t)) => {
                let has = if t.many() { "have" } else { "has" };
                format!("{} {has} no type now. Click the next room; Enter ends.", t.who())
            }
            Some(Painted::NotThisType(t)) => {
                let isnt = if t.many() { "aren't" } else { "isn't" };
                format!("{} {isnt} {name}, so there was nothing to take off.", t.who())
            }
            Some(Painted::NoKey) => {
                "That room has no number or name, so it can't take a type. Add a room tag first.".into()
            }
        },
    })
}

/// The room types to choose for room `number`, the current one checked,
/// then "No type".
/// The Room names menu of the Rooms header: the same lines as Rooms > Room
/// names (`names_items`), running the same commands.
fn names_menu(menu: PopupMenu, auto: NamesItem, layers: Vec<NamesItem>) -> PopupMenu {
    use gpui_kit::component::menu::PopupMenuItem;
    let item = |i: NamesItem| {
        PopupMenuItem::new(i.label)
            .action(Box::new(ReadRoomNames { layer: i.layer }))
            .checked(i.checked)
            .disabled(i.disabled)
    };
    layers.into_iter().fold(menu.item(item(auto)).separator(), |menu, i| menu.item(item(i)))
}

/// A layer name short enough for a button; the tooltip has all of it.
fn clip(name: &str) -> String {
    const MOST: usize = 32;
    if name.chars().count() <= MOST { name.to_string() } else { name.chars().take(MOST - 1).chain(['…']).collect() }
}

fn type_items(
    mut menu: PopupMenu,
    rooms: &gpui_kit::WeakEntity<Rooms>,
    key: &etk_rooms::boq::RoomKey,
    who: &Typed,
    types: &[String],
    current: Option<&str>,
) -> PopupMenu {
    use gpui_kit::component::menu::PopupMenuItem;
    let choose = |name: Option<String>| {
        let (rooms, key) = (rooms.clone(), key.clone());
        move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
            if let Some(rooms) = rooms.upgrade() {
                rooms.update(cx, |r, cx| r.set_type(&key, name.as_deref(), cx));
            }
        }
    };
    // A type given by name reaches every room of that name: say so first.
    if let Some(reach) = who.reach() {
        menu = menu.label(crate::format::ltr(&reach)).separator();
    }
    if types.is_empty() {
        menu = menu.item(PopupMenuItem::new("No room types yet").disabled(true));
    }
    for t in types {
        menu = menu.item(
            PopupMenuItem::new(crate::format::ltr(t))
                .checked(current == Some(t.as_str()))
                .on_click(choose(Some(t.clone()))),
        );
    }
    menu.separator().item(PopupMenuItem::new("No type").checked(current.is_none()).on_click(choose(None)))
}
