# M4 proposal: the office's other drawings

Status: **approved (7 Dec 2026); §3 and §4 built** on the branch `m4-other-drawings` and moved into DESIGN.md §5.2e and ADR-0005/0006. The done test (§5) waits for a take-off from the office. This file goes when M4 is done.
Evidence: ADR-0005's M4 updates; private rehearsal on the 13 samples and 12 other drawings (kept outside the repo).

## 1. Why

Rooms are found today only where the drawing follows one layer standard: names and numbers on a layer named like AREA or ROOM, as on D01–D03. On the other 10 samples:

- Room names sit on layers no name rule finds: "0", "(TEXT)", "A-TXT3", an xref's annotation layer (D04, D07–D10). Without names the app lists no rooms.
- Most names have no room number ("KITCHEN", "BED ROOM"). Room types are kept by number (§5.2b), so these rooms can't take a type, and nothing reaches the bill of quantities.
- Windows and columns sat on layers the wall rule missed, so rooms leaked through every window. **Done** on the branch (ADR-0005, M4 update).

**Primary task:** take off a floor of a drawing from outside the office's main layer standard, as on D01. **Object:** the room setup (§5.2c), which gains where room names come from and types given by name.

## 2. Scope (one milestone, about 2 weeks)

1. Where room names come from: found automatically, shown, and changeable (§3).
2. Rooms without a number take their type by name (§4).
3. Done test (§5).

Not in M4:
- roles for wall layers (the Layers column in §5.2); the wider wall rule covers the samples, apart from D10's unnamed wall layers and D11, which has none;
- names drawn as lines rather than text, and drawings without names at all (D11, D13);
- elevations and area diagrams on wall layers: the engineer zooms to one floor, as now;
- single-line walls: the rehearsal found none that needed closing.

## 3. Where room names come from

*Built 8 Dec 2026; DESIGN §5.2e is now the reference. Changed from this proposal while building: a bare number counts only beside a name (stair steps are numbered on names layers), texts outside every room are listed only when they name a room (plan titles), layers named like ROOM count only when they name rooms (door tags), menu lines read "A-TEXT (3 room names)", and the list follows the rooms instead of slowing them.*

```
+---------------------------------------------------------------------------+
| Rooms  Quantities  Issues (4)                                         [x] |
| 9 rooms  115.60 m²                                                        |
|  1 unit = 1 m (guessed) v  Names: A-ANNOTATION-IDEN (guessed) v  …        |
| [ ] Room   Name                Type      Area (m²)  Perimeter (m)  Walls  |
|            Master Bedroom      Bedroom       15.37          18.40  …      |
|            BED ROOM            Bedroom       13.25          14.59  …      |
|            Bath                WC             4.84           9.10  …      |
+---------------------------------------------------------------------------+
```

D04's ground floor with its names from the guessed layer: 9 rooms, 115.60 m², every name measured. Three rooms are named "Bath". The open plan comes out as one space carrying four names (kitchen, sitting, family living, dining), which is why the done test draws boundaries. Types in the mockup are examples.

- **Found automatically, by default.** Texts on layers named like AREA or ROOM are room tags, as now. When none of those is in view, the app guesses the layer from room words inside closed spaces (`guess_name_layer`, ADR-0005). The guess was right on every view it made one in: 13 on the samples and 11 on drawings it hadn't seen, with no wrong guesses. Where no layer is clearly ahead, it makes none. It runs inside "Detect rooms", off the UI thread: under 0.1 s on D04's ground floor, 1 s on D08's. [ADR-0005; HAX G2; §8 "pre-filled guesses"]
- **Shown like the unit.** A "Names" button sits after the unit button in the Rooms header:
  - "Names: A-AREA-IDEN" when found by layer name;
  - "Names: A_Text (guessed)" when guessed;
  - "Names: A_Text" when chosen;
  - "Names: none found", with a warning icon, otherwise.

  A layer from an xref shows its own part, after the last "$0$" ("A-ANNOTATION-IDEN", not the xref's file name first); its tooltip has the full name, says how the layer was found, and says to change it if the names look wrong. This follows the unit's "(guessed)" pattern, so the engineer knows where to look. [§5.2a unit; principle 4]
- **Changing it.** The button opens a menu, and the Rooms menu has the same list as "Room names ▸":
  - "Find automatically" (checked when in use);
  - a separator;
  - up to 8 layers with texts inside closed spaces in the last view, most room names first, each with its count ("A_Text: 13 room names").

  For any other layer, right-click its row in Layers and choose "Read room names from this layer". The palette has the same command for the selected layer row (§6.4: nothing context-menu-only). A choice is one Ctrl+Z step and detects again where the rooms last were, like a boundary change. [§5.2b undo; cf. Dalux FM custom DWG formats]
- **Remembered.** The choice belongs to the room setup: it is saved with the drawing in the app and in room setup files ("Everything" takes it; "Room types only" doesn't). The CLI reads it from `--setup`. [§5.2c]
- **Texts that aren't names.** A layer such as "0" holds dimensions and levels as well as names. On a layer that isn't named for tags, a text counts only if it has a letter, or is a whole room number ("11", "G-1"). Dimensions such as "4.00" and levels such as "+0.60" are left out. (test: D07–D10)
- **Copy changes (§9):**
  - spaces without tags: "3 closed spaces without room names in view." / "Choose the layer with the room names (Names), or add room tags.";
  - no closed rooms: the second line becomes "Rooms need walls that close them and a room name inside.";
  - lexicon: **room tag** = "the number and name written in a room, on the names layer"; **names layer** = "the layer the room tags are read from".

## 4. Rooms without a number take their type by name

**Approved 7 Dec 2026 and built:** now DESIGN.md §5.2e and ADR-0006 (M4 update). The text below is kept until M4 ends.

- **Rule.** A room with a number takes its type by number, as now. A room without a number takes it by name: giving one "Bath" a type gives it to every room named "Bath" without a number, in this drawing. Names count as the same after trimming, joining spaces and ignoring Latin letter case. "Bed Room" matches "BED ROOM", but "Bedroom" doesn't. [proposal]
- **Why by name:**
  - **Auto numbers (R-1, R-2…) shift when a boundary splits a space or the drawing is revised.** Their types would move to other rooms without a word, which §8 forbids.
  - **Names survive a revision.** A floor of 30 rooms has far fewer different names, so typing by name takes fewer clicks.
  - **Revit users buy add-ons for this.** Revit sets finishes through a room style chosen per room, and add-ons assign it from room-name rules.

  [§8; Revit key schedules; BKJ Room Finishes]
- **One room different.** Add a room tag with a number on it ("Add room tag"); that room then goes by its number. This is the existing tool, so nothing new to learn. [§5.2b]
- **Showing it:**
  - the Room type menu for such a room starts with a line "Applies to 3 rooms named Bath" (gpui-kit menu label: to verify);
  - "Give rooms a type" says "3 rooms named Bath are WC.", and Shift+click takes the type off all three;
  - the Rooms table and the plan show each room's type as now.

  [§5.2d]
- **Setup file.** A new `assign_by_name` map (name → type) beside `assign` (number → type). Files without it load as before. [ADR-0006]
- Export is unchanged; a room without a number has an empty number cell.

## 5. Done test

The D04 ground floor, taken off end to end:
1. Open the drawing, zoom to the floor and detect. The names come from the guessed layer, and the engineer keeps the guess.
2. Draw boundaries across the open plan (sitting, kitchen, dining).
3. Give types by name, then export.

Totals must come within 1% of a take-off of the same floor that wasn't made with the app, or the gaps are explained.

**Needs:** a take-off of any D04–D10 floor from the office. If none exists, a hand measurement from the drawing's dimensions, which is weaker. Plus a Windows check (screens at 100% and 150%) and the §12 checklist.

## 6. Plan

- **Week 1:**
  - names source in the engine (`plan` with a source; the text filter) and in the room setup;
  - the Names button and menus;
  - the Layers command;
  - UI tests: the header still fits (§5.3), and undo works.
- **Week 2:**
  - types by name in the engine, setup and CLI;
  - Give rooms a type and the menus;
  - the done test;
  - Windows check;
  - DESIGN.md §5.2e and the ADR updates.

## 7. Decisions to make

1. ~~Types by name, or a numbered tag on every room?~~ Types by name (7 Dec).
2. **Done-test drawing and reference.** Can the office give a take-off of one floor of D04–D10?

## 8. Questions for the trial (8 Dec)

1. Do rooms with the same name always get the same finishes, or are some baths finished differently from others? This decides §4.
2. Which drawings does he take off most often, and do they have room numbers?
3. When the app guesses something (unit, names), does "(guessed)" tell him enough, or does he want to confirm it before detecting?

Sources: [Revit key schedules](https://help.autodesk.com/cloudhelp/2023/ENU/Revit-DocumentPresent/files/GUID-BAF95FC7-1187-4C1F-801F-47CA9638A2DF.htm), [BKJ Room Finishes for Revit](https://marketplace.autodesk.com/apps/272f2ec7-39f2-4d79-bfd9-dee328cb9164), [Dalux FM: DWG import and custom layer formats](https://support.dalux.com/hc/en-us/articles/10829752291100-How-to-import-DWG-using-file-formats-in-FM), [Bluebeam Revu spaces](https://blog.bluebeam.com/spaces-in-revu/).
