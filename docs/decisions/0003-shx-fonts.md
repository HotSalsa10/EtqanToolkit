# 0003: Finding and drawing SHX fonts

Status: accepted, 6 Dec 2026 (M0). Corrects the "Fonts" gap in ADR-0001 and implements the font part of docs/DESIGN.md §10 ("Partial").

## What we found

ADR-0001 said all text in the office drawings is SHX. It isn't. Counted over D01–D13, by each text style's font:

- **TrueType: about 51,000 texts** (Arial, Arial Narrow, Segoe UI; Arabic in Sakkal Majalla, Andalus, Arabic Typesetting, Tahoma).
- **SHX: about 14,400 texts** whose font wasn't on the test laptop. Most are Arabic fonts (xarab, xarb, x-arab1, arabic4, JADID); the rest are Latin (romans, romanc, iso, txt).

acadrust 0.6.9 had three problems with these fonts:

1. **It said nothing.** A text whose font can't be loaded is drawn in acadrust's own stroke font without a report. Only styles marked "shape file" produce a "font … was not found" message. Our missing-fonts list was empty for 12 of 13 drawings.
2. **It can't read AutoCAD's classic SHX layout** (first, last and count, then an index, then the shapes). It reads the first number as the count; xarab.shx starts with 0, so the font was rejected and the stand-in used, even with the right folder.
3. **It draws shapes only in part.** The arc codes 11, 12 and 13 are skipped without their argument bytes, which then run as commands. The octant arc (10) swaps its start and span and never turns clockwise. The 16 vector directions are drawn on a circle instead of AutoCAD's square ((1, 0.5), not 22.5°). After a sub-shape (7) the pen doesn't move on. xarab.shx uses codes 12 and 13 in almost every glyph; romans.shx relies on code 10.

## Decision

- **We find fonts ourselves** (`crates/drawing/src/fonts.rs`). For each text style naming an SHX file, we look it up in the font folders and their subfolders, three levels down, ignoring letter case as Windows does. The first folder that has it wins. Styles naming a .ttf, .otf or .pfb file count as TrueType.
- **We draw each glyph ourselves** (`crates/drawing/src/shx.rs`). We read both layouts (classic and Unicode, whose sub-shape numbers are two bytes). Each glyph is drawn following AutoCAD's shape specification, with ezdxf's reader (MIT) as the reference for arcs and the direction byte (sign and magnitude). It is written back as plain straight moves on a grid of about 1,000 steps per capital height: codes 1, 2, 3 and 9, which acadrust draws correctly. Positions are rounded from exact values, so errors don't add up. The result goes to acadrust as `CompileOptions::font_files`.
- **Folders are never given to acadrust.** It would also find the TrueType files, and since we don't draw TrueType text yet, that text would disappear.
- **Big fonts are not read** (neither acadrust nor ezdxf reads them). A style that needs one is listed as "can't be read".
- **The report** lists each missing SHX font with the number of texts drawn in a stand-in font, most first, and counts TrueType texts separately.

## Evidence

- xarab.shx (from the office's own project folders) on D07:
  - Before: 1,974 texts drew as Latin letters ("Hgl2hpm HBvQ") or not at all, since characters the stand-in lacks show as blanks.
  - With the font handed to acadrust as it is: no change.
  - With only the layout rewritten: glyphs broke into fragments.
  - With the glyphs redrawn: the area table reads "جدول المساحات", and dimensions show Arabic-Indic digits (٣,٥٠), as AutoCAD shows them with this font.
- Unit tests cover each code, both arc directions, a shallow bulge, AutoCAD's own fractional-arc example, sub-shapes, the stack and vertical-only commands, and reading back what we write. Mutation checks (flip each rule) fail them. With `ETK_FONT_DIRS` set, the sample test checks that every missing font present in those folders is found and read.

## Known gaps

- **TrueType text** (about 78% of all text) is still drawn in the stand-in font, and its Arabic doesn't show at all. Next item: draw TrueType glyphs, with Arabic shaping and right-to-left order.
- **"%%%"** (AutoCAD's code for one "%") shows as three per-cent signs in single-line text; acadrust handles these codes only in multi-line text.
- **Upstream:** the three acadrust problems above are worth reporting, with these fonts' structure as examples.
