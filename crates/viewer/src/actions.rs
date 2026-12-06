//! Commands. Each one is a GPUI action with one name, reachable from a menu
//! (docs/DESIGN.md §6.4). Keys follow AutoCAD and Windows conventions.

use gpui_kit::{App, KeyBinding, actions};

/// Key context of the whole window.
pub(crate) const WORKSPACE: &str = "Workspace";
/// Key context of the drawing canvas.
pub(crate) const CANVAS: &str = "Canvas";

actions!(
    viewer,
    [
        /// Choose a DWG file and open it.
        OpenDrawing,
        /// Close the open drawing.
        CloseDrawing,
        /// Stop opening a drawing.
        CancelOpen,
        ZoomIn,
        ZoomOut,
        /// Fit all sheets, leaving out stray objects far away.
        ZoomToContent,
        /// Fit everything, stray objects included.
        ZoomExtents,
        PreviousView,
        NextView,
        PanLeft,
        PanRight,
        PanUp,
        PanDown,
        NudgeLeft,
        NudgeRight,
        NudgeUp,
        NudgeDown,
        ToggleLayersPanel,
        ToggleIssuesPanel,
        ToggleAllPanels,
        /// Undo the last layer change.
        Undo,
        Redo,
        /// Turn every layer off except the selected one.
        IsolateLayer,
        /// Put layers back as they were before Isolate.
        UnisolateLayers,
        /// Turn the selected layer on or off.
        ToggleSelectedLayer,
        /// Search every command by name.
        OpenCommandPalette,
    ]
);

pub(crate) fn bind_keys(cx: &mut App) {
    let ws = Some(WORKSPACE);
    let canvas = Some(CANVAS);
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-p", OpenCommandPalette, ws),
        KeyBinding::new("ctrl-o", OpenDrawing, ws),
        KeyBinding::new("ctrl-w", CloseDrawing, ws),
        KeyBinding::new("ctrl-=", ZoomIn, ws),
        KeyBinding::new("ctrl-+", ZoomIn, ws),
        KeyBinding::new("ctrl--", ZoomOut, ws),
        KeyBinding::new("ctrl-0", ZoomToContent, ws),
        KeyBinding::new("alt-left", PreviousView, ws),
        KeyBinding::new("alt-right", NextView, ws),
        KeyBinding::new("ctrl-shift-l", ToggleLayersPanel, ws),
        KeyBinding::new("ctrl-j", ToggleIssuesPanel, ws),
        KeyBinding::new("ctrl-m", ToggleAllPanels, ws),
        KeyBinding::new("ctrl-z", Undo, ws),
        KeyBinding::new("ctrl-y", Redo, ws),
        KeyBinding::new("ctrl-shift-z", Redo, ws),
        KeyBinding::new("left", PanLeft, canvas),
        KeyBinding::new("right", PanRight, canvas),
        KeyBinding::new("up", PanUp, canvas),
        KeyBinding::new("down", PanDown, canvas),
        KeyBinding::new("ctrl-left", NudgeLeft, canvas),
        KeyBinding::new("ctrl-right", NudgeRight, canvas),
        KeyBinding::new("ctrl-up", NudgeUp, canvas),
        KeyBinding::new("ctrl-down", NudgeDown, canvas),
        // Not while typing in the filter field.
        KeyBinding::new("space", ToggleSelectedLayer, Some("LayerList && !Input")),
    ]);
}
