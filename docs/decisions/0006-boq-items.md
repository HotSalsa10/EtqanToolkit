# 0006: From rooms to BOQ items

Status: engine accepted, 7 Dec 2026 (M2). The screens are DESIGN §5.2b.

## What we found

- **How the office prices finishes.** The take-off sheet has one row per BOQ item. Each quantity comes from rooms in one of three ways:
  - **floor or ceiling items:** an area. The engineer traces the zones over the plan and hatches them, and the hatch area goes in.
  - **wall items** (plaster, cladding, wall tiles): room perimeters typed by hand into a formula (`=87.5+65.11+…`) times a height. Doors are not taken off.
  - **paint:** what the plaster covers less cladding and tiles.

  On D01 the hand-typed perimeters match ours to the centimetre where both can be told apart (58.31, 18.79, 18.6, 15.7, 17.4 m).
- **One room can take several items of a kind.** D01's ground-floor hall (1,504 m²) is carpet in three zones and walkways around them. Its front part has a gypsum ceiling and its back part is double height, with walls plastered to 4.1 m in one and 8.6 m in the other. The drawing has no layer for any of these zones; only the engineer's hatches show them.
- **The engineer's tracings follow drawn lines where there are some** (beam lines, slab edges, wall faces) **and go around every partition and shaft.** A WC block's hatch is a comb of 100 corners that leaves each cubicle partition out.
- **A sheet can count one area twice.** D01's terrazzo-under-carpet hatch also covers the hall walkways (273.69 m²), which the sheet prices again as marble.
- **Picking zones from the lines doesn't work.** On D01's ground floor, merging every visible line to find the region around a click took 103 s for 334,000 segments, and the lines of the carpet rows chopped the zones.

## Decision

1. **Rooms get types; types carry finishes.** A finish is an item measured on the room in one of four ways:
   - floor area;
   - ceiling area;
   - wall length × a height;
   - wall length (skirting, cornices).

   Items are free text with the item number first, as in the sheet. Types are given by room number, so they survive detecting again. A room with no type counts towards nothing and is listed. (`crates/rooms/src/boq.rs`)
   - *Update (M4):* a room without a number takes its type by name (`RoomKey`). Giving one "Bath" a type gives it to every room named "Bath" without a number, in the drawing. Names match after trimming, joining spaces and ignoring Latin letter case. Most of the office's other drawings name rooms without numbering them (D04, D07, D09, D10), so until now those rooms could take no type at all. Numbers made up by the app would shift when a boundary splits a space or the drawing is revised, and their types would move to other rooms without a word. Names survive both, and a floor has far fewer names than rooms. Revit users buy add-ons that set finishes from room-name rules (DESIGN §5.2e). To give one room its own type, the engineer tags it with a number. The setup keeps these under `assign_by_name` (name → type), which is left out of the file when empty, so older files read and write unchanged. The bill's note on rooms left out of every item names them by number, or by name for rooms without one, each name once; it showed blanks for unnumbered rooms.
2. **The engineer divides rooms with lines and outlines.** These are kept with the drawing's setup, never written into the DWG:
   - **A line across a space** divides it, like the gypsum edge in the hall. It is never a wall itself, even where it lies over a drawn line (a slab edge is no wall).
   - **A closed outline is one space,** whatever lines run inside it: a carpet area, a WC block with its cubicles, a corridor whose arches leave it open. Where it runs along drawn lines (or the openings in them), those are its walls. Each wall line drawn inside it is a wall face too, so a WC block's partitions are tiled. The lines across openings inside it are not counted, because they are the other face of a wall it runs along.
   - **A tag the engineer places** names a space the drawing leaves unnamed.
   - **They count where they were drawn** (office trial, ADR-0005). A line or outline counts where it reaches the area measured or the walls taken with it, so a room measured whole is divided whole; a tag counts inside the area, as the drawing's own tags do. A sheet that draws a floor more than once keeps each copy's setup on that copy.
3. **Rooms are divided after they are found, not before.** First the rooms are found from the walls as in ADR-0005. Then each room's shape is cut along the engineer's lines (i_overlay `slice_by`), and each outline is cut out of whatever it overlaps. This keeps every square metre. Feeding the lines in as walls lost 15.9 m² on D01: the beam line 0.40 m away and the slab edge 0.25 m away each left a sliver nobody could see. Spaces that only the engineer's lines close (an arcade open between its piers) come from finding again with those lines added.
4. **Wall length is the perimeter, less** what runs along the engineer's lines and what runs along an outline where nothing is drawn, **plus** the wall lines drawn inside an outline. Doors stay in, as the office measures.
5. **The setup is one JSON format** (lines and outlines, tags, types, assignments). The CLI (`etk rooms --setup`) and the done test read it from a file; the viewer keeps it with the drawing's memory in the app's state file, and never drops a memory that holds one. The viewer also saves it to a file and opens one (M3, DESIGN §5.2c). A saved file adds the drawing's file name, `"drawing": "D01.dwg"`, which the CLI ignores. A file is a room setup only if it has a `types` list, because every field has a default and any JSON object would otherwise read as an empty setup and wipe the drawing's. Saving writes a temporary file beside it, then renames it over the old one.
6. *Superseded by ADR-0007 (M5): the bill is laid out as the office's, and take-off blocks referenced by the bill replace the `SUMPRODUCT`/`EXACT` rows below.* **The bill of quantities is a workbook** an engineer can follow:
   - **items:** one row per item, each quantity a `SUMPRODUCT` of the rows below with exactly its text and unit (not `SUMIFS`, whose criteria read `*`, `?` and `~` as wildcards: "60*60" tiles would also count "60x60");
   - **breakdown:** one row per room and item, with what was measured (area or wall length), the height, and the quantity as a formula (`=F2*G2`);
   - **rooms:** each room with its type and wall length, then the untagged spaces.

   Changing a height in the breakdown updates the item (checked by opening the file in a spreadsheet engine).

## Evidence

- **Done test** (`crates/rooms/tests/boq.rs`). It reads `$ETK_SAMPLES/boq-answers.txt` and the setup next to it, both private.
  - Each item lists the sheet's quantity and every difference already explained, each with its amount and the reason. What is left must be within 1%.
  - Items still being explained are printed but not checked.
- **D01 ground floor:** 32 rooms, set up as an engineer would draw it. That took 1 line across the hall, 3 carpet outlines, 1 corridor outline, 5 WC outlines and 7 tags.

  | Item | Ours | Sheet | Explained | Left |
  |---|---|---|---|---|
  | 3-1 gypsum ceilings | 1,103.93 | 1,131.49 | edge on the beam line, 0.40 m before the engineer's (−19.69); parts of his hall ceiling outside every room found (−11.39); one room counted whole (+5.64) | −0.19% |
  | 3-2 wet-area ceilings | 122.42 | 115.70 | partitions and shafts inside the WC outlines (+6.73) | −0.01% |
  | 4-1 terrazzo under carpet | 1,307.59 | 2,389.00 | first floor (−807.20); hall walkways counted twice in the sheet (−273.69) | −0.04% |
  | 4-3 marble walkways | 271.77 | 591.00 | walkways outside the ground-floor hall, not set up (−317.25) | −0.72% |
  | 1-1 plaster | 4,004.44 | 3,307.70 | not yet | +21% |
  | 5-1 marble cladding | 287.95 | 358.67 | 8 hall columns clad (−49.92) | −6.7% |
  | 5-2 WC wall tiles | 712.45 | 782.14 | not yet; the sheet's figure includes the first floor | −8.9% |

- **Speed:** D01 ground floor with the setup, both passes, 280 ms (CLI, release build).
- **Tests:** 15 in `boq.rs` and 1 in `lib.rs` for the wall-length spans. They cover:
  - lines that divide and lines that close a space;
  - outlines along walls and outlines in open space;
  - cubicles inside an outline, and doors in and around it;
  - slivers, untagged spaces, units and the order of items;
  - reading the setup file back.

  Every rule that was turned round in a mutation check failed a test, after redundant code was removed.

## Known gaps

- **Builds before 0.2.0 drop the item list** (ADR-0007) from a setup they save. Install 0.2.0 everywhere at once.
- **Builds before M4 drop what M4 adds.** The M3 build reads a setup file or app state saved by M4 without its types given by name and its names layer, says nothing, and writes them back without them. Install M4 on every PC at once, and don't go back to the M3 build after.

- **Wall items don't match the sheet yet.** The sheet's wall formulas are bare numbers, so it can't say which rooms each covers. Our wall lengths match his room by room where they can be paired. The engineer has to say which walls each sum covers before 1-1, 5-1 and 5-2 can be checked.
- **Columns are not measured.** The sheet clads and plasters columns as their own lines; rooms leave them out (ADR-0005).
- **A partition drawn as one line** is one wall face inside an outline, not two.
- **One answer key** (D01, ground floor).
- **Linux text layout drops a leading number in Arabic text.** GPUI's Linux text system (cosmic-text 0.19) loses "4-1" in "4-1 بلاط" and shows "4-1" as "1-4" inside Arabic text. Labels get a left-to-right mark first, which fixes the first case. An item input on Linux still hides a leading number while it has Arabic after it; the stored text is right. Windows was checked on GitHub's Windows machine (7 Dec, "windows-screens" artifact of the Windows build): with gpui-kit 0.12 every Arabic label and input came out reversed and unjoined, because gpui-pre-windows 0.3.15 drew right-to-left runs left to right. gpui-kit 0.13 (gpui-pre 0.3.16) draws them right, and "4-1 بلاط تيرازو" keeps its number in tables and inputs.
