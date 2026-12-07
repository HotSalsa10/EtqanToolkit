# 0004: Drawing TrueType text, Arabic included

Status: accepted, 6 Dec 2026 (M0). Closes the TrueType gap in ADR-0003.

## What we found

- **Most text is TrueType** (ADR-0003): Arial, Arial Narrow and Segoe UI for Latin; Arabic in Arial, Sakkal Majalla, Andalus, Arabic Typesetting and Tahoma.
- **acadrust 0.6.9 doesn't draw TrueType text.** For each line it reports where it goes (anchor, height, axes, alignment, width factor, oblique, mirroring) and the font's file path. It leaves drawing to the app. Until now we drew those lines in acadrust's stroke font: Latin as thin strokes, Arabic not at all.
- **acadrust finds a TrueType font only by file name** in folders it is given (`<name>` or `<name>.ttf`). A style that names only a family ("Sakkal Majalla") or an .otf/.ttc file is never found. acadrust's main branch accepts font bytes instead (issue #774, closed 30 Nov), but no release has it yet.
- **AutoCAD stores Arabic in multi-line text as `\U+0628` codes**, one per letter. acadrust then reports each letter as its own line, so letters can't join and run left to right.
- **What AutoCAD does,** from the office's own AutoCAD print of D01's ground floor (PDF, 1:100):
  - Arabic is joined (presentation forms in the PDF) and reads right to left.
  - Every line is laid out left to right, with Arabic words turned round inside it. An Arabic label with a leading space prints one space-width in from its insertion point, and one with a trailing space prints right at it. A line that starts right to left would do the opposite.
  - Text height is the height of a capital letter, as ezdxf measures it: "WN-09" in Arial at 300 units prints 37.3 pt wide; Arial's widths at that size give 37.0 pt, within 1%.
  - Top-left multi-line text starts at its insertion point; the room labels G-1, G-4 and G-7 land where the print has them.

## Decision

- **We find TrueType fonts ourselves** (`crates/drawing/src/faces.rs`, fontdb). We look in the chosen font folders first, then the fonts installed on the PC. A style's file name is matched in any letter case, without its folder; then its family name ("@" is dropped: Windows' name for vertical writing).
- **A font that isn't found gets a stand-in, and the report names both:** "TrueType font arial.ttf not found: 6,481 texts drawn in Liberation Sans". The stand-in is Arial if present, else a font with Arial's widths (Liberation Sans, Arimo), else Helvetica, Noto Sans, DejaVu Sans or the system's sans-serif.
- **Letters a font lacks come from another font,** as Windows does: Arial, Tahoma, Segoe UI, Arial Unicode MS, then Noto Sans Arabic, Noto Naskh Arabic, Liberation Sans, DejaVu Sans and Noto Sans for Linux.
- **We set each line ourselves** (`crates/drawing/src/text.rs`):
  - Order: Unicode bidi (unicode-bidi) with a left-to-right base, as AutoCAD prints.
  - Joining and positions: HarfBuzz's rules (harfrust), one shaping per font piece, with the letters around it as context so a word split between fonts still joins.
  - Outlines: skrifa, in em units, kept once per glyph and shared by every text (37–131 shapes per drawing).
  - These four libraries are the versions GPUI already builds: no new packages, all MIT or Apache-2.0.
- **Size and place follow AutoCAD as ezdxf measures it.** The height is the font's declared capital height (else the top of "H"). Center and right shift by the width. Top and middle use the capital height, bottom the descender, and "middle" (4) sits between them. Width factor, oblique, backward, upside down and rotation come from acadrust's axes. The codes %%c (Ø), %%d (°), %%p (±), %%% (%) and %%nnn are replaced; %%u, %%o and %%k are dropped.
- **We decode `\U+XXXX` before acadrust lays out the text,** in multi-line text, single-line text and block attributes, so each line arrives whole.
- **Texts are a third kind of item,** drawn after fills and strokes: each keeps one transform (em → drawing) and its list of glyphs, and the viewport fills the outlines.
- **acadrust gets a folder of its own for TrueType.** For each font we chose, we put a link named as the style asks ("Sakkal Majalla.ttf") in a temporary folder. acadrust gets only that folder, so every TrueType line arrives with a path we know, and the folder is deleted after compiling. Once a release has issue #774's font bytes, we pass the chosen fonts directly and drop the folder.

## Evidence

- **D01–D13:** about 54,500 TrueType lines are now drawn as glyphs (373,500 glyphs). No line was left without a font.
  - Open time is unchanged (±50 ms), except D01, which is faster: 4.3 s → 3.0 s, since acadrust no longer draws those lines in strokes.
  - Peak memory: D01 2.38 → 2.43 GB; D03 654 → 507 MB.
- **D01 against AutoCAD's print:** the Arabic room names read as in the print, word for word. "2", "-" and "سلم" at G-5 are three texts, and they sit in the print's order.
- **Tests** use two OFL subsets in `crates/drawing/tests/fonts` (Noto Sans and Noto Sans Arabic, 45 KB). They cover:
  - joining and right-to-left order;
  - numbers and Latin beside Arabic, and spaces around it;
  - letters from a fallback font;
  - capital height and every alignment, width factor, backward, upside down, rotation and oblique;
  - the %% codes and `\U+` codes;
  - finding fonts by file, family, letter case and "@".
- **An end-to-end test** writes a DWG with Arabic stored as `\U+` codes and a missing font, then checks that the Arabic is one line of three joined letters, the missing font is named with its stand-in, and the temporary folder is gone. Mutation checks (turn each rule round) fail the tests.

## Known gaps

- **Fonts missing on this PC change widths.** On the Linux test laptop, Arabic comes from Noto Sans Arabic, about 16% wider than Arial's Arabic. Labels the drafter fitted tightly can then overlap: in D01, one Arabic room name runs into a separate number beside it. With Arial installed (the office PCs), widths should match the print. To check on an office PC.
- **Multi-line text:** line wrapping inside the box is acadrust's and isn't checked against AutoCAD. Inline font changes, bold and italic (`\f…;`) use the style's font.
- **Fit and aligned text** (alignments 3 and 5) is placed from its end point at its natural width, not stretched between its two points.
- **Not drawn:** vertical text, underline and overline (%%u, %%o), and fonts over 64 MiB.

## Update, 7 Dec 2026 (M1): multi-line text keeps its layer

- **Found:** acadrust 0.6.9 draws multi-line text one line at a time and drops the text's handle, so every line sat on layer 0 and belonged to no entity. Switching its layer off didn't hide it, and room tags (ADR-0005) couldn't be told from other text. acadrust's main branch keeps the handle; no release has it yet.
- **Decision:** each line is given back to the multi-line text that contains its words (`crates/drawing/src/owners.rs`). When several texts contain them, the nearest one wins; outside blocks, texts outside blocks are preferred. Drop this once a release keeps the handle.
- **Evidence:** D01's room tags now load on their area layer, which is what lets rooms be named. An end-to-end test writes two multi-line texts with the same words on two layers and checks each line lands on its own text's layer. Ignoring the owners, or choosing the farthest text, fails it.
