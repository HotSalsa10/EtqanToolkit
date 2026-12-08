# 0005: Finding and measuring rooms

Status: accepted, 7 Dec 2026 (M1 step 1). The screen is DESIGN §5.2a.

## What we found

- **How the office measures.** An engineer traces each room over a copy of the plan and hatches it, one hatch per BOQ item; AutoCAD's hatch area goes into the take-off sheet. The sheet keeps only totals per item, so the hatches are the answer key. D01 holds them for one floor.
- **What their tracings follow:**
  - the wall lines as drawn, inside the room;
  - straight across a door at the wall's face, not halfway through it;
  - around columns, partitions and pilasters standing in a room without taking them off;
  - around a room inside another (a shaft, a store), which is taken off.
- **How plans are drawn:**
  - Walls, columns and glazing are on layers named like `A-WALL-…`, `S-COLS-…` and `A-GLAZ-CURT-…`.
  - Each room has a tag on an area layer (`A-AREA-…-IDEN`): its number (G-1) and its Arabic name, as multi-line text.
  - Doors are gaps in the wall lines. Glazing is broken at its mullions, leaving gaps of about 4 cm, and lines that should meet stop a few millimetres short.
- **Units differ between drawings.** D01's take-off copies are in metres and D02 is in millimetres, while both say mm in their header. Tags are about 0.3 m tall in real size in both. D01's full-size plans have no inner walls (the doors float), so only its take-off copies can be measured.
- **acadrust 0.6.9 put every line of multi-line text on layer 0**, so room tags couldn't be told from other text. Fixed in the drawing reader (ADR-0004, update).

## Decision

1. **What is measured is what is in view.** The engineer zooms to one floor and detects; nothing runs over the whole drawing. Boundaries come from layer names (WALL, GLAZ, CURT, COLS, COLUMN, PARTITION and the Arabic words for wall and column). Pattern, hatch, tag, text, dimension, symbol and note layers are excluded. Tags come from layers named AREA, ROOM, SPACE or the Arabic for rooms. Layers that are off count too, so switching one off doesn't change the rooms. A stroke that reaches into the view is taken whole, so a wall cut at the edge of the view doesn't leak. (`crates/rooms/src/plan.rs`)
2. **Openings are closed at the wall face.** A gap is closed when all four hold:
   - the parallel face of the same wall has a matching gap at most 1 m away (the thickest wall);
   - both ends of the gap have jambs;
   - no line crosses it;
   - it is at most 6 m wide.

   Breaks of 0.1 m or less in a straight line are always joined, which covers glazing and drafting gaps. (`openings.rs`)
3. **Spaces are the holes between lines.** Every line is drawn 5 mm wide with square ends, and all of them are merged into one shape. The holes in that shape are the enclosed spaces, and lines that stop up to 5 mm short still close one. Stroking, offsetting and the boolean operations use i_overlay 9.2 (pure Rust, MIT or Apache-2.0).
4. **A space with a tag in it is a room**, measured to the line centres, as AutoCAD measures a boundary drawn on them:
   - Its outline is grown by half a line plus 0.6 m, then shrunk by 0.6 m. This fills partitions, stubs and pilasters up to 0.6 m thick that stand in the room without closing it off. A free-standing column is an island, so it isn't taken off either.
   - A tagged room inside it is cut out.
   - Neighbouring rooms, and untagged spaces of at least 1 m² that aren't slivers (2 × area ÷ perimeter ≥ 0.5 m), are cut back where the closing step reached over them. The largest piece is kept.
   - Untagged spaces inside a room are not listed.
5. **Names are read like the drafter wrote them.** Tag lines on the same row (no further apart than half the tallest) are read right to left. A space holding several room numbers is one row: the numbers are joined with " + ", and each name follows its nearest number.
6. **The unit is guessed from the tags.** Units are tried in order of how close the tags' median height comes to 0.3 m. The first one whose median room is 1–1,000 m² is used; failing that, the one that finds the most rooms. A unit whose closing gap would be over 1/200 of the view's size is skipped, which only saves time. So is a unit that puts more than 1,000 wall lines in each square metre of the view: no floor is drawn that densely, and in a unit 100 times too small the lines crowd so close that merging them runs out of memory. A plan in metres (D07, 118,060 wall lines), tried in centimetres, took over 6 GB in 18 s; it now takes 10 s and finds that no unit fits (its "room" layer holds door and window tags). The engineer can choose the unit instead (Rooms > Drawing unit).
7. **In the viewer:**
   - Detection runs off the UI thread and is guarded against panics.
   - More than 150,000 boundary lines in view are refused with "zoom in", because a whole D01 sheet takes about 5 s.
   - Results that arrive after a newer detection started are dropped.
8. **Export** writes an Arabic, right-to-left workbook with rust_xlsxwriter 0.105 (pure Rust, MIT or Apache-2.0):
   - room number, name, area and perimeter, with a SUM total;
   - a note on how areas are measured and the source drawing;
   - the tags that weren't measured;
   - a sheet of closed spaces that have no name.

## Evidence

- **Done test** (`crates/rooms/tests/answers.rs`). The answer key is private: `$ETK_SAMPLES/rooms-answers.txt` lists each drawing, the plan's rectangle, its unit and the hatches' layer.
  - Each hatch is matched to the plan by the shift that puts most of its corners on wall lines.
  - A tracing counts when it and the rooms whose tags it holds differ by at most 5% of its area; tracings of part of a room are for other items.
  - D01: 13 tracings of 8 rooms, all within 1%. G-1 160.26 vs 160.26 m²; G-6, G-23 and G-24 exact; G-7 +0.03%; G-28 −0.67%; G-11 −0.68%, where the engineer included a door recess. The hall group (four numbers in one space): 1,505.94 vs 1,503.91 m², −0.14%.
- **D02**, the same building drawn in millimetres: G-1 160.26 m² again. 26 rooms, 2,141.49 m², against 2,140.06 m² from D01's copy.
- **Speed** (laptop, release build, unit guess included):
  - D01 floor: 4,377 lines, 26 rooms, 340 openings closed, 101 ms.
  - D02: 4,338 lines, 42 ms.
  - In the app, results show before the 300 ms progress threshold.
- **Tests and mutation checks:**
  - 24 unit tests in `etk-rooms`: openings, breaks, rooms inside rooms, partitions and columns, a narrow room in a notch, a wide recess, names, units and tag height.
  - 4 in the viewer, and 2 UI tests: detect, list, two-way link, keyboard, units, export, and the empty-plan case.
  - Turning each rule round fails a test, except the unit-skip shortcut, which only saves time.

## Known gaps

- **Net area to the wall lines only.** Gross and other bases come with room types. Areas follow the lines as drawn: a wall drawn as one line gives the area to that line.
- **Not measured:** openings wider than 6 m, walls thicker than 1 m, and rooms whose tag sits on a wall or outside the room's lines. These tags are listed as "not measured", never dropped.
- **Layer names decide.** Walls or tags on other layer names are missed until layers get roles (DESIGN §5.2).
- **Nothing is reviewed or saved yet.** Every room is a suggestion; review states, edits and saving rooms with the drawing are later M1 steps (DESIGN §8).
- **One answer key so far** (D01). More drawings with traced take-offs should join the done test as the office provides them.

## Update, 8 Dec 2026: the office trial

- **A floor counted twice.** D01's take-off sheet draws its first floor five times side by side, two coloured pairs only 16 m apart. A view holding parts of two copies measured both and listed their rooms twice: with a whole pair in view, 26 rooms and 2,028.67 m² instead of 13 rooms and 1,014.33 m². Room numbers found more than once in one detection, among the rooms and the tags not measured, are now flagged in the Rooms panel, asked about before export, and noted in the workbook and by `etk rooms`. A number written twice in one space, or a tag drawn twice on one spot, counts once, and so does a space the engineer tagged with the number of a tag left outside it (their tag stands for the nearest such tag); rooms without a number are left out. Rooms are never dropped: whether a plan ever uses a number twice on purpose is a question for the office. (`crates/rooms/src/repeats.rs`)
- **Strips measured out of sight.** Detecting opened the Rooms panel below the plan, and the plan, keeping its centre, lost strips at the top and bottom that had been measured. Ctrl+R now measures only what stays in view once the panel is open, the measured area stays framed on the plan, and drawings open with the Rooms panel and its hint ("Zoom to one floor, with no other plan in view, then press Ctrl+R.").
- **A setup counted on every floor.** Boundaries and tags were kept once for the whole drawing and added to every detection, wherever they were drawn. With the ground-floor setup open, floor 1 gained four ground-floor spaces (C-1, Z-1, W-1, W-2) from a copy about 70 m away: 17 rooms and 1,512.85 m² instead of 13 rooms and 1,014.34 m². Now they count on the floor where they were drawn (ADR-0006, decision 2). A wall line long enough to reach another copy stretches the reach over it: that copy's lines then divide spaces there, but without their tags they make no rooms. (`Setup::apply`)
- **Lost after exploring layers.** The engineer turned layers off while exploring and couldn't find the way back. Layers changed from the file and the view now have one (ADR-0002, update).
