//! Commands. Each one is a GPUI action with one name, reachable from a menu
//! (docs/DESIGN.md §6.4). Keys follow AutoCAD and Windows conventions.

use std::path::PathBuf;

use gpui_kit::{Action, App, KeyBinding, actions};
use serde::Deserialize;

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
        /// Choose a folder of SHX fonts; the open drawing reopens with them.
        ChooseFontsFolder,
        /// Stop opening a drawing.
        CancelOpen,
        ZoomIn,
        ZoomOut,
        /// Fit all sheets, leaving out stray objects far away.
        ZoomToContent,
        /// Fit everything, stray objects included.
        ZoomExtents,
        /// Show the view the drawing opened at: the file's own view, or its
        /// main content if it has none.
        BackToOpeningView,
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
        /// Undo the last change to the layers or the room setup.
        Undo,
        Redo,
        /// Turn every layer off except the selected one.
        IsolateLayer,
        /// Put layers back as they were before Isolate.
        UnisolateLayers,
        /// Turn every layer on or off as the drawing file has it.
        ResetLayers,
        /// Turn the selected layer on or off.
        ToggleSelectedLayer,
        /// Search every command by name.
        OpenCommandPalette,
        /// Empty the list of recent drawings.
        ClearRecentDrawings,
        /// Put the panels back to where they start on first run.
        ResetLayout,
        /// Move focus to the next region: menu bar, left panel, drawing, bottom panel.
        NextRegion,
        /// Move focus to the previous region.
        PreviousRegion,
        /// Give keyboard focus back to the drawing.
        FocusDrawing,
        /// List every keyboard shortcut and mouse gesture.
        ShowKeyboardShortcuts,
        /// What changed in this version.
        ShowWhatsNew,
        /// The app's name and version.
        ShowAbout,
        /// Find the rooms of the floor in view and measure them.
        DetectRooms,
        /// Show the next place on the plan where the rooms rest on a guess.
        NextRoomCheck,
        /// Save the measured rooms as an Excel sheet.
        ExportRooms,
        /// Guess the drawing unit for room areas from the size of the room tags.
        GuessRoomsUnit,
        /// Room areas: one drawing unit is a metre.
        RoomsInMetres,
        RoomsInCentimetres,
        RoomsInMillimetres,
        /// Draw a line that divides rooms, or an outline that makes one.
        DrawBoundary,
        /// Name a space the drawing leaves unnamed.
        AddRoomTag,
        /// Add a room type, with no finishes yet.
        AddRoomType,
        /// Click rooms on the plan to give them the selected room type.
        GiveRoomsType,
        /// Open a room setup file: the boundaries, room tags and room types
        /// saved from a drawing.
        OpenRoomSetup,
        /// Save the drawing's room setup to a file, to back it up or share it.
        SaveRoomSetup,
        /// Read the office's item list from its bill workbook.
        ImportItemList,
        /// Take the item list off the drawing; finishes keep their text.
        RemoveItemList,
        /// Read room names from the layer selected in Layers.
        ReadRoomNamesFromLayer,
        /// End the boundary being drawn as an open line (Enter).
        FinishBoundary,
        /// Close the boundary being drawn into an outline.
        CloseBoundary,
        /// Take back the last point of the boundary being drawn (Backspace).
        UndoPoint,
        /// Stop the tool running on the plan, or drop what is picked (Esc).
        CancelTool,
        /// Delete the boundary or room tag picked on the plan.
        DeletePicked,
    ]
);

/// Open a drawing from the recent list (File > Open recent).
#[derive(Clone, Debug, PartialEq, Deserialize, Action)]
#[action(namespace = viewer, no_json)]
pub struct OpenRecent {
    pub path: PathBuf,
}

/// Read room names from a layer, or find the layer (Rooms > Room names).
#[derive(Clone, Debug, PartialEq, Deserialize, Action)]
#[action(namespace = viewer, no_json)]
pub struct ReadRoomNames {
    /// `None`: find it automatically.
    pub layer: Option<String>,
}

pub(crate) fn bind_keys(cx: &mut App) {
    let ws = Some(WORKSPACE);
    let canvas = Some(CANVAS);
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-p", OpenCommandPalette, ws),
        // F1 is the help key; the menu shows Ctrl+?, the later binding.
        KeyBinding::new("f1", ShowKeyboardShortcuts, ws),
        KeyBinding::new("ctrl-?", ShowKeyboardShortcuts, ws),
        KeyBinding::new("f6", NextRegion, ws),
        KeyBinding::new("shift-f6", PreviousRegion, ws),
        // Last in the Esc order (DESIGN §8): when nothing closer used it.
        KeyBinding::new("escape", FocusDrawing, ws),
        // The keyboard's Menu key, like Shift+F10 (gpui-kit binds that one).
        KeyBinding::new("menu", gpui_kit::component::menu::ShowContextMenu, ws),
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
        // Both redo; the later binding is the one menus show, and Windows
        // users expect Ctrl+Y.
        KeyBinding::new("ctrl-shift-z", Redo, ws),
        KeyBinding::new("ctrl-y", Redo, ws),
        KeyBinding::new("ctrl-r", DetectRooms, ws),
        KeyBinding::new("f8", NextRoomCheck, ws),
        KeyBinding::new("ctrl-shift-e", ExportRooms, ws),
        KeyBinding::new("ctrl-shift-d", DrawBoundary, ws),
        // While a tool runs, as AutoCAD's command line takes them; each
        // passes the key on when it has nothing to do.
        KeyBinding::new("enter", FinishBoundary, canvas),
        KeyBinding::new("backspace", UndoPoint, canvas),
        KeyBinding::new("escape", CancelTool, canvas),
        KeyBinding::new("delete", DeletePicked, canvas),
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
