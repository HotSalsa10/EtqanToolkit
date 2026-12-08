//! An open drawing and the work of opening one.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use etk_drawing::{Drawing, LoadOptions, Stage};
use futures::channel::mpsc;
use gpui_kit::{Context, SharedString};

/// What the loading thread reports.
pub(crate) enum LoadEvent {
    Progress(Stage, f32),
    Done(anyhow::Result<Drawing>),
}

/// Open `path` on its own thread, looking for fonts in `font_dirs`.
/// Progress and the result arrive on the returned channel. Setting `cancel`
/// stops at the next stage boundary.
pub(crate) fn start_load(
    path: PathBuf,
    font_dirs: Vec<PathBuf>,
    cancel: Arc<AtomicBool>,
) -> mpsc::UnboundedReceiver<LoadEvent> {
    let (tx, rx) = mpsc::unbounded();
    let progress_tx = tx.clone();
    let opts = LoadOptions {
        font_dirs,
        progress: Some(Arc::new(move |stage, fraction| {
            let _ = progress_tx.unbounded_send(LoadEvent::Progress(stage, fraction));
        })),
        cancel: Some(cancel),
    };
    let spawned = std::thread::Builder::new().name("open-drawing".into()).spawn(move || {
        // A reader panic on a damaged file must end as an error, not a hang.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| etk_drawing::load(&path, &opts)))
            .unwrap_or_else(|panic| {
                let why = panic
                    .downcast_ref::<&str>()
                    .map(|s| s.to_string())
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_default();
                Err(anyhow::anyhow!("the DWG reader stopped on this file: {why}"))
            });
        let _ = tx.unbounded_send(LoadEvent::Done(result));
        // Loading frees about four times what the drawing keeps (D01: 2.4 GB
        // peak, ~0.5 GB kept). That memory belongs to this thread's mimalloc
        // heap; return it to the system before the thread ends. A no-op if the
        // app uses another allocator.
        unsafe { libmimalloc_sys::mi_collect(true) };
    });
    if let Err(e) = spawned {
        // The channel's other sender was moved into the failed closure and
        // dropped, so report through a fresh channel.
        let (tx, rx) = mpsc::unbounded();
        let _ = tx.unbounded_send(LoadEvent::Done(Err(anyhow::anyhow!("could not start loading: {e}"))));
        return rx;
    }
    rx
}

/// Folders that may hold the SHX fonts drawings use, the first to have a
/// font winning: `ETK_FONT_DIRS` (development; separated like PATH), the
/// folders the user chose, then AutoCAD's Fonts folders on Windows.
pub(crate) fn font_dirs(chosen: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> =
        std::env::var_os("ETK_FONT_DIRS").map(|v| std::env::split_paths(&v).collect()).unwrap_or_default();
    dirs.extend_from_slice(chosen);
    if cfg!(windows) {
        for root in ["C:\\Program Files\\Autodesk", "C:\\Program Files (x86)\\Autodesk"] {
            let Ok(entries) = std::fs::read_dir(root) else {
                continue;
            };
            for entry in entries.flatten() {
                let fonts = entry.path().join("Fonts");
                if entry.file_name().to_string_lossy().starts_with("AutoCAD") && fonts.is_dir() {
                    dirs.push(fonts);
                }
            }
        }
    }
    dirs
}

/// Overall progress (0–1) from a stage and its fraction. Weights follow
/// measured times on the large benchmark drawings (ADR-0001): reading about a
/// third, preparing geometry about half, indexing the rest.
pub(crate) fn overall_progress(stage: Stage, fraction: f32) -> f32 {
    let (start, end) = match stage {
        Stage::Reading => (0.0, 0.3),
        Stage::Compiling => (0.3, 0.9),
        Stage::Indexing => (0.9, 1.0),
    };
    // A finished stage lands exactly on the next one's start, so rounding never moves the bar back.
    let p = if fraction >= 1.0 { end } else { start + (end - start) * fraction.max(0.0) };
    p.min(0.99)
}

/// The stage names shown while opening (docs/DESIGN.md §10).
pub(crate) const STAGES: [(Stage, &str); 3] =
    [(Stage::Reading, "Reading file"), (Stage::Compiling, "Preparing geometry"), (Stage::Indexing, "Finishing")];

pub(crate) fn file_name(path: &Path) -> SharedString {
    path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.display().to_string()).into()
}

/// A number for each undoable change, increasing, so changes to layers and
/// to rooms undo in the order they were made.
fn next_step() -> u64 {
    static STEP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    STEP.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The latest new change to a drawing's layers or rooms, shared by their two
/// undo histories. Redo puts back only what was undone since: after a new
/// change, of either kind, there is nothing to redo, as in any editor.
#[derive(Clone, Debug, Default)]
pub(crate) struct Latest(Arc<std::sync::atomic::AtomicU64>);

impl Latest {
    /// A new change: its step number, which is now the latest.
    pub(crate) fn new_change(&self) -> u64 {
        let step = next_step();
        self.0.store(step, std::sync::atomic::Ordering::Relaxed);
        step
    }

    pub(crate) fn get(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// An open drawing and the user's view state that belongs to it: which
/// layers are on. Layer changes never touch the DWG; they are undoable.
pub struct DrawingDoc {
    drawing: Arc<Drawing>,
    visible: Arc<Vec<bool>>,
    /// Each with its step number ([`next_step`]); redo's also with the
    /// latest change when it was undone ([`Latest`]).
    undo: Vec<(u64, Arc<Vec<bool>>)>,
    redo: Vec<(u64, u64, Arc<Vec<bool>>)>,
    latest: Latest,
    /// Visibility before Isolate, restored by Unisolate.
    before_isolate: Option<Arc<Vec<bool>>>,
}

impl DrawingDoc {
    /// `changes`: layers the user turned on or off last time, by name.
    pub(crate) fn new(drawing: Drawing, changes: &BTreeMap<String, bool>) -> Self {
        // Layers off or frozen in the DWG start off, so the drawing looks as its
        // author left it; then the user's own changes apply on top.
        let visible = Arc::new(
            drawing
                .layers
                .iter()
                .map(|l| changes.get(&l.name).copied().unwrap_or_else(|| l.visible_in_file()))
                .collect(),
        );
        Self {
            drawing: Arc::new(drawing),
            visible,
            undo: Vec::new(),
            redo: Vec::new(),
            latest: Latest::default(),
            before_isolate: None,
        }
    }

    /// The marker of the latest change, for the room setup's history.
    pub(crate) fn latest(&self) -> Latest {
        self.latest.clone()
    }

    pub fn drawing(&self) -> &Arc<Drawing> {
        &self.drawing
    }

    pub fn visible(&self) -> &Arc<Vec<bool>> {
        &self.visible
    }

    /// Layers whose state differs from the file, by name, to remember.
    pub fn layer_changes(&self) -> BTreeMap<String, bool> {
        let layers = &self.drawing.layers;
        layers
            .iter()
            .zip(self.visible.iter())
            .filter(|(l, on)| l.visible_in_file() != **on)
            .map(|(l, on)| (l.name.clone(), *on))
            .collect()
    }

    /// How many layers are off, and how many on, that the file has the
    /// other way.
    pub fn changed_layers(&self) -> (usize, usize) {
        let layers = self.drawing.layers.iter().zip(self.visible.iter());
        layers
            .filter(|(l, on)| l.visible_in_file() != **on)
            .fold((0, 0), |(off, on), (_, &now)| if now { (off, on + 1) } else { (off + 1, on) })
    }

    /// Turn every layer on or off as the file has it, as one undo step.
    /// Isolate ends with it.
    pub fn reset_layers(&mut self, cx: &mut Context<Self>) {
        let next = self.drawing.layers.iter().map(|l| l.visible_in_file()).collect();
        self.apply(next, cx);
        self.before_isolate = None;
        cx.notify();
    }

    /// The step Undo would take back, to order it among other undoable changes.
    pub fn undo_step(&self) -> Option<u64> {
        self.undo.last().map(|(step, _)| *step)
    }

    pub fn redo_step(&self) -> Option<u64> {
        self.redo.last().filter(|(_, at, _)| *at == self.latest.get()).map(|(step, ..)| *step)
    }

    pub fn is_isolated(&self) -> bool {
        self.before_isolate.is_some()
    }

    fn apply(&mut self, next: Vec<bool>, cx: &mut Context<Self>) {
        if next == *self.visible {
            return;
        }
        self.undo.push((self.latest.new_change(), self.visible.clone()));
        self.redo.clear();
        self.visible = Arc::new(next);
        cx.notify();
    }

    pub fn toggle_layer(&mut self, layer: usize, cx: &mut Context<Self>) {
        let mut next = (*self.visible).clone();
        if let Some(v) = next.get_mut(layer) {
            *v = !*v;
            self.apply(next, cx);
        }
    }

    /// Turn every layer off except `layers` (AutoCAD LAYISO, off mode).
    pub fn isolate(&mut self, layers: &[usize], cx: &mut Context<Self>) {
        if layers.is_empty() {
            return;
        }
        let saved = self.before_isolate.clone().unwrap_or_else(|| self.visible.clone());
        let next = (0..self.visible.len()).map(|i| layers.contains(&i)).collect();
        self.apply(next, cx);
        self.before_isolate = Some(saved);
    }

    /// Restore the layers exactly as they were before Isolate (LAYUNISO).
    pub fn unisolate(&mut self, cx: &mut Context<Self>) {
        if let Some(saved) = self.before_isolate.take() {
            self.apply((*saved).clone(), cx);
            cx.notify();
        }
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if let Some((step, prev)) = self.undo.pop() {
            self.redo.push((step, self.latest.get(), std::mem::replace(&mut self.visible, prev)));
            self.before_isolate = None;
            cx.notify();
        }
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        if self.redo_step().is_none() {
            self.redo.clear();
            return;
        }
        if let Some((step, _, next)) = self.redo.pop() {
            self.undo.push((step, std::mem::replace(&mut self.visible, next)));
            self.before_isolate = None;
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_only_moves_forward_through_the_stages_and_never_reaches_100() {
        let mut last = -1.0;
        for (stage, _) in STAGES {
            for f in [0.0, 0.5, 1.0] {
                let p = overall_progress(stage, f);
                assert!(p >= last, "{stage:?} {f}: {p} < {last}");
                assert!(p < 1.0);
                last = p;
            }
        }
    }
}
