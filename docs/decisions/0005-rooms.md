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
   - *Update (M4):* the other 10 sample drawings put windows and columns on layers the rule missed ("window", "A-WIN", "COL", "COLOUMNS", "A-EXTERIOR GLASS"), so rooms leaked out through every window. These count now, matched as whole words (COL, WIN, WINDOW, WINDOWS, GLASS and the Arabic for window and glass), so "COLOR" and "WIND" don't. Hidden-line, elevation, fill and title layers, and layers with the words NO or TAG (window numbers), are excluded. Across the 13 samples this added 30 layers and dropped one name, "ELEVATION WALL" (D04, D07, D08). The done tests didn't move. Reading texts as tags (a stand-in for the layer roles to come), D04's ground floor went from 7 to 9 rooms and D06's plan from 1 to 9. One layer was left out on purpose: D12's "glas" is a glass hatch drawn as lines (see 6).
2. **Openings are closed at the wall face.** A gap is closed when all four hold:
   - the parallel face of the same wall has a matching gap at most 1 m away (the thickest wall);
   - both ends of the gap have jambs;
   - no line crosses it;
   - it is at most 6 m wide.

   Breaks of 0.1 m or less in a straight line are always joined, which covers glazing and drafting gaps. (`openings.rs`)
   - *Update (M4):* openings in a room's two side walls can end level. On D07 a window's lower edge in one wall and the top of a door opening in the other do; on D01 it's columns set in both side walls. Their edge lines face each other across the room, and the edges 0.7–0.8 m further on look like a wall's other face, so the room was cut in two.
     - A gap is now left open when the lines at its two ends run off opposite ways, each further than the thickest wall (1 m): back from one end, and on past the other face from the other end. Jambs and piers are shorter than that, so these lines are the room's walls.
     - On the 13 samples, three copies of D01's bedroom 43 went from 6.47 to 16.25 m² (the engineer traced G-23, a room of the same size, at 16.29 m²). D07's first-floor bedroom went from 11.63 to 20.64 m², against 20.63 m² in the office's take-off. Nothing else changed, and the done tests didn't move.
     - A first version counted lines longer than the faces are apart. It also dropped entrance openings on D03 and D09, whose piers stick out 0.4–0.5 m.
     - Two unit tests: a room whose window and door end level isn't cut, and a gate between short piers is still closed. Each fails when its rule is turned round.
     - An adversarial review (32 hand-made layouts, kept out of the repo) found real openings this dropped. In each one, walls run flush with the opening's two sides from opposite faces: rooms offset across an opening, a corridor meeting a hall beside a flush partition, a wide door leaf drawn open on a doors-and-windows layer next to a porch wall. The rule now also needs both pieces of line beside the gap to be no longer than the thickest wall, as jamb and column edges are (0.2–0.4 m on D01 and D07). A wall's face runs on past its openings.
     - With that, the three openings close again, and the other 29 layouts come out as they did before the rule. On the 13 samples no room changed. The closures it gives back that were checked are on elevations, outside the building, or across wall junctions. One it still drops is on D03: a bedroom cut between columns, like D01's, with no tag in it.
     - A unit test closes an opening between offset rooms, also with only 0.8 m of wall on one side. It fails if the piece check is removed or reads the shorter piece.
     - A jamb check was tried and dropped. It required a line running from the gap's ends toward the other face. It would fix D07's first-floor bathroom (below), but D01's kitchen G-27 has no such line at either end of a real boundary. The BOQ done test caught it: item 3-2 went from 122.42 to 124.22 against the sheet's 122.43. Requiring the line at one end only, or counting only lines square to the gap, failed the same way or worse.
       - Asking for the jamb only between two short pieces, as above, failed the same way. G-27's boundary has short pieces too: it went from 5.50 to 7.30 m², and 3-2 to 124.22. It also merged a dressing room (4.34 m²) with the dressing area beside it (2.85 m²) on D09, each with its own tag. D07's bathroom would have gone from 4.48 to 6.78 m² (7.11 traced). Boundaries between short pieces with no jamb are common, so this stays a known gap.
   - *Update (M4):* jambs are now looked for in every grid cell within the line tolerance of a gap's end. Lines are filed by 6 m cell, and only the end's own cell was searched. A door in a wall on x = 0 stayed open, because rounding puts the gap's end a hair left of the cell edge. So did a door whose jamb was drawn 1 mm short of a cell edge. The adversarial review found both, and a unit test covers them. On the 13 samples no room changed, and the done tests didn't move.
   - *Update (M5):* a gap is closed between the drawn ends of the pieces either side, and its jambs are looked for there. A line that ends less than a tenth of a millimetre past a gap only reaches it, and doesn't keep it open (the update of 9 Dec, below).
3. **Spaces are the holes between lines.** Every line is drawn 5 mm wide with square ends, and all of them are merged into one shape. The holes in that shape are the enclosed spaces, and lines that stop up to 5 mm short still close one. Stroking, offsetting and the boolean operations use i_overlay 9.2 (pure Rust, MIT or Apache-2.0).
   - *Update (M5):* all of it runs on one integer grid tied to the drawing, and lines are stroked segment by segment (the update of 9 Dec, below).
4. **A space with a tag in it is a room**, measured to the line centres, as AutoCAD measures a boundary drawn on them:
   - Its outline is grown by half a line plus 0.3 m, then shrunk by 0.3 m. This fills partitions, stubs and pilasters up to 0.6 m thick that stand in the room without closing it off. (Until M5 this said 0.6 m each way; the code has always grown and shrunk by half the fill.) A free-standing column is an island, so it isn't taken off either.
   - A tagged room inside it is cut out.
   - Neighbouring rooms, and untagged spaces of at least 1 m² that aren't slivers (2 × area ÷ perimeter ≥ 0.5 m), are cut back where the closing step reached over them. The largest piece is kept.
   - Untagged spaces inside a room are not listed.
   - *Update (M5):* corners cutting off less than 1 mm² are taken off before the fill and after the cut, and shrinking cuts off corners sharper than a right angle (the update of 9 Dec, below).
   - *Update (M5):* growing and shrinking reach 10 µm further, so a pilaster drawn exactly 0.6 m thick is filled however its corners fall on the lattice (the update of 9 Dec, below).
5. **Names are read like the drafter wrote them.** Tag lines on the same row (no further apart than half the tallest) are read right to left. A space holding several room numbers is one row: the numbers are joined with " + ", and each name follows its nearest number.
   - *Update (M4):* "on the same row" was a sort comparison, and it isn't an order: A can be level with B and B with C while C sits below A. Rust's sort checks for that, and with more than 20 lines in one space it panicked about 4 times in 10 (on D03, reading every text as a tag). Rows are now formed first, top down: a line joins the row whose top line it is level with. Each row is then read right to left. Across the 13 samples one name changed, a pile of kitchen-equipment labels on D12; no tagged room's name changed.
6. **The unit is guessed from the tags.** Units are tried in order of how close the tags' median height comes to 0.3 m. The first one whose median room is 1–1,000 m² is used; failing that, the one that finds the most rooms. A unit whose closing gap would be over 1/200 of the view's size is skipped, which only saves time. So is a unit that puts more than 1,000 wall lines in each square metre of the view: no floor is drawn that densely, and in a unit 100 times too small the lines crowd so close that merging them runs out of memory. A plan in metres (D07, 118,060 wall lines), tried in centimetres, took over 6 GB in 18 s; it now takes 10 s and finds that no unit fits (its "room" layer holds door and window tags). The engineer can choose the unit instead (Rooms > Drawing unit).
   - *Update (M4):* the density rule averages over the whole view, so a dense patch can still get through. D12 draws a glass hatch as 7,431 short lines in one square metre; read as walls, merging them took 4 GB in 5 s. Detection now stops first when the wall lines are too crowded. The test counts the lines in each square metre (lines spanning more than 64 m² are left out) and adds up each count squared. It stops above 10⁸. Measured in the unit each sample plan is drawn in, the highest total is 3 × 10⁷ (D07, which finds no rooms for other reasons); among plans that find rooms it's 1.2 × 10⁷. D12's view with that hatch gives 5 × 10⁸. A stop shows as no rooms, with every tag unmeasured. The stop is flagged (`Found::crowded`): the Rooms tab says the wall lines are packed like hatching, and lists no tag as unmeasured for want of an outline. Outlines the engineer draws still become rooms; once they do, the tags left outside are listed, and the tab and the Excel note say the hatching kept them from being measured, not an opening. A unit far too small packs a whole floor's walls the same way. Whenever the view is less than 1 m across in the unit measured, crowded or not, the tab says the plan is too small to hold rooms in that unit and points to the drawing unit; what was measured in it is dropped, so nothing is drawn, listed, taken off or exported. That happens when no unit can be guessed and the header unit is wrong: one floor of D01's copies, drawn in metres with a millimetre header, is well under 1 m across in millimetres.
7. **In the viewer:**
   - Detection runs off the UI thread and is guarded against panics.
   - More than 150,000 boundary lines in view are refused with "zoom in", because a whole D01 sheet takes about 5 s.
     - *Update (M5):* a whole D01 sheet, 142,635 lines, now takes about 17 s (the update of 9 Dec, below).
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
  - D01: 13 tracings of 8 rooms, all within 1%. G-1 160.26 vs 160.26 m²; G-6, G-23 and G-24 exact; G-7 +0.03%; G-28 −0.67%; G-11 −0.68%, where the engineer included a door recess. The hall group (four numbers in one space): 1,505.94 vs 1,503.91 m², −0.14% (1,503.93 since M5).
- **D02**, the same building drawn in millimetres: G-1 160.26 m² again. 26 rooms, 2,141.49 m², against 2,140.06 m² from D01's copy (2,141.23 and 2,140.10 since M5).
- **Speed** (laptop, release build, unit guess included):
  - D01 floor: 4,377 lines, 26 rooms, 340 openings closed, 101 ms (86 ms and 346 closed since M5).
  - D02: 4,338 lines, 42 ms (63 ms since M5).
  - In the app, results show before the 300 ms progress threshold.
- **Tests and mutation checks:**
  - 24 unit tests in `etk-rooms` (84 since M5): openings, breaks, rooms inside rooms, partitions and columns, a narrow room in a notch, a wide recess, names, units and tag height.
  - 4 in the viewer, and 2 UI tests: detect, list, two-way link, keyboard, units, export, and the empty-plan case.
  - Turning each rule round fails a test, except the unit-skip shortcut, which only saves time.

## Known gaps

- **Net area to the wall lines only.** Gross and other bases come with room types. Areas follow the lines as drawn: a wall drawn as one line gives the area to that line.
- **Not measured:** openings wider than 6 m, walls thicker than 1 m, and rooms whose tag sits on a wall or outside the room's lines. These tags are listed as "not measured", never dropped.
- **A corner that lines up with a door is closed off.** On D07's first floor, a bathroom's WC and shower corner has an open side 1.65 m wide, between a WC stub and the bath partition. The bathroom door, 0.85 m away, lines up with it, so the pair reads as one wall's two faces. The bathroom measures 4.48 m² instead of 7.11. Draw boundary fixes it.
- **Other edges that line up across a space can cut it.** The adversarial review's layouts that every version still cuts:
  - equal doors, or windows drawn with sill lines, facing each other across a corridor or a room;
  - a row of free-standing square columns;
  - posts lined up across a corridor;
  - columns in both side walls whose ends line up, where the wall lines stop at each column (D01's run past them);
  - a room whose window and door edges end level, when one of those edge lines runs on as another wall's face.

  None has been seen in the samples' tagged rooms. Draw boundary fixes each.
- **Layer names decide.** Walls or tags on other layer names are missed until layers get roles (DESIGN §5.2).
  - *Update (M4):* the engine can now guess the room-name layer (`guess_name_layer`). Room names on 8 of the 13 samples sit on layers no name rule can find: "0", "(TEXT)", "A-TXT3", an xref's annotation layer. Raw counts don't find them either: door tags and window types sit inside as many spaces as names do. The guess places every text that names a kind of room (`is_room_word`: English and Arabic, such as "BED ROOM", "Kitchen", "غرفة نوم", "المطبخ") as a tag. It then picks the layer with the most different such texts inside enclosed spaces, if that layer has at least 3 and twice as many as any other. Notes and titles that use room words sit outside the spaces.
    - On the 13 samples: right on all 13 views (whole sheets and single floors) where names exist as text, and no guess on the rest.
    - On 12 drawings it hadn't seen (electrical sheets of three projects, interior sheets), with the word list unchanged: right on all 11 views where it guessed, including names on "A_Text" and on a wall layer. Electrical label layers never won. One view went unguessed: its room words aren't in the list. No wrong guesses in 43 views.
    - The word list was written looking at the samples, and only one of the other drawings comes from an independent project. Expect misses on other offices' vocabulary; the engineer confirms the guess.
    - One detection run per view: under 0.1 s on D04's ground floor, 1 s on D08's, up to 10 s on a whole sheet (D06).
  - *Update (M4, names from any layer):* `plan_named` reads the tags from the layer the engineer chose, or else finds them:
    - layers named for tags, **when they name a room**. D07 and D09 keep door and window tags ("MD1", "WD2") on "A-Tags-ROOM" and their names elsewhere, so the name rule alone read door tags as rooms;
    - else the guessed layer;
    - else layers named for tags all the same (numbers only, say).
  - On a layer not named for tags, three filters keep out what isn't a tag (`could_be_tag`, `open_to_list`):
    - a text needs two letters or more, or it must look like a room number ("11", "G-01"). Dimensions, levels and section marks ("A", which D08 writes on "0") stay out;
    - a bare number counts only when its box is within 1.5 lines of a name's box. D07 numbers its stair steps on the names layer ("10"–"22"), and D08 writes "11" beside "GF FAMILY HALL". Box widths are guessed from length (0.4 × height per character);
    - a text outside every space is listed as not measured only if it names a room. Plan titles and meter labels ("FIRST FLOOR PLAN", "WATER METER" on D07) sit outside the rooms. Tags the engineer placed are always listed.
  - The viewer shows where the names came from and lets the engineer choose the layer (DESIGN §5.2e). The menu's layer list (`name_layers`) runs after the rooms show.
  - Measured on whole islands of the 13 samples: D01–D03 read as before; D07 now finds DINING, KITCHEN, GUEST ROOM… from "(TEXT)" with no stray titles; D09 reads its annotation layer instead of door tags; D08 keeps its room numbers without the stairs. D04's ground floor: 9 rooms, 116.19 m², names from the guessed layer. The layer list for the menu (`name_layers`) takes one more detection run, 0.02 s on D04 and 1.8 s on a whole D09 sheet.
  - *Update (M4, review of the branch):* a read-only review of the whole branch, each finding checked by a skeptic against the code, led to these fixes:
    - Room words are matched with letters on both sides of a dot read apart and together ("M.Bed", "W.C"), and with Arabic letters folded as offices spell them alike: ة as ه, ى as ي, hamza forms as alef, no tatweel or vowel marks. A "W.C" or "دوره مياه" outside every space was dropped instead of listed as not measured.
    - A room number the engine reads on tag layers ("G.01", "G 01") counts beside a name on other layers too; those rooms lost their numbers.
    - A number written twice in one space counts once; the name lines near each copy follow one another, so a name over two lines stays whole. The engineer's tag "16" in a room whose names layer also numbers it read "16 + 16", which matched no type. On the samples only two D08 spaces holding several rooms changed ("11 + 03 + 03 + 16 + 16 + 16 + 03" is now "11 + 03 + 16").
    - Layer names are read in an xref's own part, after the last "$0$" ("$1$", "$2$"… where binding met a name in use). Every wall layer of an xref named "VILLA NO 5" was dropped, and every layer of one named "WINDOWS & DOORS" read as walls. FILL and ELEV are whole words now, so "A-WALL-INFILL" and "ELEVATOR WALL" count. None of the samples' 1,242 layers changed.
    - Names aren't guessed with over 150,000 wall lines in view. The guess measures the rooms, so the viewer made the engineer wait for it and then refused the view.
- **Names from a layer not named for tags take what looks like a tag.** There, door and window tags with two letters ("MD1") become room numbers, and levels or areas written with letters ("F.F.L +0.60") join the names. A space holding only such a text becomes a room. No guessed layer in the samples holds any.
- **Tag layers whose texts in view name no room give way to a guessed layer.** Zoomed in tighter than a floor, some of D01's large halls carry only words outside the list, so a guessed layer could replace their tags, numbers and all. Whole floors always hold listed words. The engineer can read the tag layer again (Layers, right-click, Read room names from layer).
- **An outline around hatching counts its strokes as partitions.** Lines inside an outline are added to its walls (ADR-0006), and hatching drawn as lines on a wall layer is no exception: 12,100 one-millimetre strokes add 12.1 m. Outline along the wall's inner face, with the hatching outside, and check the Walls column.
- **Nothing is reviewed or saved yet.** Every room is a suggestion; review states, edits and saving rooms with the drawing are later M1 steps (DESIGN §8).
- **One answer key so far** (D01). More drawings with traced take-offs should join the done test as the office provides them.

## Update, 8 Dec 2026: the office trial

- **A floor counted twice.** D01's take-off sheet draws its first floor five times side by side, two coloured pairs only 16 m apart. A view holding parts of two copies measured both and listed their rooms twice: with a whole pair in view, 26 rooms and 2,028.67 m² instead of 13 rooms and 1,014.33 m². Room numbers found more than once in one detection, among the rooms and the tags not measured, are now flagged in the Rooms panel, asked about before export, and noted in the workbook and by `etk rooms`. A number written twice in one space, or a tag drawn twice on one spot, counts once, and so does a space the engineer tagged with the number of a tag left outside it (their tag stands for the nearest such tag); rooms without a number are left out. Rooms are never dropped: whether a plan ever uses a number twice on purpose is a question for the office. (`crates/rooms/src/repeats.rs`)
- **Strips measured out of sight.** Detecting opened the Rooms panel below the plan, and the plan, keeping its centre, lost strips at the top and bottom that had been measured. Ctrl+R now measures only what stays in view once the panel is open, the measured area stays framed on the plan, and drawings open with the Rooms panel and its hint ("Zoom to one floor, with no other plan in view, then press Ctrl+R.").
- **A setup counted on every floor.** Boundaries and tags were kept once for the whole drawing and added to every detection, wherever they were drawn. With the ground-floor setup open, floor 1 gained four ground-floor spaces (C-1, Z-1, W-1, W-2) from a copy about 70 m away: 17 rooms and 1,512.85 m² instead of 13 rooms and 1,014.34 m². Now they count on the floor where they were drawn (ADR-0006, decision 2). A wall line long enough to reach another copy stretches the reach over it: that copy's lines then divide spaces there, but without their tags they make no rooms. (`Setup::apply`)
- **Lost after exploring layers.** The engineer turned layers off while exploring and couldn't find the way back. Layers changed from the file and the view now have one (ADR-0002, update).

## Update, 9 Dec 2026: the same room in any view (M5)

- **A room's walls changed with what else was in view.** Seven views of D01's first floor, each holding all of hall F-01, read its walls as anything from 148.41 to 149.12 m. One copy of the floor alone read 149.11 m; with the next copy in view, the two read 148.40 and 150.80 m. The same building drawn in metres (D01), in millimetres (D02) and as a structural plan (D03) disagreed by up to 0.76 m on rooms of the same area. Areas moved far less, so the done tests didn't show it.
- **Why:**
  - i_overlay works on integers. Given floats, each call fitted an integer grid of its own to the box around what it was given, so more drawing in view moved a room's corners by fractions of a micrometre.
  - Where a wall runs into a round column, or three edges meet at a point, growing and shrinking a room (decision 4) can leave a spike of no width on its outline, as long as the fill. It counts twice as wall, and those micrometres decided whether it was left.
  - Square line ends overlapping at an angle leave teeth a fraction of a millimetre proud, and growing a tooth's corners threw spikes further out.
  - A column nearly as wide as the fill (radius 0.28–0.30 m) leaves a notch of about 10° between its two cusps once the room has grown. Mitred to its point, shrinking drew a spike 3.44 m into the room: 5.7 m more wall.
  - A gap was closed on the average offset of every line along it in view, so more drawing in view moved the closure and the jamb search with it.
  - Closed between its drawn ends instead, a gap runs on a slant where the face steps a few millimetres at it. A partition drawn to the face beside it, a hair long, then crossed the slant and kept the gap open: one of three copies of D01's bedroom 42 ran on into the space beyond its door (6.51 → 9.48 m²).
- **Decision** (`crates/rooms/src/grid.rs`):
  - Drawing points go on a 1 µm lattice tied to the drawing's origin, and the geometry runs on one integer grid 1,000 times finer, counted from that origin too. The same wall gives the same integers whatever else is in view. The code measures in floats local to the plan, which turn back into the same integers exactly. A plan up to two million kilometres from the drawing's origin is measured (UTM northings run to 10,000 km); lines more than 9,000 km from the first line in view are left out.
  - Lines are stroked segment by segment, as rectangles with square ends whose corners are whole grid steps from the line's ends, merged in one pass. Crossings snap to points within 2 µm from the first round of snapping. The library's own stroke starts from 1 nm and took two to three times as long for the same rooms; 0.5 µm and 8 µm gave the same rooms too.
  - Corners that cut off less than 1 mm² are taken off, smallest first (Visvalingam's method): before the fill, after the cut, and on rooms divided by the engineer's lines. That takes teeth, spikes and slits of no width, and points on straight edges. A spike's tip, its sides at most two lattice steps apart where the shorter ends, counts as the spike's own area, not the triangle it makes with the edge it carries straight on from: 0.3 m of spike at the end of a 3 m edge is 0.15 mm², its tip's triangle 1.65 mm².
  - Growing keeps corners down to about 6°, as before. Shrinking keeps corners of a right angle or wider and cuts sharper notches off one offset out, nearer what a round shrink would leave.
  - Openings (decision 2) close between the drawn ends of the wall pieces either side, and their jambs are looked for at those ends.
  - Growing and shrinking reach 10 µm past 0.3 m. A pilaster drawn exactly 0.6 m thick, a common module, sits on the fill's limit: turned and moved, it came out cut round in 207 of 400 placements, and on D01 0.6 m of bedroom 36's wall, standing 2.2 mm in, went either way as nanometres fell. Ten lattice steps are far past the lattice's rounding. Half a millimetre was tried too, and left a chord and a step on a column's arc in one of F-01's copies: 4.3 cm more wall.
  - A line keeps a gap open only if it ends more than a tenth of a millimetre past it. On the samples, lines that end within 5 mm past a gap end either 0.07 mm or less past it, as partitions drawn to the face do, or 0.25 mm and more; those still keep it open. Allowing the full 5 mm also cut D01's store 22 in three copies (4.68 → 1.58 m²), across two diagonal hatch strokes in its walls that happen to line up.
- **Evidence:**
  - F-01 reads 148.40 m of wall in all seven views. On the whole sheet its five copies read 148.404–148.405 m, within 1.2 mm; the copies themselves differ by up to 0.4 mm.
  - D01, D02 and D03 now give the same walls for G-1 (58.31 m), G-4 (79.60 m, with G-32 on D01 and D02), G-11 (29.10), G-13 (13.20), G-20 (7.84), G-23 (18.60) and G-28 (17.40). G-1 read 59.11 m on both D01 and D02 before: 0.80 m of spikes with no area.
  - Copies in one drawing agree. D09's eight copies of a lobby read 5.32 m² and 10.00 m each, against 5.32–5.51 m² and 10.00–11.01 m before. Four copies of a bedroom read 11.385 m² and 13.50 m each (13.50 or 13.90 m before), and five copies of a family living area 68.59 m² and 54.00 m each (68.81–68.82 m² and 54.41–55.81 m before). D07's three outdoor areas read 32.49 m² and 22.80 m each.
  - Done tests: the hall group reads 1,503.93 m² (1,503.91 before, traced 1,505.94); no other tracing moved. In the BOQ done test, items 1-1 (4,004.44 → 4,000.31 m²) and 5-1 (287.95 → 287.78) are reported, not checked; 3-1 and 4-3 moved by 0.01–0.02 and still pass.
  - On the 13 samples, rooms kept their areas within 0.05 m², except:
    - Doors that now close at the room's face. G-8 reads 33.03 m² on D01's five copies, D02 and D03 alike (33.30–33.31 before, with walls of 24.98–26.62 m). D07's two dining rooms, 64.94 and 65.01 → 64.25 and 64.33 m², took in the thickness of two walls. D01's washbasin areas (six copies) lose 0.06–0.12 m² and a bathroom 0.11 m², its three copies now reading the same 2.62 m².
    - D04's entrance, 7.47 → 7.59 m²: a pier 0.18 m thick standing in from its wall is now filled, as decision 4 intends, and so is 0.01 m² at the tip of a door swing that bounds the room.
    - D09: the family living areas and a lobby above, and one bedroom, 11.60 → 11.50 m², whose door recess is now closed over 0.8 m of its 1.1 m.
    - D08: one copy of the ground floor gains two rooms that its other copies already had: a door that now closes encloses a kitchen (12.80 m², whose tag was listed as not measured), and a strip tagged "GF".
    - D01's largest halls gain 0.05–0.13 m² (0.01%).
  - Closures: D01's floor 340 → 346, all of D01 13,096 → 13,182, D02 361 → 368, D03 2,873 → 3,053, D07 7,951 → 8,002, D08 1,140 → 1,149, D09 3,129 → 3,186; D04 unchanged. Looking for jambs at a gap's drawn ends finds some that the averaged point missed by a hair.
  - Stress test (kept out of the repo): 1,500 rooms of 10 × 6 m, each with a round column of radius 0.2–0.6 m in one wall, its centre up to 2.5 cm off the wall's face, turned and placed at random up to 500 m from a point half a million metres from the origin, each also moved up to 50 µm. Against the exact outline (the column filled over or cut round, whichever is nearer), 1,162 rooms were more than 5 cm off before and 77 are now; the median error went from 0.6 m to 1 µm and the worst from 8.07 to 0.25 m. A room and its moved copy differ by at most 6 cm, and three by 1 cm or more.
  - 84 unit tests in `etk-rooms`. The new ones: a room in any view and in a copy 85 m along, a plan 9,300 km from the drawing's origin, a pilaster exactly as thick as the fill in 41 placements, three column cases from the stress test (each at two placements), a column nearly as wide as the fill, openings closed at the drawn ends (a door and a short break), a line that only reaches a door (drawn either way), the corner filter (with a spike carrying on from an edge and a sharp corner beside a short one), the lattice, square stroke ends, and a line drawn into a room without dividing it. Removing the lattice, any of the three filters, the right-angle limit, the drawn ends in either branch, the square ends, the tenth-of-a-millimetre allowance at either end of a line, the spike's own area or its width limit, the bound from where the plan starts, or the fill's 10 µm fails a test, and so does widening that allowance to the line tolerance.
- **Speed** (laptop, release build, unit guess included; before → now):
  - D01 floor (4,377 lines): 104 → 86 ms; with its BOQ setup, 282 → 259 ms. A wider D01 view (6,417 lines): 111 → 116 ms. D02: 45 → 63 ms. D04: 26 → 25 ms.
  - Whole sheets: D07 12.5 → 4.1 s, D08 5.0 → 0.37 s, D09 1.8 → 1.0 s, but D03 0.46 → 0.99 s and D01 (142,635 lines) 5.1 → 17 s.
  - Merging the lines is most of the time: 15.9 s of D01's 17. With the library's own stroke, the wider D01 view took 340 ms, past the app's 300 ms progress threshold, and the whole of D01 52 s. How fast crossings snap doesn't change D01's time; the 64-bit arithmetic does. A 32-bit merge on the 1 µm lattice was tried: a D01 floor in 50 ms, but D07 and D09 slower, and whole sheets of D01 and D03 don't fit its ±1 km.
- **Known gaps:**
  - The stress test's 77 rooms still more than 5 cm off:
    - 57 have a column nearly as wide as the fill (radius 0.27–0.32 m), which comes out between filled over and cut round: up to 0.25 m of wall too much.
    - 16 have the column's centre 5–6 mm off the wall's face, about a line width: up to 0.20 m too much. A step of 0.1 mm where the wall line meets the column turns the mitre.
    - 4 are smaller columns (radius 0.20–0.24 m) that should be filled over. Two have their centre about 1 mm off the face; the old code filled them over and the new one partly cuts round them (0.22 and 0.25 m more wall). Two have their centre 2 cm inside the wall (0.09 and 0.10 m more).
  - 9 of the 1,500 read more than 1 cm further off than before: those two small columns, and seven with the centre 5–8 mm off the face (up to 0.16 m).
  - Shrinking now fills the tips of notches sharper than a right angle, up to one fill out (D04's door swing).
  - A whole D01 sheet takes 17 s, against 5 s before, and D03's 1 s against 0.46 s. One plan per Ctrl+R (next in M5) keeps whole sheets out of the app's way; the CLI still takes them.
  - Diagonal hatch strokes on a wall layer, lined up across a room, read as an opening when nothing crosses between them (store 22 is held only by a line that crosses 1.2 mm past). This was so before M5.
  - Growing and shrinking a room round a column it cuts round can leave a chord and a step on the column's arc, and micrometres decide where: the fill half a millimetre longer put 4.3 cm more wall on one of D01's five copies of F-01. Snapping crossings depends on everything in view, so a room's corners can still move by micrometres with the view: on the whole sheet, the copy in F-01's seven views reads 148.405 m against 148.404 m.

## Update, 11 Dec 2026: hatching is never a wall

- **A second opinion found it.** Each room of D01's ground floor was measured again with CADCraft, an AutoCAD-like program: its BOUNDARY and AREA commands, asked at each room's tag, on a copy of the plan that keeps only the wall layers' lines (blocks burst) plus the lines we add across openings. 19 of 26 rooms agreed to the centimetre. Pictures of the other seven, our outline over the drawing as the engineer sees it, showed lines of ours running slantwise across rooms where the drawing has nothing.
- **What was wrong.** D01 hatches its columns on the columns' own layer, which is a wall layer. A hatch's pattern lines reached the room finder as strokes like any others, and every hatch of one pattern lies on one family of lines across the whole drawing. Two columns a room apart each hold a piece of the same straight line, with the next pattern line beside it like a wall's other face; where nothing stood between them, the opening rule drew a line across the room. This is the gap noted on 9 Dec ("diagonal hatch strokes on a wall layer"), which turned out to be common: 27 such lines on D01's ground floor alone.
  - G-29 read 14.35 m², and now 22.04 (the engineer traced 19.25, leaving its washbasin recess to the WC beside it).
  - G-10 read 13.73, and now 22.32 (the engineer traced 23.10, with the doorway).
  - Corridor G-22 read 19.95, and now 31.46. Two small rooms at the hall's corners were cut in half (2.69 and 2.75, now 5.88 and 5.39).
  - Pattern lines also crossed real openings and kept them open. The glass partition between D01's two large halls is now closed at its doors: G-3 is 989.00 and G-2 507.64, where one space of 1,503.93 held four tags.
- **Why the done test had not seen it.** It compares a tracing with the rooms it holds only when their shapes differ by 5% at most, taking anything further off as a tracing of part of a room: G-10, 40% short, was skipped without a word. And the bill's items stayed within 1% of the engineer's sheet, the missing corner booked as "left untagged".
- **Decision.**
  - `etk-drawing` marks every stroke that comes from a hatch (`flags::HATCH`), and the room finder never takes one as a wall.
  - The done test prints every tracing that holds a room tag, compared or not. A tracing that differs for an understood reason is listed in the answers file with our figure, which must then stay put (`known | rooms | tracing | ours | why`).
  - `etk rooms --json <file>` writes the rooms with their tags' places, outlines, the wall layers and the added lines, for checks like this one.
- **Evidence.**
  - All 13 drawings, each whole sheet, before → now: D01 356 rooms, 15,975 m² → 352 rooms, 16,286 m²; D02 26 rooms, 2,141 → 24, 2,154; D03 38 rooms, 2,997 → 35, 3,036. The others find the same rooms; their hatching went from the wall lines too (D10 11,322 → 2,674 lines, D13 6,961 → 1,625).
  - D01's engineer tracings of single rooms, against ours: G-1, G-6, G-7, G-23 and G-24 to the centimetre; G-11 0.36 m² and G-28 0.13 m² under (doorways, below).
  - 175 unit tests in `etk-rooms`, one new: a hatch pattern on a wall layer bounds nothing.
- **Known gaps, found the same way and not fixed:**
  - **Doors facing each other across a corridor cut it.** Their jambs are in line, a door's width apart, like the two faces of a wall up to 1 m thick with the corridor as its opening. D01's ground floor has four such cells of 1.8 m², and corridor G-26 stops 1.15 m short of the kitchen partition. One of the two lines pairs with the faces of the cross walls behind the doors, whose own gap the corridor's walls cross; the other pairs with the first. A rule tried and withdrawn: "not an opening when no line at either end runs to the paired face" removed one line of the two, and also opened a double door between short returns (G-22) and a niche in a thick wall (G-14).
  - **A door between a wall's end and the face of the wall it stops short of is not closed** (D01's kitchen G-27, which only the false line above keeps apart from the corridor). The door block standing in the gap is evidence the rule does not use yet.
  - **A glazed partition counts as wall for wall finishes.** The partition between D01's halls adds 49 m to the lengths plaster and cladding are measured on.
  - **Doorways belong to no room.** The engineer's tracings take in the doorway through the wall (G-10 +0.78 m², G-11 +0.36, G-28 +0.13); rooms stop at the wall's face.
  - **The floor under a partition that divides two rooms is in neither** (7.31 m² under D01's hall partition, which the engineer's walkway hatch covers).
  - The second opinion checks how the lines are read and added up, not where openings are closed: CADCraft is given our closing lines, because alone it closes none (3 of 26 rooms). A false closing line shows in the picture, not in the numbers.

## Update, 11 Dec 2026 (later): the doors drawn say where the openings are

- **What was wrong.** The first two gaps above have one cause: openings were read from the wall lines alone, and wall lines only suggest where a door is.
  - Two doors facing each other across a corridor have their jambs in line, a door's width apart: by the lines, a wall up to 1 m thick with the corridor as its opening. The false lines cut D01's corridor G-26 short and boxed a 1.8 m² cell beside it, crossed the aisle between its washroom cubicles eight times, and on other sheets boxed in the lobby between two rooms' doors.
  - A door between a wall's end and the face of another wall has no second piece of line facing the first, so nothing was closed. D01's kitchen G-27 was kept apart from the corridor only by one of the false lines.
  - A first rule on the lines alone was tried and withdrawn the same day: it took away one false line of the two, and opened a real double door and a niche. What tells a jamb from a wall's face is not in the wall lines.
- **Decision.** The room finder reads the door swings drawn.
  - `Plan::swings` lists every arc of a circle that turns 25° to 100°, on any layer, shown or hidden: the samples keep doors on layers named for doors, for fittings, and on layer 0. Each comes with the end its leaf is drawn at: a line from beside the hinge to beside that end, on a layer that doesn't bound rooms (a wall's outline can run on across its door). With no such line, or one to both ends (a sill), the swing is not read: nothing says where it shuts.
  - `openings::at_doors` runs after the wall-line rule. A leaf 0.5 to 1.6 m wide whose hinge and shutting end both stand within 0.15 m of the walls is a door; two leaves that shut on each other are one door, hinge to hinge.
  - Where a closing line already runs along a door, nothing is added. Otherwise its opening is closed: where a wall ends at the door, by a line from each corner of that end along the wall's own face to what stands across the opening; where none does, by one line where the door shuts. Nothing is added where the wall's outline is drawn on across the door.
  - A closing line that runs from a corner of one door's opening to a corner of another's, across both doors, is taken away: the pieces it joined are two jambs, not a wall's face. One door is not enough: the line may be a wall's, with a door at its end.
  - A wall's end counts only when both its faces reach the far side of the opening equally far. A pier 0.6 m deep beside a closet's door passed the first version as a wall's end, and a line was drawn across the closet behind it: seen in the picture of the changed spots, not in any number.
- **Evidence.**
  - D01's ground floor: corridor G-26 21.66 → 23.73 m², whole to the kitchen's partition. Kitchen G-27 5.50 → 4.87: the engineer traced 5.04, the full 2.8 × 1.8 m, with the 0.35 × 0.5 m column in its corner; listed as a known difference. The washroom aisle is one space. No other room changed: 10 closing lines taken away, 4 added. 83 of its 93 door-sized swings have a leaf; the other 10 are glass doors drawn shut in the glazed partition.
  - All of D01's sheets: 114 closing lines taken away (78 across washroom aisles, 24 across corridors, 12 across lobbies) and 20 added, the same two doors on each sheet that draws them. Three more corridors gain the cell cut from them (28.21 → 30.28, 29.72 → 31.88, 28.55 → 30.71). 352 rooms, 16,286 → 16,338 m².
  - D09, whose doors are a different block: 43 closing lines added at doors between a wall's end and a wall's face, and 6 false lines taken away that ran along a lobby's wall between the jambs of two doors.
  - All 13 drawings and 20 more, each whole sheet: results change on D01, D02, D03, D09 and the 10 others that find rooms, all of them in the ways above; every kind of changed spot was looked at in a picture of our rooms over the drawing.
  - D01's quantities against the engineer's sheet: 3-1 +0.04% (was -0.15%), 3-2 -0.52% (was -0.01%: the kitchen's column), 4-1 -0.04%, 4-3 -0.74%.
  - 184 unit tests in `etk-rooms`, 9 new: the two cases above, a pier beside a door, a double door, cubicles with their outline drawn across the doors, swings that are not doors, and how swings and their leaves are read.
- **Known gaps.**
  - A door drawn with no swing, or a swing with no leaf, is no evidence: two such doors facing each other still cut a corridor.
  - An archway between the jambs of two doors that face each other (a lobby as wide as its doors, open on one side) would lose its closing line. None in the samples.
  - The other gaps of 11 Dec stand: glazed partitions as wall, doorways, and the floor under a partition.

## Update, 11 Dec 2026 (night): the finder lists the spots it guessed at

- **Why.** A wrong closing line shows in no number: the pier beside the closet above was caught by eye. Nobody checks every opening of 350 rooms, so the finder says where its result rests on a guess.
- **Decision.** `Found::doubts` lists two kinds of spot, each with a line at it.
  - `NoDoor`: a closing line 0.5 m or longer with a space on either side, a room on at least one, and no door drawn that shuts along it. It is an archway, or two walls' ends that only happen to be in line. A line on one face of a wall looks through the opening for the space behind; an opening closed at both faces is listed once. A line with the outside behind it (a window) is not listed, nor one between two spaces without a tag: no room's measure hangs on it.
  - `DoorOpen`: a door whose hinge and shutting end stand within 0.15 m of a line, with one room on both sides of where it shuts and no line drawn there. Its opening was not closed, and two rooms may be measured as one. A swing without its leaf may shut at either end, and both must be so.
  - A leaf drawn open beside a closing line is not a door in that opening: only where the door shuts counts.
  - `etk rooms` prints the spots, and `--json` lists them. The app does not show them yet.
- **Leaves drawn wide open** (`openings::shuts_at`). D07 draws each leaf a quarter turn open and 60° of its swing, so the arc ends in the room and the door was read as shutting there. Where the arc's far end stands clear of every line and a quarter turn from the leaf does not, the door shuts there.
- **Evidence.**
  - D01's ground floor: 8 spots, each looked at in a picture and each a real opening with no door: two niches in the hall's south wall, the washroom's entrance, the end of the arcade, two entrance recesses, a stair's landing, and a room's way into its own washroom. Its 93 doors raise none.
  - All of D01's sheets: 98 spots for 352 rooms. D02 and D03: 8 each. The ten other drawings that find rooms: 0 to 12.
  - D09: 4 doors left open, all real. A line crosses each opening 0.2 m from a jamb, so the rule above takes the door for blocked, and a room is measured with its lobby. Listed, not closed.
  - D07: 20 closing lines added at doors 0.8 to 1.1 m wide and one false 1.4 m line taken away; a room of 112.0 m² that ran on through an open door is 99.2. Its spots fall from 40 to 8. No other drawing's rooms change.
  - A first version listed every door the rule could not close. It raised 10 false alarms on D01's ground floor, at double doors in a partition whose closing lines are each shorter than half the door. Asking what lies on either side of the door raises none.
  - 188 unit tests in `etk-rooms`, 4 new.
- **Known gaps.**
  - A space that holds several room numbers is not in the list: its name says so already ("G-32 + G-4").
  - D09's four doors are listed, not closed.
  - A closing line that is wrong and has a door drawn in it is not listed.

## Update, 11 Dec 2026 (late night): columns in opposite walls are not an opening

- **Why.** A look at D01's other sheets by picture found a bedroom of 16.1 m² whose mirror twin measured 19.5. A column 0.2 by 0.6 m stands flush in each side wall, their edges end level across the room, and the gap rule closed between them as it does between an opening's two faces. Three more bedrooms on that sheet were cut the same way, to 6.5 m² of 16.3. All four were in the list of spots to look at, but a false wall is still a false wall.
- **Decision.** Two changes in `openings::close_parallel`.
  - **Lines running through both ends** (`across_a_room`). Beside short pieces, a gap also lies across a room where at each end a line runs through: back from the gap and on past the face it pairs with, both by more than lines are joined across, and one way by more than the thickest wall. A jamb stops at its wall's faces; a line running through is the room's side, and nothing stands out of it. Columns that stand out of the walls are still closed between.
  - `Grid::reach` follows a line drawn in pieces. The bedroom's wall face is three lines, on two layers, that meet at the column.
  - **The other face must be open too** (`OPEN`). A gap pairs with a gap in the wall's other face only where that one covers two thirds of it. Before, half of the narrower of the two was enough, so a column's edge 0.36 m before a room's end wall paired with the window in that wall, 1.7 m of the 3.7 m. A gap that faces a face drawn solid leads into that face, not through a wall.
- **Evidence.**
  - D01's other sheets: the four bedrooms are whole, 16.2 to 16.3 and 19.6 m², beside twins of 16.3 and 19.5.
  - D01's ground floor, which had been checked by picture: G-19 was 5.39 m² and is 6.26, G-21 was 5.39 and is 5.88. A strip 0.1 to 0.3 m deep was cut off in front of the door in each, between two columns' edges. The picture pass at the scale of a floor did not show it; mirrored rooms that differ did.
  - D29 to D35, another issue of the same floor: its two mirrored rooms 20 and 21 were 4.95 and are 5.88, as G-21.
  - All 33 drawings: no room appears or goes, and no room gets smaller. D01's spots to look at fall from 98 to 86. D09 grows by 0.9 m² in spaces its tags do not name.
  - A cubicle aisle whose fronts' faces are drawn on across the doors is no longer cut by the gap rule alone: the door rule had to take those lines away before.
  - 190 unit tests in `etk-rooms`, 2 new.
- **Known gaps.**
  - A window or door wider than two thirds of the room, with flush columns just before it, still pairs. The spot is listed.
  - Rooms drawn twice or mirrored are not compared with each other. That comparison found all of this, by hand.

## Update, 12 Dec 2026: a wall face cut under a fill is mended

- **Why.** Mirrored rooms that measure differently are a check that needs no engineer. On D01 a hall measured 31.88 m², its twin 30.71. The wall between them is two walls 0.2 m thick with a 2 cm joint, and the hall's own face was cut for 0.95 m where a stair's handrail is drawn over it as a fill. Nothing closed the cut: it pairs with no gap in the other face. So the hall ran on inside its wall, 0.2 m wide, for the wall's whole length.
- **Decision.** A gap in a face that pairs with nothing is closed when no line turns off at either of its ends (no jamb) and a face within the thickest wall runs solid behind the whole gap. Then the gap opens only into the wall itself. A gap with jambs is a niche and stays part of the room; a gap with nothing behind it is a way through and stays open.
- **Evidence.**
  - D01: the hall is 30.72 m², its twin 30.71. No other room changes; 95 new closing lines fall in walls and spaces without tags.
  - D29 and D31 are two issues of the same plan. Room 9 read 37.33 m² on one and 37.91 on the other; both now read 37.33, and the two issues match room for room.
  - All 33 drawings: no room appears or goes. D09's second plan loses 0.3 m² from a space its tags name with door tags.
  - A second rule was tried with it, that a gap pairs only with a gap in the other face about as wide. It merged three rooms on D02 and was dropped.
  - 191 unit tests in `etk-rooms`, 1 new.
- **Known gap.** A wall face cut under a fill with a jamb drawn at one end is not mended.

## Update, 12 Dec 2026: an expansion joint is no wall

- **Why.** A picture check of every room on the samples found D02's north corridor cut in two by a 2.4 m line, with 83 m² of it left as a space with no tag. The line sits on an expansion joint: two lines 5 cm apart through the building's depth, which the corridor's walls stop at. Read as a wall 5 cm thick, the corridor crossing it is an opening. It was flagged, but the tool should not have closed it.
- **Decision.** Faces no further apart than lines are joined across (`join`, 0.1 m) are no wall when the room's walls run on past them at both ends of the gap. "Run on past" is now measured from the paired face too, since a joint leaves nothing drawn between its two lines.
- **Evidence.**
  - D02, D03 (both sheets) and D29/D31/D33/D35: the corridor rejoins its lobby (+83.3 m²) and one false flag goes. D01: the same on its three copies of that floor (+249.9 m²).
  - No other room on the 33 drawings changes.
  - The unit test of two doors facing each other across a corridor now finds the corridor whole from the lines alone. It had recorded the old cut as a known limit.
  - 192 unit tests in `etk-rooms`, 1 new.
- **Known gap.** A real partition thinner than 0.1 m whose opening is as wide as the room, with the room's walls running straight past it, now stays open.

## Update, 12 Dec 2026: a tag with a leader names the room its line points to

- **Why.** The picture check found four rooms on D02 that were never measured and never flagged: a stair hall of 37 m², the women's toilets, a toilet block and a store. These rooms are too small or too full to hold their tag, so it is written outside them, in a box, with a line from the box to a dot inside the room. The tool read each tag where it is written and joined it to whatever room it stood in, so the main hall read "G-9 + G-12 + G-2".
- **Decision.** A line on the tags' layer is a leader when it runs from near a tag to a dot on that layer and is at least two text heights long. "Near" means within one and a half text heights, to allow for the box drawn round a number. A dot is a filled patch, about round and no wider than the tallest text. The tag, with the lines written beside it, names the room the dot is in. The texts stay where they are drawn, so names read as before; only finding the room uses the dot (`Plan::leads`, `Plan::tag_at`).
- **Evidence.**
  - D02: rooms go from 24 to 28. The stair hall (37.33 m²), the women's toilets (8.69), the toilet block (9.71) and the store (5.64) are measured, the hall reads G-2 alone and the corridor G-4. Space with no tag drops from 115.6 m² to 54.5.
  - D01: the same on its copies of that floor, plus seven small toilets and basin rooms drawn the same way, three copies each. Rooms go from 352 to 381; one copy of each new room was checked by picture. Four more openings are listed to check, all doorways of the new rooms with no door drawn.
  - The traced take-off: the corridor tracing over G-4 and G-22 now matches to 0.09%. It was +4.05%, with the toilet block's tag inside it. The store and its corridor are compared for the first time: 29.37 m² against the tracing's 30.29, which takes in the wall between the two stair flights and a strip at the store's foot.
  - The other 31 drawings: nothing changes.
  - 193 unit tests in `etk-rooms`, 1 new.
- **Known gaps.**
  - A toilet block's tag measures only its lobby. Each cubicle is a closed space of its own with no tag.
  - A setup saved before this change types rooms by their old numbers ("G-9 + G-12 + G-2"), so those rooms come out untyped until typed again.
  - A leader that ends in an arrowhead instead of a dot, or bends more than twice, is not followed.

## Update, 12 Dec 2026: a digit in a name is not a room number

- **Why.** The picture check found D29's rooms numbered "1 + 23", "4 + 29" and "560 + 2". These are one room each. "غرفة" and its "1" are written as two texts on one line, with the room's number in a box below, and the hall's name carries its capacity, "560". With no lettered number ("G-2") in the tag, every bare number counted as a room number. The same sheets draw every tag twice, one copy on the other, so names read "دورة دورة مياه مياه".
- **Decision.** A bare number on a line with words is part of the name when another bare number stands on a line of its own. With none standing alone, the old rule holds, and the bare number is the room's number. A line drawn twice on one spot (same text, within a quarter of its height) is read once.
- **Evidence.**
  - D29–D36, eight sheets of one drawing: 44 rooms take their right number ("23", name "غرفة 1"; "2", the hall, its capacity "560" back in its name; "03", name "سلم - 1"), and the names of 120 more lose their doubled words.
  - "18 + 16" stays two numbers: two rooms in one space, split only by a line on the tags' layer.
  - The other 25 drawings: no number or name changes.
  - 194 unit tests in `etk-rooms`, 1 new. One old test drew 30 identical texts at random and two landed on one spot; it now draws distinct texts.

## Update, 12 Dec 2026: two room numbers in one space are a spot to check

- **Why.** The done test asks that every spot still uncertain be one the app lists by itself. A space holding two room numbers is one: an opening between the two rooms was not closed, or no wall is drawn there, so the two are measured as one. Until now only its row said so ("G-16 + G-18"), and the picture check found such rooms that nobody had looked at.
- **Decision.** Each room holding two room numbers or more is listed with the openings to check (`DoubtKind::Shared`), at the line from its first number to its second. It is worked out from the rooms as divided, so a line the engineer draws between the numbers clears it. A number written twice is one room tagged twice and is not listed.
- **Evidence.**
  - Listed on the clean drawings: D01's "7 + 4" (a stair open to a living room, three copies) and "G-16 + G-18" (two rooms joined round the steps under a niche, three copies), the same pair on D02, D03 and D29/D31/D33/D35. Before the name fix (9f21db5) D29's sheets would have listed five more rooms whose second number was a digit in a name.
  - D07 and D09, read with their window and door tags as room tags, list every space holding two of those.
  - 195 unit tests in `etk-rooms`, 1 new; 1 new UI test (the count reads "Opening 1 of 1: two room numbers in one space").

## Update, 12 Dec 2026: a column standing on its own is no wall's end

- **Why.** The picture check found a stair hall on D02 cut by two closing lines across its landing, with a strip of 3.06 m² left as a space with no tag. A column 0.2 by 0.8 m stands free in the hall, level with a column set in the hall's side wall. The gap rule read the two as the ends of a wall 0.8 m thick with an opening 3.8 m wide. The spot was listed, but a false wall is still a false wall.
- **Decision.** A gap does not pair when, at one of its ends, a column stands on its own and reaches from the one face to the other. "On its own" means the lines there, with every line that meets or crosses them, make an outline no more than the thickest wall across either way (`Grid::standing_free`). Two limits keep it from reading walls as columns.
  - Posts in a row still pair. If a post has another gap beyond it in the same line, it is one of a screen's or a colonnade's posts, and the gaps between them are openings. D02's glass screen between its two halls is drawn as posts 50 by 150 mm; without this limit the two halls ran together.
  - The column must reach both faces. A box drawn inside a wall's mass, clear of the wall's lines, with its side in line with one face, is a column within the wall. D01's basin rooms have one beside their doorway; without this limit the doorway's floor joined the room.
- **Evidence.**
  - The stair hall gets its landing back on all 14 copies across D01, D02, D03, D25 and D29–D37 (41.43 to 44.65 m², or 41.23 and 41.53 to 44.45), and one spot fewer is listed on each.
  - No other room on the 33 drawings changes.
  - The traced take-off: the engineer's outline round the whole ground-floor block (1916.04 m²) is now met by 1876.36, up from 1873.14.
  - 198 unit tests in `etk-rooms`, 3 new. One old test's drawing had a wall stub standing in the air; it now stands on the wall below it.
- **Known gap.** Two free columns in a row, level with a column in a wall, are read as posts of a screen, and the gaps between them stay closed.

## Update, 12 Dec 2026: a space with a door, standing in a room, is taken off it

- **Why.** The picture check found a stair hall on D03 measured with the lift shaft standing in it: 48.12 m², the shaft and its walls (6.4 m²) included. Decision 4 took off only tagged rooms standing in a room, so an untagged space inside one counted as the room's floor, and was not listed either.
- **Decision.** A space of at least 1 m² standing in a room is taken off with its walls, to the centres of their outer faces, and listed with the spaces that have no tag, when it has a door. A door here is an opening through a wall, closed on both faces: one closing line on the space's outline, the other as long and level with it, no further away than the thickest wall, its ends within 0.1 m. A space you go into through a door is one of its own. Spaces without one stay in the room, as before. That covers the inside of a column, and a niche, whose mouth is open, drawn shut, or closed on one line.
- **Tried first.**
  - Taking off every space standing in a room took off a column drawn with a frame round it.
  - Asking for walls round the space, measured as area per length of outline, also took off a niche: a block standing in D01's main hall with a niche in it, 3.56 m². Its mouth is closed on one line, and is listed as an opening to check.
  - Asking for walls all round missed D03's own shaft. The inner face of its left wall is not drawn, so the shaft runs out to the outer face, as a niche runs out to its mouth.
  - Asking only for a closing line on the outline still took off the niche. Its one line closes it, and it is the pair of lines that tells a door through a wall.
- **Evidence.**
  - Nine copies of that stair across D01, D03 and D30–D36 go from 48.12 to 41.73 m². The shaft is listed as a space (5.2 m² on D03: its left wall's strip with it, as the face is missing), and its door, closed with no door drawn, is listed as an opening to check.
  - No other room on the 33 drawings changes.
  - 201 unit tests in `etk-rooms`, 3 new: a shaft with a door, a niche open or drawn shut, and the door rule itself.
- **Known gaps.**
  - A shaft drawn without its door stays in the room, as does a duct.
  - Two outlines with nothing joining them read as a column in a frame.

## Update, 12 Dec 2026: a tag is read whole

- **Why.** The picture check found a niche tagged as a room of its own on D02, with its number inside the niche and its name written just above the line across its mouth. Each line of a tag went to the space it stands in, so the hall took the niche's name ("the hall's name, then the niche's") and the niche had none.
- **Decision.** A name written beside a room's number, as [`beside`](../../crates/rooms/src/plan.rs) reads it, goes with that number when all of these hold:
  - that number is the only one beside the name;
  - no number beside the name stands in the name's own space;
  - that space is numbered without the name (or the name stands in no space);
  - the number's room has no name of its own.
  When the hall is numbered only beside the name, or the niche has a name of its own, nothing moves.
- **Evidence.**
  - The niche gets its name, and the hall loses it, on all six copies across D01–D03.
  - No other name or room on the 33 drawings changes.
  - The traced take-off test now finds a room inside a tracing by where its number is, not by any line of its tag. The niche's name stands inside the engineer's outline round the hall's block, its number outside.
  - 202 unit tests in `etk-rooms`, 1 new.

## Update, 12 Dec 2026: a tag in a sliver names no room

- **Why.** The picture check found room 17 on D29 measured as 0.26 m², a strip 75 mm wide. Its tag box was written across the outer wall, and the middle of the text fell between the wall's face and a window's reveal line. Each tag went to the smallest space it was in, however narrow.
- **Decision.** A tag whose smallest space is narrower than 0.15 m on average (twice its area over its perimeter, measured to the line centres) names no room. It is listed with the tags not in an enclosed space, for the user to see. It does not fall through to the space round the sliver: on D09 that sent a window tag on a wall into the sheet frame's space, a room of 29,000 m², and on D07 one into a 14 m² space round the building.
- **Evidence.**
  - Room 17 goes from D29, D31, D33 and D35 (0.26 m²), and its tag is listed instead.
  - Seven door and window tags on D07 and D09 no longer make rooms of 0.02–0.15 m².
  - No room appears or grows on the 33 drawings.
  - 203 unit tests in `etk-rooms`, 1 new: a cavity wall between two rooms, alone and inside a frame.

## Update, 12 Dec 2026 (later): posts in a row stand with open gaps between them

- **Why.** The picture review of D01 found two halls, mirror units side by side, each losing a strip 5.05 by 0.8 m (4.04 m²) to two closing lines. In each hall a column 0.2 by 0.8 m stands free beside the stair, level with a column set in the outer wall. The rule above (a column standing on its own is no wall's end) let it pair all the same. The four column ends in that line, 5 m apart, read as posts in a row, and the party wall between the halls was not taken into account.
- **Decision.** A post is one of a row only if the gap beyond it is open: no line drawn as a wall runs across it. A screen's posts stand with open gaps between them; columns with a wall between them are in two rooms.
- **Evidence.**
  - The two halls go from 34.60 to 38.80 m² and from 34.50 to 38.71 m², on all three copies of each. Six fewer openings are listed to check.
  - On the house drawing D07 (not yet read reliably), two spaces named by window tags grow by 0.25 and 0.64 m².
  - Nothing else on the 33 drawings changes.
  - 204 unit tests in `etk-rooms`, 1 new: two rooms with a party wall between their free columns. Without the check it fails.

## Update, 12 Dec 2026 (later): a number with words either side of it is part of the name

- **Why.** The picture review of D01 found a hall in a copy of the plan with no lettered number, numbered "560": its tag reads "the hall's name - 560 seats", in four pieces on one row. With no other number, the bare one on a row with words was taken as the number (the update above keeps that for "Room 5").
- **Decision.** A number with words before and after it on its row, in reading order, is inside the name, never the room's number. One at either end of the row can still be.
- **Evidence.**
  - The hall's four copies (D01 twice, D25, D37) read with no number and "560" in their name.
  - No other name or room on the 33 drawings changes.
  - The unit test for digits in names gains the case.

## Update, 12 Dec 2026 (later): a space no tag names takes a name written in it on another layer

- **Why.** The picture review found two entrance lobbies of 202 and 160 m² measured only as spaces with no tag, on each of four drawings of one building (D01's ground-floor copy with no lettered numbers, D25, D37). Their names were plainly written, but on the general text layer, while every tag the tool reads is on the area layer. The office tags the rooms it schedules and writes the lobbies' names among its notes. A space with no tag can take no room type, so its floor never reaches the bill.
- **Decision.** When the tags are on layers named for them, the plan also reads texts that name a room on the other layers. Each must be written as a room's title is: at least as large as the tags' middle size, and no more than three times it. Notes and callouts are smaller, such as "ablution area" pointing at the basins along a terrace's wall, and so are the lift labels. Sizes are the texts' own as set in the drawing; the letters' boxes differ between scripts. Each name brings along the words written beside it on its layer at its size ("بهو المدخل" over "الرئيسي"). Such a text names the space it is in only if:
  - no tag does;
  - it is the space's only name (its lines beside each other);
  - no tagged room stands inside the space, as one does in a sheet's frame that holds the plan.
  
  The room has no number. Names not used are dropped: they are never listed as not measured. A line the engineer draws across such a room leaves the name with the piece it is written in.
- **Evidence.**
  - D25 and D37 gain both lobbies, 202.21 and 160.26 m², named in full.
  - D01 gains them in the copy with no lettered numbers, and the back lobby in a lettered copy too.
  - A first try sized names by their letters' boxes. It also named a 233 m² terrace after the small "ablution area" callout at its basins, and eleven lift shafts after their labels. Seen in a picture, the callout names a spot, not the terrace.
  - No other room on the 33 drawings changes, and no tag moves.
  - 206 unit tests in `etk-rooms`, 2 new:
    - the engine: the lobby beside a tagged room, then two names apart, then the name in a frame round the plan;
    - the plan: the lobby's two lines read, and a title and a callout left out.

## Update, 12 Dec 2026 (later): lines on a layer of area boundaries divide rooms

- **Why.** The picture review of D29 found entrance lobby 4 measured as 202.09 m², with no flag. It took in a corridor and a walkway, 135.66 m², that no wall or door separates from it. The drafter marks where the lobby ends with a dashed line on layer A-AREA, and draws three small rooms behind the main hall apart the same way (16, 17 and 18). Those lines were not read at all, so the lobby took in the corridor and the three rooms read as one space, flagged "18 + 16".
- **Decision.**
  - Lines on a layer named for areas (A-AREA, A-AREA-BNDY; not one for their tags, texts or patterns) divide rooms as the engineer's lines do (ADR-0006). They are never walls, and are not counted in wall lengths.
  - A dashed line comes as a stroke for each dash, so pieces of one straight line are joined across gaps up to twice the shorter piece.
  - Each line runs on 1 cm at both ends, as the engineer's do: drawn to a wall, it can stop at the face or a dash short of it, while rooms reach half a line further.
  - A piece they cut off with no tag, too small to list (under 1 m² or under 0.5 m wide), goes back to the piece it lies against. On D29 a line runs 5 cm inside a glazed partition, and three short ones box in the steps in front of two recesses in the hall's end wall; cutting there would have lost 3.4 m². The engineer's own lines still cut where drawn: one 0.3 m from a wall takes that strip off, as the D01 bill's beam line needs.
- **Evidence.**
  - D29 and its copy D33: lobby 4 goes from 202.09 to 66.43 m², and the corridor is listed as a space with no tag. The "18 + 16" space becomes room 16 (4.07), room 18 (11.01) and room 17 between them (2.30). Its number is written in the wall's strip, so the number is listed as not measured and the room is named from its other line.
  - D31 and D35 (a second sheet of the same plan): the same, but with no line between rooms 16 and 17 (6.38 together).
  - Nothing else changes on the 33 drawings, which have no other such layer.
  - 208 unit tests in `etk-rooms`, 2 new:
    - dashes joined, a tag layer's box left out, solid lines far apart kept apart;
    - a line stopping 3 mm short of a wall still divides, while a shaving line and a boxed-in step leave the room whole.
  - Mutation checks: without the run-on or the glue-back, the second test fails.

## Update, 12 Dec 2026 (later): a jamb drawn part of the way still ends an opening

- **Why.** The picture review found D25's main hall at 1013.13 m² with no flag. It took in two side rooms behind the niche in its end wall, and the steps between them, through two openings 1.8 m wide with no door leaf drawn. Two copies of the same plan in D01 do the same. Three other copies in D01 close both openings and list the side rooms apart (19.09 m², flagged as two rooms in one space).
  - The difference is in the drawing. In the copies that go wrong, the column at each opening's end has its side drawn from 0.4 m in (0.52 m for the other), of 0.7. The hatch runs up to where the line should be. At the face's end no line turns off it, so the opening had no jamb there and was left open.
- **Decision.**
  - At an opening's end with no line turning off the face, a wall line in line with the end, between the face and the wall's other face, is the jamb drawn short. It must be longer than two line widths and not parallel to the face.
  - The rest of the jamb, from the face to where the line starts, is drawn in as a closing line, so the room doesn't run on into the column.
  - A line in line with the end but out in the room is no jamb.
- **Evidence.**
  - D25, its copy D37 and D01's two copies: the hall goes from 1013.13 to 989.00 m², as in the other copies (989.00 and 989.12). The side rooms and steps are listed as a space with no tag, 19.00 m². The niche is listed as its own space (2.03 m²), no longer inside the hall. Each copy gains 3 openings to check: the two side openings (no leaf drawn) and the niche's mouth.
  - D01's bedroom 32: 15.47 to 15.46 m² in all three copies. Its 0.76 m opening is now closed at the wall face, not 20 mm in.
  - Elsewhere the rule closes openings already closed at the wall's other face. On D02, D07 and D09 every room, space with no tag and flag is unchanged.
  - 209 unit tests in `etk-rooms`, 1 new: one jamb drawn in full and one from 0.4 in, the rest drawn in; and a line in line with the end but out in the room is no jamb. Without the rule the test fails.

## Update, 12 Dec 2026 (later): a dimension bounds nothing, whatever its layer

- **Why.** The picture review of D09 found strips cut off some 25 rooms with no flag: baths, bedrooms, dressing rooms, a cinema, two control rooms. In each, an edge of the room ran on a dimension line, up to 0.6 m inside the wall face. D09 draws its dimensions on the wall layer, so their lines were read as walls. Copies of one room came out at different sizes, as each copy's dimensions fall differently.
- **Decision.**
  - The drawing reader marks every line of a dimension. That means the lines of the picture AutoCAD keeps in the dimension's block, drawn through the dimension. Rooms skip them as they skip a hatch's pattern, on any layer.
  - A dimension saved with no picture is drawn from what it measures, and acadrust keeps no trace of the dimension in those lines. Those are still read; AutoCAD always saves the picture.
- **Evidence.**
  - D09: the copies agree where they did not:
    - the bedrooms are 13.60 ×4 and 15.76 ×5;
    - the baths are 2.56 ×3 and 3.60 ×2;
    - the master bedrooms are 18.62 ×4;
    - the control rooms are 5.50 ×2, and the dressing rooms 7.19–7.20 (the review's own sums are 5.50 and 7.20);
    - the cinema is 19.75 (was 16.13).
  - D09 changes in other ways too. Doors left open fall from 4 to 0. Openings with no door to check go from 4 to 9: alcoves that a dimension had closed off, now open to their room.
  - D04: two roof terraces gain 7.14 m² each. D07: a 0.24 m² sliver cut by a dimension is gone. Nothing else changes on the 33 drawings.
  - A test writes a drawing with a wall and a dimension, both on the wall layer, with the dimension's picture in its block. Every line of the dimension is marked, and the wall is not. Without the block check, the test fails.

## Update, 12 Dec 2026 (later): a wall stopping a few centimetres short of another's face meets it

- Found by: the picture review of D29. Two of the ten WC cubicles in a toilet block were not measured at all, not even as spaces with no tag.
- Cause: the partition between the two cubicles is drawn with both faces stopping 47 mm short of the outer wall's face, and its end is left open. The two cubicles were one space through that slot. The space averaged less than 0.5 m wide, so it was dropped as a sliver.
- Rule: when a wall's two faces end level and a few centimetres (up to `join_m`, 0.1 m) short of one line drawn across both their ends, each face is carried on to that line. This is the same as a break of a few centimetres in a straight line, which is already joined.
- Limits, so the rule cannot read something else as a wall:
  - The faces are more than three quarters of `join_m` apart (7.5 cm). Thinner is a door's leaf or a frame, which stops short of its swing's arc. A first version had no such limit. It closed a door's swing off a living room on D01, D25 and D37 (16.57 → 15.83 m²).
  - The line across is a wall's face: at least as long as the thickest wall is thick, and running on past both faces.
  - A single line stopping short, such as a step's edge, is left as drawn.
- Result: D29's two cubicles are listed, 1.59 m² each. No room changes on any of the 33 drawings, and nothing else in the named-mode report changes.
- A test draws the partition stopping short, open and capped, and checks four cases are left alone: a single line, a wall stopping 15 cm short, a door's leaf, and a face too short to be a wall's. Without the rule, the test fails.

## Update, 12 Dec 2026 (later): what stands in a space and holds rooms of its own is not its floor

- Found by: the picture review of D03. A ring of wall strips round a block of two cubicles was listed as a space with no tag, 8.15 m². The two cubicles were listed on their own too, so their area was counted twice.
- Cause: a space with no tag was measured by its outer outline. Anything standing inside it (an island of lines not joined to its walls) counted as its floor.
- Rule: islands standing in a space with no tag that hold a room or a listed space are taken off it, with their walls. The size test then runs on what is left: at least 1 m² and 0.5 m across on average.
  - A ring of wall strips or a parapet's inside is narrower than that, so it is no longer listed.
  - A column standing in a space is floor still, as it is in a room.
- Results on 11 drawings: rooms and openings to check are unchanged everywhere. Some 230 listed spaces go, every one a ring counted round what was already listed inside it:
  - a roof drawn as two nested outlines (D01, 145 m² ×2);
  - a parapet's inside round the roof terraces (D04, 130 m² ×2);
  - panels drawn as nested rectangles (D04);
  - D03's cubicle block.
  Spaces holding rooms shrink by those rooms: D09's sheet frame goes from 16,539 to 12,487 m².
- A test draws a space with a block standing in it, holding a space, and a hall with a store tagged in it and a free column. Without the rule, the ring is listed at 16 m².

## Update, 12 Dec 2026 (later): a door drawn on a layer of walls

- Some drawings put their doors on a layer of walls (D04 and D22 draw them on the windows' layer). A leaf on such a layer was never read as a leaf, because a wall's outline can run on across its own door. So the swing's arc and leaf stayed as walls and cut the floor the door sweeps out of the room.
- Now, when no line on other layers tells which end the leaf is at, lines on wall layers are looked at as well. The leaf is the line from beside the hinge to the end that stands free in the room. The other end, where the door shuts, has a wall's line through it: its jamb. When both ends or neither look like that, the swing stays without a leaf, as before.
- For a door with a known leaf, its own lines no longer count as walls:
  - the pieces of its arc;
  - the leaf's edges, which run from beside the hinge to beside the leaf's end and are about as long as the leaf;
  - the short edge across the leaf's end.
  A nib of wall beside the hinge, or a jamb's end touching the swing's circle, stays.
- Results on 33 drawings: two rooms change. D04's entrance goes from 11.15 to 11.93 m², and a D22 bedroom (three copies on each of three sheets) from 30.52 to 31.02 m². Both were checked by picture. Openings to check and spaces with no tag are unchanged.
- A test draws a door on the walls' layer with a jamb where it shuts. The leaf is read, and only the leaf and the swing leave the walls. A sill drawn on the walls' layer where a door shuts leaves the swing without a leaf and changes nothing.

## Update, 12 Dec 2026 (later): header lines mark an opening from a wall's end to a face

- D04 has a doorway from a wall's end down to the face of a wall turning off, 1.15 m below, with no jamb across from the end. Openings are paired jamb to jamb, so this one was never closed, and a sitting room of 24 m² was counted in the living space next to it, unflagged.
- The drawing marks it: dashed header lines on a layer of hidden lines run along both the end's faces, from the end to the face across. Now lines on layers of hidden and overhead lines are read too ("hidden", "A-DETL-HDLN", "A-OVHD"), never as walls. A wall's end is closed to the first wall across its way when all of these hold:
  - the header lines run along both its faces, at least three quarters of the way (dashes joined);
  - the faces are a wall's thickness apart and end level;
  - the end is drawn across from one face to the other.
  A wall that steps back turns at a corner, with nothing drawn across, so it is no end.
- These closures go through the same check as any other: with no door drawn and a space on each side, they are flagged.
- Results on 33 drawings: one room changes. D04's living space goes from 64.57 to 40.36 m², and the sitting room is listed at 23.92 m², checked by picture. Its doorway is flagged. D03 gains closures between piers under a beam outside the building, and nothing measured changes there.
- A test draws the D04 doorway. Without header lines, with them along one face or under half the way, or with the end not drawn across, nothing is closed. Nor is anything closed where the wall carries on under its header lines.

## Update, 12 Dec 2026 (later): a leaf drawn open past its arc, and a glass panel beside a door

- D08 draws its doors with the leaf square to the wall and the arc stopping about two thirds of the way. The leaf's end stood beside neither end of the arc, so it was never read. Its exterior doors then stayed open, and the hall inside, about 90 m², was counted with the outside as one 26,663 m² "room", unflagged. Now a line from beside the hinge to the swing's circle, a little past one end of the arc (in the way the door swings, no more than 50° past), is that end's leaf.
- Beside one of those doors stands a glass panel, drawn as lines along the wall with nothing drawn across its end. A door's opening needs a jamb at each end, and a jamb was only a line drawn across the wall, so the door still hung in no opening. Now a wall's face taking up again from beside the door's end counts as a jamb too. The line closing the opening then stops where the face takes up again, if that comes before any line across its way.
- Results on 33 drawings:
  - D08 (and D23, the same building): the hall is measured at 89.79 m², and the outside drops to the leftover frame. Two doors there now carry the "door at a wall, not closed" flag, because the same space lies on both sides of each: the hall reaches round through a gap the drawing leaves. That is for the next review.
  - D03: a bath and the wash space in front of it, one room of 6.10 m² before, are 2.61 and 2.63 m², with the door between them closed. Checked by picture.
  - Nothing else changes.
- Tests: a leaf drawn square to the wall with the arc stopping at 64° is read. A door beside a glass panel is closed on both faces up to the panel, and the same gap with no door stays open.

## Update, 12 Dec 2026 (later): a construction line left on a wall layer

- One D08 sheet has a single line on the walls' layer running corner to corner across the whole sheet, about 310 m long. It cut seven rooms of one plan into pieces, unflagged. The plan's twin on the next sheet, without the line, was right.
- Now a wall line is dropped when all three of these hold:
  - it is long, a tenth of everything in view across or more;
  - it runs straight through six lines or more, past their ends;
  - no other line of a fiftieth of its length or more runs parallel to it.
- A wall's other face, or any wall in line with it, runs beside a real wall line. A curtain wall's glass line is crossed by its mullions, but its other face runs beside it.
- Results on 33 drawings: that D08 sheet's plan now matches its twin room for room (the sitting room 38.71, the hall 50.12, the kitchen 12.60, the baths 3.60 and 3.24 m²). One other drawing loses one line in four islands with no rooms. Nothing else changes.
- A test draws two rooms with a line across both. The line goes; a tilted wall with its other face stays; a line crossing a few walls stays.

## Update, 12 Dec 2026 (later): no room is narrower than 0.25 m on average

- D08 draws a double wall, 0.4 m thick, as two halves with a line down its middle. Scraps of text lying in the wall ("GF", "AN") named the halves, and the network of wall halves they joined was measured as rooms of 6–9 m², unflagged, on every copy of the plan.
- The narrowest a tagged space can be, on average (twice its area over its perimeter), goes from 0.15 to 0.25 m. For a square that is half a metre across. A tag in a narrower space names no room and is listed as not measured, as before.
- Such a space is still cut out of the rooms round it, as it was when it was read as a room. Otherwise a room filling over its partitions would take in that piece of wall now.
- Results on 33 drawings:
  - D08 and D23 (the same building): the wall halves are no longer rooms (12 copies). No other room changes.
  - D07 and D09: 27 "rooms" of 0.16–0.6 m² go, every one a door or window tag (D1, D2, MD2, WD1, WD2, W11) in a door's or window's reveal, and one window reveal 2.59 m² long and thin.
- A test draws a double wall with a scrap in one half: the rooms either side are 38 m² each and the scrap is not measured. A scrap in a partition leaves the room measured round the partition.

## Update, 12 Dec 2026 (later): a void is no room

- D22's upper floors have voids over the double-height lobby and the light wells, drawn with a dashed cross and written "OPEN TO BELOW". The name of the room below shows through them ("Lobby", "Skylight"). They were measured as rooms of 8–19 m², unflagged, and the light well's floor was counted on two floors.
- Now a space holding a tag line that says "OPEN TO BELOW", "VOID" (as a word) or "فراغ" is no room. Its tags are listed as not measured, and the space is listed with the spaces that have no tag, so it can still be added by hand. "SKY LIGHT" alone is not read as a void: in D22's basement the light well's floor is a real floor under that name.
- Results on 33 drawings: only D22's voids change (19.14, 15.00 and 8.46 m², on every copy). Their "Lobby" names are listed as not measured.
- A test draws a void beside a room, with the name of the room below in it: one room is measured, and both lines of the void's text are listed. "Avoid" is no void.

## Update, 12 Dec 2026 (night): ends lined up by chance

- D22's ground floor and basement, on every copy: a 5 m closing line ran from the face of a pier where a facade window ends straight to the corner of the lift box, across the open family, dining and kitchen floor. It split one open space in two (134.83 + 64.78 m², 113.39 + 63.29 m² on the basement), flagged but false. The pier's short piece of line lies inside the wall the window is in, so a line runs through at that end; at the lift's end nothing runs back (the lift's door opening starts there).
- The pairing of two gaps across a wall already refused a line running through at both ends (columns flush in opposite walls) or a line back at one end and on at the other (a room's two sides). It now also refuses a line running through at one end with nothing running back at the other, but only where the pieces beside the end that runs through don't run along each other on the two faces. Where they do, a wall or a column's edges carry on past that end on both faces, and the gap between a column flush in one wall and a column standing out of the opposite one is still closed (the 11 Dec note that columns standing out are closed between holds).
- Results on 33 drawings: only D22's 16 copies of the line go; the open floor is measured whole (199.61 and 176.68 m²). The critic's check found that the same rule without the faces' condition would also open a doorless passage between a wall's end and a column on D10 and change D03's party-wall columns.
- Tests: a window's pier lined up with a lift corner 5 m off is not closed; a column flush in one wall and one standing 0.15 out of the opposite wall are still closed between.

## Update, 12 Dec 2026 (night): a sheet's frame is no room

- D08 and D09 draw the sheet's frame on a layer of walls: one line all round, the plans standing in it side by side. Where a room next to a plan was never closed (D08: a store whose walls are on the door layer; D09: a yard whose car gate is left open), its tags fell in the frame, and the frame was measured as a room of 26,564 and 28,979 m², unflagged.
- Now a tagged space bounded by a lone line on three sides or all four (it reaches its line's outside within two line widths, so there is no wall's thickness), with no second face round that line a wall's thickness off, that holds two or more plans with rooms of their own, is the sheet. Its tags are listed as not measured (by the usual rule: room words, or every tag where the names layer holds only tags), and it is listed as a space, as an untagged frame already was.
- The second face matters: a hall whose wall is drawn as two closed lines, one per face, round two blocks of rooms is still a room.
- Results on 33 drawings: only those two frames change. D09's yard names are now listed as not measured; D08's store tags are not, as they are no room words ("STORFE", a number and fragments).
- A test draws two plans in a frame of one line with a tag in the frame (no room, tag listed), and the same in a hall walled by two closed lines 0.2 apart (a room).

## Update, 12 Dec 2026 (night): the air round a floor is no room

- D22 draws its first floor inside the plot's wall, and the pool on the ground floor is named in the air beside the house. That air was measured as a room of 312 m² on every copy, unflagged, and it hid the spaces with no door inside it (the void over the lobby, shafts) from the list of spaces.
- Now a tagged space that the floor's plan stands free in, covering at least half of it, that no door (a swing of a door's size hinged within a wall's thickness of its outline or the plan's) or doorway closed on both faces opens onto, and whose tags name no room (no room word, nor ROOF), is no room. Its tags are listed as not measured by the usual rule, and it as a space, so the spaces inside it are listed too.
- A yard has the house's doors and gates on it, and a roof is named as one, so both stay. Where the plan touches the line round it, the space between is open air (D22's roof sheet, the pool again, 289 m² ×3) or a lower roof (D07, named by a window's tag in the default names): the lines alone don't tell them apart, so the rule waits for a plan standing free. D22's roof sheet stays on the open list.
- Results on 33 drawings: only D22's first-floor copies change (4 × 312.33 m²). On its first floor the void, the shafts and two hatched areas are now listed as spaces.
- A test draws a floor of two rooms standing free in a plot's wall, the pool named beside it (no room); with a door onto the space (a room: a yard); named ROOF (a room).

## Update, 12 Dec 2026 (night): a doorway at a gap's end

- D04's ground-floor lift: its door's jamb returns, across the wall the door is in, stood level with a column's edges in the wall across the shaft. The two gaps were paired as a wall's two faces, and two closing lines cut the shaft to a strip of 0.8 m: Lift 1.28 m² instead of 3.20 (its four twins measure 3.20), unflagged.
- A pair is now refused where an end is a doorway: the wall the gap runs up to has an opening the band's width through both its faces there (nothing drawn into the band from either face, both faces running on away from it, nothing in line inside it), and at the other end a line runs through or there is a doorway too. The short pieces are then the opening's jambs, not a wall's ends.
- Both faces matter: a doorway in one face only (a partition drawn across a trimmed wall) is no opening through the wall, and stays closed. So do small enclosures whose mouth is in line with a door's jamb only (D09).
- Results on 33 drawings: only D04's lift changes in the rooms (3.20 m²). One of two twin lines across a small lobby's mouth beside it goes; the other still closes it (1.30 → 1.43 m², untagged).
- A test draws the shaft with its door's jambs level with a column's edges across it: no line across the shaft, and the door is closed.

## Update, 12 Dec 2026 (night): a balcony and a room in one space are a spot to check

- D22's first-floor electrical copies: the master bedroom's glazed wall to its balcony (window lines between piers, a slat screen on a layer of elevations) is not closed there, and bedroom, dressing room, living room and balcony are one space of 73.10 m², unflagged (×3). Closing such a gap from wall lines alone was weighed and refused: D04 has the same lines at an open corridor whose floor tiles run straight through.
- The spot is now listed with the openings to check, as a space holding two room numbers was: a room whose tags hold a name of a space open to the sky (balcony, terrace, roof; شرفة, بلكونة, تراس, سطح) and a room's name, at the line from the one to the other. "Two room numbers in one space" now reads "two rooms in one space" in the app and the command line, and DESIGN.md §5.2g says which.
- Results: D22's three copies are listed; no other view of D01–D09, D22 or D25–D30 gains one. A roof named twice, or a room alone, is nothing to check.

## Update, 13 Dec 2026: a line that only meets a gap's end runs across nothing

- D07 draws one floor twice. On one copy the dining room and the guests' wash room behind a 1 m doorway came out as one space of 78.34 m², unflagged; the other copy closed the doorway and listed it. The doorway stands between a wall and a pier, and past the pier is a 4 m opening. The pier counts as one of a row of posts (not a column standing alone) only while the opening beyond it is open, with no wall line running across it (12 Dec, the party walls). On the merged copy the pier's edge facing the opening was drawn 0.4 mm past the wall's face and a hair off square, so it met the face just inside the opening and read as a wall running across it; on the other copy it stopped 0.2 mm short.
- Now a line counts as running across a gap only where it crosses more than the line tolerance (`tol`, 5 mm) from both its ends: a post's own edge meets the gap's end and runs across nothing.
- Results on 33 drawings: D07's copy splits again (DINING 64.25 + GUESTS WASH 13.41 m², as its twin); D09's front yard closes its gates on the plot wall's inner face like its twin (232.36 → 231.32 m² on two copies, the gates' wall thickness out); nothing else in the rooms changes.
- A test draws a door beside a pier, the pier's edge facing an opening drawn 0.4 mm past the face and off square: the door is closed.

## Update, 13 Dec 2026: door jambs lined up across a corridor are no wall

- D09's flats: a corridor 1.2 m wide runs from the living room to three doors, a bedroom's at its end and a bath's and a roof's in its two walls. The bath's and the roof's east jambs stand level, a metre from the bedroom wall's face, and a metre is the thickest wall: the two gaps were paired as one wall's faces, and a closing line across the corridor cut a lobby of 1.5 m² out of the living room (flagged, 11 copies). A closet open off a bedroom's door alcove was cut off the same way, between the bedroom door's and the bath door's jambs (1.08 m², flagged, 9 copies).
- A pair is now refused where at both ends of the gap a line runs back, away from the face it pairs with, further than the piece beside that end is long, and nothing runs toward that face: the pieces are the edges of walls turning away (a door's jamb, the wall's thickness), the lines running back are those walls' faces, and no wall's end stands at the gap.
- The length matters: a short wall's own end turns off shorter than the wall runs. D04's lobby opens from the end of a stub 0.4 m long, its end 0.2 across, to the wall opposite, and that doorway is still closed and listed.
- Results on 33 drawings: only D09 changes; living rooms get their lobby back (+1.5 m², 11 copies) and bedrooms their closet (+1.08 m², 9 copies); the closing lines and their flags go.
- Tests draw the corridor with its three doors (no line across it, the bedroom's door closed) and the lobby's doorway from a stub (closed).

## Update, 13 Dec 2026: a wall's line left on layer 0

- D03's houses: a partition with a door between a wash room and a living room. The stub of partition between the wall's face and the door's jamb, 0.15 long, has both its faces drawn on layer "0", the default one, which bounds nothing; the wall's face is broken where the partition meets it. The two rooms joined through the stub: one space "Wash Living Area" of 19.53 m² (×2), unflagged.
- Now a single straight line on layer "0" is a wall's line when it is shorter than a door's narrowest leaf (0.5 m), both its ends lie on walls' line ends, and at least one of them is a wall's end nothing else meets: it completes a wall that stands open. A line between two corners already joined would only cut across them (a take-off's outline, drawn on "0" from corner to corner), and is left; so are a polyline's pieces. A line that short closes nothing anyone walks through, so nothing listed as an opening to check goes silent.
- The lines are read in `find`, where the unit is known; the plan keeps the candidates (`Plan::loose`).
- Results on 33 drawings: only D03's second plan changes. Wash 3.04 + Living Area 16.01 m² on both copies; the side passage beside them closes too and is listed as a space, with its three doorless openings (to a wash room, the men's sitting room, the dining room) as openings to check (6 more spots on the sheet). The short caps on "0" in D07's wall sections and D13 change nothing.
- Tests: the two rooms with the stub's faces on "0" (two rooms), faces stopping short (one), a line from corner to corner across a niche (the niche stays in the room); and which lines the plan keeps.

## Update, 13 Dec 2026: a door's jamb just past its swing

- D03's houses: a door on the walls' layer, its leaf drawn as a box, its block 2.4 cm short of the partition it hangs in. Where a door's leaf line is not on a layer of its own, the leaf is read from the jambs: the end of the swing with a jamb at it is where it shuts. The jamb was looked for only inside the swing's own square, and this one starts just outside it: the leaf went unread, its lines stayed as walls, and a hole of 0.70 m² was cut out of the living room (16.01 m², ×2).
- Now the jamb is looked for as far as the swing's radius and its slack (0.12 of the radius) reach; the leaf's own lines are still looked for within the square, as before.
- Results on 33 drawings: D03's living rooms 16.01 → 16.57 m² (×2). D01, D25 and D37's living rooms 16.57 → 16.42 m² (×4, ×2, ×2): the same door, read now, shuts at the living room's face, and the doorway's depth inside the wall is closed at both faces, as every other doorway is. Unread, it had been left in the living room. No room count changes; no spot is flagged or cleared.
- Test: a door on the walls' layer with its jamb 4 cm past the swing is read, and its leaf and swing leave the walls.

## Update, 13 Dec 2026: a door wider than its opening

- D03's houses: a kitchen door whose block (leaf 0.95 m) is wider than the opening its walls leave (0.75 m). Hinged at one jamb, it shuts 0.27 m past the other. Reading doors took the opening's two closing lines as this door's (each runs along the door, from side to side of it), but listing doubts asked the other way round, whether the door fits inside the closing line, and listed the opening as closed with no door drawn (×2).
- Now listing doubts also takes a door as the one drawn in an opening when the closing line runs along the door, as reading doors does, provided the door hangs in that opening: hinged on the closing line, within a frame's depth, or no space lying between the line and the hinge. A doorway inside a wall is too small to be a space; a corridor between a door and a doorless opening facing it is one, so a wide door across a corridor hides nothing.
- A reviewer's version took the hinge as hung in the opening when it lay between the closing line and a closing line on the wall's other face. But across a corridor narrower than the thickest wall, the door's own closing line stands where that other face would, and a doorless opening facing the door went unlisted (a test now).
- Results on 33 drawings: D03's second plan lists 12 spots, not 14; nothing else changes.
- Known gap, wider than before: a closing line that stops short of where a wider door shuts is taken as that door's. A leftover of 0.5 m or more beside it is tested alone and still listed; a smaller one is closed, or the rooms join and the door is listed as standing in one room.
- Tests: a door 1.3 m in an opening 1 m wide lists nothing; a wide door hides neither a doorless opening beside it in the same wall nor one facing it across a corridor 0.7 m wide.

## Update, 13 Dec 2026: a room number fallen beside its room

- D29 and its copy D33: the tag of a 2.30 m² room is written across the room's edge. Its name falls in the room, its number "17" in the 70 mm strip between the wall's closing line and the curtain wall beyond it. That strip is too narrow to be a space, so the number named nothing, and the room read "Room" with no number, "17" listed as not measured. D31 and D35: the same tag, but no line divides room 17 from room 16, so their one space read "16 Room" with nothing flagged.
- Now a room number outside every space joins the room its name is in, when the name is written beside it. Only a number with no leader (a leader's dot decides), with one name beside it (copies drawn on each other count once), beside no number of another text, written between two thirds and one and a half times as large as the name, and within one line of the room's edge. It does not join a room that already holds another number, or another name not part of the same tag: two rooms share that space. The number stays out, and the spot is flagged as two rooms in one space, from the number to the other number (or the other name).
- The pass runs after the rooms are divided, so lines drawn on an area layer keep it.
- Why not read the space the text's box overlaps, or the nearest space within one line: the first reads a scrap of text in half of a double wall into the room it barely overlaps; the second gives a tag in a wall's cavity to the room 35 mm away (both tests). Pairing with a name leaves both alone: the scrap is no number, and the cavity's tag has no name beside it.
- Results on 33 drawings: D29/D33 room "17 Room" 2.30 m², no tag left unmeasured; D31/D35 one more flag (rooms 16 and 17 in one space). Nothing else changes. The open numbers on D08/D23 each have two words beside them (floor code and name) and are left, as are door tags with no name beside them.
- Tests: the number in a strip under its room joins its name (drawn twice; also with area lines); not when written much smaller, nor when standing off a line past the wall; a room holding its own number and name keeps them and the spot is flagged.

## Update, 13 Dec 2026: header lines on a layer named Hatch, and a header come as one dash

- D23 and D08 (the same house): a 1.25 m doorway from a sinks niche to the sitting room, from a wall's end to the face of a partition, no door. Its header lines run along both faces of the wall's end, on a layer named just "Hatch", with the floor patterns. That layer was never read for headers, so the doorway stayed open and the niche was measured with the sitting room (38.71 m² on D08; 37.61 on D23), unflagged.
- Read as they came in, the header lines still fail: each covers two thirds of the way. The loader fits a dashed linetype's pattern a whole number of times, at least once, from where the line was drawn, and a pattern of a dash and a gap ends in a gap; a line shorter than one and a half patterns comes as one dash over two thirds of it. AutoCAD draws a line too short for its pattern whole. This is a fault in the loader (the library's own note says a dash lands on each end); it is worked round here, not fixed there.
- Now a layer whose own name is "Hatch" (whole name; "A-HATCH" and "Wall Hatch" hold hatching drawn as lines) is read for header lines only; its patterns bound nothing as before. And one dash alone, from one end of the way, over at least 0.6 of it, marks the whole way. Dashes joined, or one dash short of both ends, are lines drawn part way and must still cover three quarters. A reviewer's looser rule (any run touching an end, with no more left than the run) let in partial lines on D01, D03, D09 and D13 that close nothing today; the tighter one gives the same closing lines on all 33 drawings.
- And a wall's end is not taken where header lines also run between its two faces, along the way: a pattern's lines (planks laid along the walls), not a header's. No header closing line on the 33 drawings has one.
- Results on 33 drawings: D23 (×5) and D08 (×4): the sitting room 34.86 m², the niche its own space (3.60 m² on D08; on D23 still split by its counter's front on the walls' layer, 1.10 + 2.50, an open item), the doorway listed as an opening with no door; the other sinks niche loses its 0.22 m² doorway strip, closed now at both faces as every doorway is (3.46 → 3.24 m²). D22: the master suite and its balcony, one space of 73.10 m², are measured apart (55.44 + 13.88 m², ×3): the 2.1 m opening from the dressing room to the balcony has dashed headers on both faces, and is listed as an opening with no door; the walls between them, counted as floor when both sides were one space, are walls again. Their "balcony and room in one space" flags go.
- Tests: "Hatch" in a layer's own name, whole; one fitted dash marks the doorway; under 0.6, two thirds touching neither end, or two dashes joined do not; a third line between the faces does not.

## Update, 13 Dec 2026: a nib shorter than it is thick still ends a doorway

- A review of the corridor-jambs rule above found two cases it wrongly refused. A nib standing out from a floor's edge less than it is thick (0.15 out, 0.2 thick): its end cap runs back further than its face is long, so the doorway from its end was no longer closed, and two spaces joined. And a longer stub whose face is drawn in two with a 2 cm drafting break near its end: only the piece beside the gap was measured.
- Now the face beside each end is measured through drafting breaks (no wider than `join`), and the ends are taken as walls turning away only where nothing runs toward the paired face where that face starts either. A nib's face starts at its wall's face, which runs on toward the face it pairs with; a corridor wall's jamb ends at its wall's other face, which runs back.
- Results on 33 drawings: no change (D09's lobby and closet stay whole).
- Tests: the stub test now also closes the doorway from nibs 0.15 and 0.1 long, and from the stub with a broken face, with the floor's edge and without it.

## Update, 13 Dec 2026: the layer-0 lines' lookup

- The review of the layer-0 rule above found its lookup of the walls built in cells half a metre across. A line covering more than 4096 cells is left out of such a lookup (a border), and at that size that is a wall's face 45 m long drawn at 45° (60 m at 30°): next to it, a corner already joined looked free, and a take-off's line across a niche's mouth would have been read as a wall. And on a millimetre drawing tried as metres (as the unit is guessed), the half-metre cells are half a millimetre: an index of the whole floor many times larger than the openings' own.
- Now the walls are looked up in cells as wide as the widest opening, as the openings' search does: no finer index is built, and no line it holds is left out.
- Results on 33 drawings: no change.
- Test: the niche case turned 45°, the wall's face beside the niche 60 m long: the niche stays in the room.

## Update, 13 Dec 2026: a wall facing the open leaf is no jamb

- The review of the jamb search above found it looked for jambs at both ends of the swing as far out, and so also at the leaf's own end: a wall facing the open leaf a little past it (a door of 0.9 m opening into a space 0.91 to 1.0 m deep) counted as a jamb there, and the leaf went unread, which the change was made to stop.
- Now lines found only by the wider search (outside the swing's own square) count for the end where the door shuts, never against the leaf's end. Inside the square, as before.
- Results on 33 drawings: no change.
- Test: the door with its jamb just past the swing, and a wall facing its open leaf 5 cm past it: read.

## Update, 13 Dec 2026: a tag over several lines, and a door's tag beside a name

- The review of the room-number pass above found two wrong results. A name over three lines with the number under the last: the first line is not beside the last, so it was read as another room's name, the number stayed out, and the room was flagged as holding two rooms. And a door's or window's tag ("D3") written in a wall beside the name of a room with no number became that room's number: it is a room number to the reading, and written about as large.
- Now the tag is the name's line and every line of the room reached from it line by line, as a name over several lines is written (as names are read elsewhere); only lines outside it are another room's. And a number led by letters joins only where a room of the plan is numbered with the same letters. Numbers of digits only, as D29's, join as before.
- Results on 33 drawings: no change.
- Tests: a name over three lines with the number under it joins; a door's tag beside a nameless WC stays out, and joins where another room is numbered with its letters.

## Update, 13 Dec 2026: a point inside a plan is not in the frame round it

- The review of the wide-door rule above found its test "no space between the closing line and the hinge" never passes where the plan stands in a sheet's frame or a plot's yard drawn on a wall layer. Such a frame is an untagged space, and the lookup of spaces tested an untagged space against its outer ring only: every point inside the plan's walls was "in" the frame. A wide door's face further than a frame's depth from its hinge stayed listed as closed with no door. The same lookup tells what lies either side of every closing line; inside a wall, it named the frame.
- Now the lookup leaves out what stands in an untagged space and is measured apart (a plan with its walls, as the space's floor already leaves it out), as it leaves out a room's holes.
- Results on 33 drawings: no change.
- Test: two rooms either side of a wall 0.35 thick, a door 1.3 wide in its 1 m opening hinged by one face, the plan in a sheet's frame: nothing listed.

## Update, 17 Dec 2026: gaps either side of a wall are no opening through it

- D03: a wash room's side wall, 0.2 thick, has a nib standing out 0.1 m from it beside the wash room's door, and the wall below it stands out 0.1 m on the living room's side. The gap in the nib's face (1.8 m, from the nib to the wall below) was paired with the gap in the face of the wall's end on the other side, 0.4 m off, as an opening through one wall, and closed: a false 1.8 m line cut a 0.1 m strip off the wash room (2.63 m² on both copies, unflagged).
- Now two gaps are not paired where a wall's face runs between them, drawn as one line along both and on past them further than the thickest wall: the gaps lead into that wall from either side. Glass in a window runs jamb to jamb; drawn in line with a line of its wall, it is still a line of its own, and the window stays an opening (D01: a living room's window, whose glass meets the wall's finish line at the jambs). Only the lines between the two faces are read, so a drawing packed with lines costs no more.
- Results on 33 drawings: D03's wash rooms 2.63 → 2.81 m². The same rule takes off two more false lines of one kind: columns standing 5 cm proud of a double wall's faces were read as the ends of an opening, the line from column to column cut that strip off the rooms either side (D03: two mirrored rooms 23.72 → 24.00 m²; D09: a room 5.30 → 5.40 m²). No other room changes.
- Tests: the wash room's wall, and the same drawn mirrored; a window with glass jamb to jamb or 5 cm into the jambs, walls beyond both faces; glass drawn in line with the wall's middle line; a line between that runs past one end of the opening and stops part way along it.

## Update, 17 Dec 2026: a name moved to its number stays there when rooms are divided

- The rule that reads a tag whole (12 Dec) moved a name written just across a line from its number, above a niche's mouth, into the number's room while spaces were found: before rooms are divided by area lines, or by the engineer's lines and outlines. Dividing reads every room's tags again by where they stand, so the name went back to the room it stands in. In the app, as soon as the engineer drew any line or outline in view, the niches' names this rule had fixed went back to the hall.
- Now the move is made on the rooms as found and divided, as the room-number pass is, on the same conditions: the only number beside the name; the name in a room numbered without it, or in no space at all (not in a space listed unnamed, such as a void); the number's room with no name of its own. A void's name never moves.
- Results on 33 drawings: no change (no sample has a name moved and lines that divide its rooms).
- Tests: the niche's name stays with its number when the rooms are divided by an area line, an engineer's line or an outline away from them; it does not move out of a room it alone names, out of a void, nor where a second number is beside it; out of no space it moves, and is no longer listed as not measured.

## Update, 17 Dec 2026: what stands in a space stays out of it when rooms are divided

- The review of the branch found the rule of 12 Dec (what stands in an untagged space and holds rooms of its own is not its floor) held only while spaces were found. Dividing rooms by area lines, or by the engineer's lines and outlines, rebuilt each untagged space from its outline alone, so a block of rooms standing in it was counted in its area again: a hall of 80 m² with a store of 9 m² in it read 71 m², then 80 m² as soon as any line was drawn in view. That total goes into the bill's note on spaces with no number or name.
- Now each untagged space keeps what stands in it (`Space::islands`), and dividing takes it out again, as finding does. The same rings tell where a point is: a name in no space inside a plan that stands in a sheet's frame or a plot's yard is not in that yard, so it still moves to its number across a line (17 Dec).
- Results on 33 drawings: no change to rooms, names or untagged spaces (no sample divides a space with rooms standing in it).
- Tests: the hall and its store with an area line or an engineer's line drawn away from both, 71 m²; the niche's name in its back wall, the plan in a frame, with and without a line that divides.

## Update, 17 Dec 2026: spots to check are listed wherever they are

The review of the branch found three ways a spot the app is unsure of went unlisted (each found by reading the code; no sample has one):

- **A line along an open door's leaf.** A line drawn right along the leaf counts as drawn on either side of it, but the check took the room on one side only, so the same door was listed with the line on its right and not with it on its left: mirrored twins could disagree.
- **Doors side by side.** Open doors were made one spot when their hinges were within two and a half leaves of each other, meant for the two leaves of one door; two cubicle doors 1 m apart, or two doors facing across a corridor, gave one spot. Now two leaves are one spot only when they shut on each other, in line, as the door rule pairs them (`shut_on_each_other`), or when a door is drawn twice.
- **Two floors in one view.** A number fallen beside a room holding another number was flagged once per number text in the whole view, so the second floor's copy of the same spot went unflagged. Now it is once per room and number.
- Results on 33 drawings: no change to rooms, names or the counts of spots to check.
