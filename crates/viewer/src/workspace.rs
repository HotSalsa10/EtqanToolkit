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
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, Theme, TitleBar,
    button::{Button, ButtonVariants as _},
    h_flex,
    list::{List, ListState},
    menu::AppMenuBar,
    progress::Progress,
    resizable::{h_resizable, resizable_panel, v_resizable},
    tab::{Tab, TabBar},
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, ExternalPaths, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, px,
};

use crate::actions::*;
use crate::canvas::DrawingCanvas;
use crate::document::{DrawingDoc, LoadEvent, STAGES, file_name, overall_progress, start_load};
use crate::format::{count, number, units};
use crate::issues::{Effect, Issue, issues, summary};
use crate::layers::LayerList;
use crate::sheets::SheetList;

pub const APP_NAME: &str = "Etqan Toolkit";

/// Background work shows nothing for its first 300 ms (DESIGN §7).
const REVEAL_AFTER: Duration = Duration::from_millis(300);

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
}

pub struct Workspace {
    focus: FocusHandle,
    menu_bar: Entity<AppMenuBar>,
    open: Option<Open>,
    opening: Option<Opening>,
    failure: Option<Failure>,
    failure_details: bool,
    layers_open: bool,
    issues_open: bool,
    left_tab: usize,
    window_title: SharedString,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub fn new(menu_bar: Entity<AppMenuBar>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let theme_changed = cx.observe_global::<Theme>(|ws, cx| ws.apply_canvas_style(cx));
        Self {
            focus,
            menu_bar,
            open: None,
            opening: None,
            failure: None,
            failure_details: false,
            layers_open: true,
            issues_open: false,
            left_tab: 0,
            window_title: SharedString::default(),
            _subscriptions: vec![theme_changed],
        }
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
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dwg")) {
            self.failure = Some(Failure {
                reason: "Only .dwg files can be opened.".into(),
                details: path.display().to_string(),
                path,
            });
            cx.notify();
            return;
        }
        self.cancel_open(cx);
        self.failure = None;
        let cancel = Arc::new(AtomicBool::new(false));
        let mut events = start_load(path.clone(), cancel.clone());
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
                        self.failure = Some(Failure { reason: explain(&e, &path), details: format!("{e:#}"), path });
                        self.failure_details = false;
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
        let style = Self::canvas_style(cx);
        let found_issues = issues(&drawing);
        let found_summary = summary(&drawing);
        let doc = cx.new(|_| DrawingDoc::new(drawing));
        let canvas = cx.new(|cx| DrawingCanvas::new(doc.clone(), style, cx));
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

    fn close(&mut self, _: &CloseDrawing, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_open(cx);
        self.open = None;
        self.failure = None;
        window.focus(&self.focus, cx);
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

    fn selected_layer(&self, cx: &App) -> Option<usize> {
        self.open.as_ref()?.layers.read(cx).delegate().selected_layer()
    }

    fn sync_title(&mut self, window: &mut Window) {
        let path = self.opening.as_ref().map(|o| &o.path).or(self.open.as_ref().map(|o| &o.path));
        let title: SharedString = match path {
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
fn explain(e: &anyhow::Error, path: &Path) -> String {
    if let Some(io) = e.downcast_ref::<std::io::Error>() {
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
                    .on_action(cx.listener(|ws, _: &PreviousView, _, cx| ws.with_canvas(cx, |c, cx| c.go_back(cx))))
                    .on_action(cx.listener(|ws, _: &NextView, _, cx| ws.with_canvas(cx, |c, cx| c.go_forward(cx))))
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
            h_flex().flex_1().h_full().gap_2().child(div().h_full().flex_none().child(self.menu_bar.clone())).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(self.window_title.clone()),
            ),
        )
    }

    fn render_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let rem = window.rem_size();
        let has_drawing = self.open.is_some();
        h_resizable("workspace-columns")
            .child(
                resizable_panel()
                    .size(rem * 20.0)
                    .size_range(rem * 14.0..rem * 34.0)
                    // Docks keep their size; the canvas takes window changes.
                    .fixed()
                    // Present in every state so the layout never jumps (DESIGN §10).
                    .visible(self.layers_open)
                    .child(self.render_left_dock(cx)),
            )
            .child(
                resizable_panel().child(
                    v_resizable("workspace-rows").child(resizable_panel().child(self.render_center(window, cx))).child(
                        resizable_panel()
                            .size(rem * 16.0)
                            .size_range(rem * 8.0..rem * 60.0)
                            .fixed()
                            .visible(has_drawing && self.issues_open)
                            .child(self.render_issues(cx)),
                    ),
                ),
            )
            .into_any_element()
    }

    fn render_left_dock(&self, cx: &mut Context<Self>) -> AnyElement {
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
                    div().flex_1().min_h_0().child(List::new(&open.layers).small().search_placeholder("Filter layers")),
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
                .child(List::new(&open.sheets).small().search_placeholder("Filter sheets"))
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
            .child(div().flex_1().min_h_0().child(open.canvas.clone()))
            .into_any_element()
    }

    fn render_banner(
        &self,
        icon: Icon,
        text: SharedString,
        about_issues: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .px_3()
            .py_1()
            .gap_2()
            .bg(theme.muted)
            .border_b_1()
            .border_color(theme.border)
            .child(icon.small().text_color(if about_issues { theme.warning } else { theme.danger }))
            .child(div().flex_1().min_w_0().truncate().text_sm().child(text))
            .when(about_issues, |this| {
                this.child(Button::new("show-issues").small().ghost().label("Show issues").on_click(cx.listener(
                    |ws, _, _, cx| {
                        ws.issues_open = true;
                        cx.notify();
                    },
                )))
            })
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

    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .child(div().text_xl().font_semibold().child("No drawing open"))
            .child(div().text_color(theme.muted_foreground).child("Drop a .dwg file here or press Ctrl+O."))
            .child(
                Button::new("open-drawing")
                    .primary()
                    .label("Open drawing…")
                    .on_click(cx.listener(|ws, _, window, cx| ws.prompt_open(&OpenDrawing, window, cx))),
            )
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
                right = right.child(div().id("status-zoom").test_support().aria_label(zoom.clone()).child(zoom));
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
