# 0002: What the app remembers between runs

Status: accepted, 6 Dec 2026 (M0). Implements docs/DESIGN.md §5.3, §6.5 and the M0 part of "Saving".

## Decision

One JSON file per user (`crates/viewer/src/persist.rs`):

- Windows: `%LOCALAPPDATA%\Etqan Toolkit\state.json`. Linux: `~/.local/state/etqan-toolkit/state.json`.
- `ETK_STATE_DIR` overrides the folder, for development and testing.

It holds:

- the theme;
- the window placement;
- the dock layout;
- the last 10 recent drawings;
- the drawing open at exit;
- for the 50 most recent drawings, the last view and the layers the user changed;
- the last 10 font folders the user chose (ADR-0003).

Saving:

- **When.** A write happens 500 ms after the last change. Closing, Exit and the restore guard below write at once.
- **How.** Each write goes to a temporary file, which is then renamed over the old one. A crash mid-write never leaves a half-written file.
- **Damaged file.** If the file can't be read, it is renamed to `state.json.broken` and the app starts fresh. Nothing is silently lost.
- **Tests.** UI tests keep the state in memory only (`persist::init_in_memory`). They never touch a real file.

## Choices and why

- **Layers are stored as changes, by name, not as the full on/off list.** If someone later turns a layer off in AutoCAD, it still shows off here unless the user changed that layer themselves. Storing by name also keeps the memory correct when layers are added to or removed from the file.
- **Views are stored in logical pixels per drawing unit.** They don't depend on window size or display scaling.
  - A remembered view that no longer shows any of the drawing (the file changed) is dropped, and the file's own view is used instead.
  - 100% zoom still means the file's opening view, even when a remembered view is shown. The zoom number means the same thing every time.
- **Restore guard.** Before the last drawing is reopened at start-up, its path is written to `restoring`. The mark is cleared once the drawing has been on screen for 5 s.
  - If the mark is still there at the next start, reopening that drawing closed the app. The app then does not try again. The start screen says "… was not reopened, because the app closed while opening it last time."
  - Without the guard, one bad drawing would crash the app on every launch.
  - Reader and tile-renderer panics are now caught as well: an open fails with a message, and a tile stays blank. The guard is the last line of defence.
- **A last drawing that has gone is not an error at start-up.** The start screen just shows the recent list, where the file says "Not found". Opening a missing recent drawing by hand shows "Can't open …" with "Remove from list".
- **"Not found" comes from a plain file open before the DWG reader runs.** The reader wraps I/O errors in its own type, so "The file was not found" never showed before this change.
- **Window placement.** A saved placement is used only if it is at least 960 × 600, fits the current screen and overlaps a connected display. Otherwise the window opens centred.
  - A maximised window gets a real restore size (75% of the work area), not one the size of the screen.
  - Wayland ignores positions and, in testing, reported a 349 × 370 restore size. The size check rejects that, so Wayland falls back to maximised.
- **Recent files are checked off the UI thread.** A drawing on a slow network share must not freeze the start screen.

## Checked

- **Unit tests:**
  - recent list order, duplicates and the 10-item cap;
  - round trip of the file, including unknown and missing fields;
  - damaged file set aside;
  - delayed and immediate writes reaching the disk;
  - "last opened" wording;
  - menu labels when two drawings share a name.
- **UI tests:**
  - a reopened drawing gets its view (150%) and layer change back;
  - a missing recent drawing can be removed from the list;
  - restore guard.
- **Real app on Linux (D11):**
  - exit and relaunch came back at the same drawing, zoom and Issues panel height;
  - Enter on the start-screen list reopened the drawing;
  - a deleted copy showed "Not found";
  - the palette lists "Open recent: …";
  - the light theme survived a restart;
  - the restore guard note showed.
- **Not yet checked:** Windows placement across monitors.

## Update, 8 Dec 2026: the office trial

- **Lost after exploring.** An engineer turned layers off and zoomed out while exploring, and nothing said the drawing no longer looked as the file does; remembered, it opens that way again. The app still remembers, and now says so and offers the way back: "Layers changed: 5 off" with Reset layers in the Layers panel and the status bar, and "Back to opening view" in the View, zoom and right-click menus (DESIGN §5.1, §6.3). On D01, after isolating one layer, zooming to the main content (0.1%) and reopening, Reset layers and Back to opening view gave the first screen back exactly: the same view, at 100%, and the same 123 of 126 layers on. With the window or panels changed since, the view comes back at 100% with more or less around it, or smaller if it would no longer fit whole.
