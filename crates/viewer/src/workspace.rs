//! The window's content (docs/DESIGN.md §5.1, §10): title bar with menus,
//! Layers and Sheets on the left, the canvas, Issues at the bottom and the
//! status bar. Owns the open drawing and the work of opening one.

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
    Anchor, AnyElement, App, AppContext as _, ClipboardItem, Context, Div, Entity, ExternalPaths, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, px,
};

use crate::actions::*;
use crate::canvas::{DrawingCanvas, focus_ring};
use crate::document::{DrawingDoc, LoadEvent, STAGES, file_name, font_dirs, overall_progress, start_load};
use crate::format::{count, number, units};
use crate::issues::{Effect, Issue, fonts_missing, issues, summary};
use crate::layers::LayerList;
use crate::persist::{self, DrawingMemory, Layout, Persist, RecentDrawing, same_path};
use crate::recent::{RecentList, check_exist};
use crate::sheets::SheetList;

pub const APP_NAME: &str = "Etqan Toolkit";

/// Background work shows nothing for its first 300 ms (DESIGN §7).
const REVEAL_AFTER: Duration = Duration::from_millis(300);
/// The regions F6 and Shift+F6 move between (DESIGN §11), in order. The
/// right dock comes later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    MenuBar,
    LeftPanel,
    Drawing,
    BottomPanel,
}

/// A drawing reopened at start-up counts as safe after this long on screen.
const RESTORE_SAFE_AFTER: Duration = Duration::from_secs(5);

struct Open {
    path: PathBuf,
    doc: Entity<DrawingDoc>,
    canvas: Entity<DrawingCanvas>,
    layers: Entity<ListState<LayerList>>,
    sheets: Entity<ListState<SheetList>>,
    issues: Vec<Issue>,
    summary: Option<String>,
    banner_dismissed: bool,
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
    window_title: SharedString,
    recent: Entity<ListState<RecentList>>,
    /// The recent list as last shown, to refresh only on change.
    recent_seen: Vec<RecentDrawing>,
    columns: Entity<ResizableState>,
    rows: Entity<ResizableState>,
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
        ];
        let mut ws = Self {
            focus,
            regions: std::array::from_fn(|_| cx.focus_handle()),
            menu_bar,
            open: None,
            opening: None,
            failure: None,
            failure_details: false,
            layers_open: layout.layers_open,
            issues_open: layout.issues_open,
            left_tab: layout.left_tab.min(1),
            window_title: SharedString::default(),
            recent,
            recent_seen: Vec::new(),
            columns: cx.new(|_| ResizableState::default()),
            rows: cx.new(|_| ResizableState::default()),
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
                return if self.left_tab == 0 {
                    open.layers.update(cx, |l, cx| l.focus(window, cx))
                } else {
                    open.sheets.update(cx, |l, cx| l.focus(window, cx))
                };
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
        // Sizes are known only for docks on screen; others keep their last size.
        let width = |state: &Entity<ResizableState>, ix: usize| state.read(cx).sizes().get(ix).map(|s| f32::from(*s));
        if self.layers_open
            && let Some(w) = width(&self.columns, 0).filter(|w| *w > 1.0)
        {
            layout.left_width = Some(w);
        }
        if self.open.is_some()
            && self.issues_open
            && let Some(h) = width(&self.rows, 1).filter(|h| *h > 1.0)
        {
            layout.bottom_height = Some(h);
        }
        layout
    }

    /// The canvas matches the interface theme: dark UI with AutoCAD's dark
    /// model space, light UI with white (DESIGN §4.2).
    fn canvas_style(cx: &App) -> CanvasStyle {
        if cx.theme().mode.is_dark() { CanvasStyle::DARK } else { CanvasStyle::LIGHT }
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
        let canvas = cx.new(|cx| DrawingCanvas::new(doc.clone(), style, memory.view, cx));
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
            issues: found_issues,
            summary: found_summary,
            banner_dismissed: false,
            _subscriptions: subscriptions,
        });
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
        self.failure = None;
        self.sync_recent(true, cx);
        self.focus_recent(window, cx);
        cx.notify();
    }

    fn open_recent(&mut self, action: &OpenRecent, window: &mut Window, cx: &mut Context<Self>) {
        self.open_path(action.path.clone(), window, cx);
    }

    fn reset_layout(&mut self, _: &ResetLayout, _: &mut Window, cx: &mut Context<Self>) {
        self.layers_open = true;
        self.issues_open = false;
        self.left_tab = 0;
        // Fresh split states take the panels' starting sizes again.
        self.columns = cx.new(|_| ResizableState::default());
        self.rows = cx.new(|_| ResizableState::default());
        persist::update(cx, |s| s.layout = Layout::default());
        cx.notify();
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
            .menu_with_disabled("Undo", Box::new(Undo), !doc.has_undo())
            .menu_with_disabled("Redo", Box::new(Redo), !doc.has_redo())
            .menu_with_disabled("Unisolate layers", Box::new(UnisolateLayers), !doc.is_isolated())
    }

    /// The view commands both drawing menus share, with Previous and Next
    /// view greyed when there is nowhere to go.
    fn view_items(&self, menu: PopupMenu, cx: &App) -> PopupMenu {
        let Some(open) = &self.open else { return menu };
        let canvas = open.canvas.read(cx);
        menu.menu("Zoom to main content", Box::new(ZoomToContent))
            .menu("Zoom extents", Box::new(ZoomExtents))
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
        .separator()
        .menu_with_disabled("Undo", Box::new(Undo), !doc.has_undo())
        .menu_with_disabled("Redo", Box::new(Redo), !doc.has_redo())
    }

    fn selected_layer(&self, cx: &App) -> Option<usize> {
        self.open.as_ref()?.layers.read(cx).delegate().selected_layer()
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
                this.on_action(cx.listener(|ws, _: &ZoomIn, _, cx| ws.with_canvas(cx, |c, cx| c.zoom_in(cx))))
                    .on_action(cx.listener(|ws, _: &ZoomOut, _, cx| ws.with_canvas(cx, |c, cx| c.zoom_out(cx))))
                    .on_action(
                        cx.listener(|ws, _: &ZoomToContent, _, cx| ws.with_canvas(cx, |c, cx| c.zoom_to_content(cx))),
                    )
                    .on_action(cx.listener(|ws, _: &ZoomExtents, _, cx| ws.with_canvas(cx, |c, cx| c.zoom_extents(cx))))
            })
            .when(self.canvas_state(cx, |c| c.can_go_back()), |this| {
                this.on_action(cx.listener(|ws, _: &PreviousView, _, cx| ws.with_canvas(cx, |c, cx| c.go_back(cx))))
            })
            .when(self.canvas_state(cx, |c| c.can_go_forward()), |this| {
                this.on_action(cx.listener(|ws, _: &NextView, _, cx| ws.with_canvas(cx, |c, cx| c.go_forward(cx))))
            })
            .when(self.doc_state(cx, |d| d.has_undo()), |this| {
                this.on_action(cx.listener(|ws, _: &Undo, _, cx| ws.with_doc(cx, |d, cx| d.undo(cx))))
            })
            .when(self.doc_state(cx, |d| d.has_redo()), |this| {
                this.on_action(cx.listener(|ws, _: &Redo, _, cx| ws.with_doc(cx, |d, cx| d.redo(cx))))
            })
            .when(self.doc_state(cx, |d| d.is_isolated()), |this| {
                this.on_action(cx.listener(|ws, _: &UnisolateLayers, _, cx| ws.with_doc(cx, |d, cx| d.unisolate(cx))))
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
        let left = clamp(layout.left_width, 20.0 * r, (14.0 * r, 34.0 * r), f32::from(window_size.width) * 0.5);
        let bottom = clamp(layout.bottom_height, 16.0 * r, (8.0 * r, 60.0 * r), f32::from(window_size.height) * 0.6);
        h_resizable("workspace-columns")
            .with_state(&self.columns)
            .child(
                resizable_panel()
                    .size(left)
                    .size_range(rem * 14.0..rem * 34.0)
                    // Docks keep their size; the canvas takes window changes.
                    .fixed()
                    // Present in every state so the layout never jumps (DESIGN §10).
                    .visible(self.layers_open)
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
                                .size_range(rem * 8.0..rem * 60.0)
                                .fixed()
                                .visible(has_drawing && self.issues_open)
                                .child(self.region(Region::BottomPanel, self.render_issues(cx))),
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
            .child(Tab::new().label("Sheets"));
        let theme = cx.theme();
        let loading = self.opening.as_ref().is_some_and(|o| o.shown);
        let placeholder = match (&self.open, loading) {
            (_, true) if self.left_tab == 0 => Some("Reading layers…"),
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
        let has_selection = open.layers.read(cx).delegate().selected_layer().is_some();
        let content = if self.left_tab == 0 {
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
                    move |menu, _, cx| match ws.upgrade() {
                        Some(ws) => ws.read(cx).drawing_menu(menu, cx),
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

    fn render_issues(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(open) = &self.open else {
            return div().into_any_element();
        };
        let choose_fonts =
            fonts_missing(open.doc.read(cx).drawing()).then(|| Self::choose_fonts_button("issues-choose-fonts", cx));
        let theme = cx.theme();
        let rows =
            open.issues.iter().enumerate().map(|(i, issue)| {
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
            .child(
                h_flex()
                    .px_3()
                    .h_7()
                    .gap_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(div().flex_1().text_sm().font_semibold().child(format!("Issues ({})", open.issues.len())))
                    .children(choose_fonts)
                    .child(
                        Button::new("close-issues")
                            .small()
                            .ghost()
                            .icon(Icon::new(Lucide::X))
                            .tooltip("Close (Ctrl+J)")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.issues_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("issue-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .when(open.issues.is_empty(), |this| {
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
        if let Some(open) = &self.open {
            let n = open.issues.iter().filter(|i| i.effect != Effect::Note).count();
            if n > 0 {
                left = left.child(
                    Button::new("status-issues")
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(Lucide::TriangleAlert))
                        .label(if n == 1 { "1 issue".to_string() } else { format!("{} issues", count(n)) })
                        .tooltip("Show issues (Ctrl+J)")
                        .on_click(cx.listener(|ws, _, _, cx| {
                            ws.issues_open = !ws.issues_open;
                            cx.notify();
                        })),
                );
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
