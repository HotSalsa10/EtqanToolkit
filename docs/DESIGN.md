# Design spec

Status: binding, v1, reviewed 6 Dec 2026. Applies to every UI change in this repo, by people and AI agents.
Sources: four private research notes on desktop usability, CAD take-off UX, visual design and anti-slop craft (kept outside the repo), gpui-kit's design guide (`gpui-kit-design-guides`) and [ADR-0001](decisions/0001-dwg-reading-and-rendering.md).

## 1. How to use this file

- Read it before any UI change; finish with the review checklist (§12) and keep its screenshots with the change (commit message or review note). A rule changes only by editing this file in the same PR, with the reason. Code that disagrees with it is a bug.
- AI agents also load gpui-kit's design guide. Before writing code, state the primary task, state owner, component composition and keyboard path. Never infer a GPUI API from React/shadcn examples. [gpui-kit]
- When sources conflict, the higher level wins:
  1. Platform and AutoCAD conventions users rely on (muscle memory), and correctness: accessibility floor, data safety, honest numbers.
  2. gpui-kit's design guide.
  3. General craft: NN/g, Zed, Fluent/Win32 display guidance, anti-slop catalogues.
  4. Taste.
- Tags: [source] ends each rule. [research inference] = an inference already in the notes; [proposal] = a decision first made here; [computed] = calculated from the notes' values. "(test)" = check in a real window before relying on it. "to verify" = a fact our research does not contain. Pixel values are rendered sizes at interface size 14 and 100% Windows scaling; code uses tokens and rem helpers, not these literals (§4.3).

## 2. Product principles

1. **The drawing is the hero.** The canvas gets all spare space; chrome stays neutral so layer colours and room fills carry the colour. Distinctiveness is spent once, on the plan↔quantities link (M1). [gpui-kit; Impeccable; research inference]
2. **AutoCAD muscle memory wins.** Mouse, selection, layer and Esc behaviour match AutoCAD; a reversed gesture is wrong on every use. [Autodesk; NN/g Jakob's law]
3. **Every number traces to geometry.** Any quantity can show its source on the plan; any room on the plan finds its row. [Bluebeam; Excel trace; research inference]
4. **Automation proposes, the engineer confirms.** Detected results are suggestions until confirmed; unclear cases are flagged, never guessed. [HAX G2, G9, G10; OpenTakeoff]
5. **Never lose work; never touch the DWG.** Source drawings are read-only; our own state saves continuously and survives a crash. [PlanSwift reviews; VS Code; Zed]
6. **Instant, honest feedback.** Every input reacts within 100 ms; pan and zoom never wait for rendering; progress never lies. [NN/g; Zed; MS Win32]
7. **Say what is missing.** Missing fonts, xrefs, images, stand-in hatches and unreadable text are listed, never silently substituted. [ADR-0001; Autodesk]

## 3. Anti-slop rules

| Don't | Do instead | Source |
|---|---|---|
| Ship gpui-kit's default theme (shadcn look: neutral-950 background, white "primary" button, Tailwind palette, 16 px text) | Own theme JSON with every key set from §4.2; no Tailwind colour names | [research inference; gpui-kit] |
| "Engineering costume": near-black with one acid-green or amber accent, monospace labels, blueprint grid behind panels, terminal or instrument chrome | Neutral blue-grey chrome taken from the AutoCAD canvas; a grid only on the canvas, and only if it is real | [Anthropic; Impeccable] |
| Second-order tells: tracked ALL-CAPS headers, "A · B · C" meta strings, "WORD — fragment" labels, 01/02/03 numbering, "→" on buttons, one coloured word in a heading | Sentence case, plain labels, separate status segments | [Anthropic; Hallmark] |
| Home dashboard, stat tiles, big-number cards, sparklines, progress rings | Open on the work (empty state or last drawing); counts as plain text in the status bar or panel headers | [Anthropic; Impeccable; OpenAI] |
| Gradients (gpui-kit tokens accept them), glow, glass, blur, orbs, purple or indigo | Flat token colours | [Anthropic; OpenAI; Hallmark] |
| Identical rounded cards, cards in cards, a shadow on every panel, a coloured side bar marking selection | Flush docked regions, background steps, one hairline per seam; selection on the item's own surface | [gpui-kit; Impeccable] |
| Emoji, Unicode glyphs or mixed sets as icons; sparkles, "AI", magic-wand or robot icons | Lucide only (§4.4); name the function: "Detect rooms", "Suggested" | [gpui-kit; NN/g sparkles] |
| Chirpy, vague or prompt-leaking copy ("Seamless", "Let's get started", "Oops!", text describing the UI); invented, demo or lorem numbers | §9; real office drawings and real quantities with units | [f42gh; HN tells; OpenAI; Hallmark] |
| Fade-up panels, count-up numbers, hover lift, animated pan or zoom | No motion on frequent or keyboard actions; 150–250 ms elsewhere; honour reduced motion | [Emil; Impeccable; gpui-kit] |
| "Generic quiet": grey on grey, one weight, nothing decided | Colour where it does work: drawing data, room types, selection, status | [Impeccable] |

Web advice that does **not** apply here:

| Web advice | Here | Why |
|---|---|---|
| "Avoid Inter/system fonts; pick a distinctive face" | Platform UI font, one family | A branding rule; product UI follows the platform [MS Fluent; gpui-kit] |
| "One orchestrated page-load animation" | None; the app opens into the task | [Impeccable operate] |
| "Start with lots of whitespace" | Density by task; compact tables | [gpui-kit; MS compact sizing] |
| "Lucide is worn; avoid it" | Lucide, used consistently | gpui-kit ships it; one family matters more [research inference] |
| "Card radius 12–16 px", "Title Case buttons" | 4 / 8 / 0 px radii; sentence case | [MS Fluent; OpenAI] |
| "Limit dark slate/blue-grey palettes" (OpenAI) | Kept | The canvas colour is AutoCAD's default, a convention, not a mood [Autodesk] |

## 4. Visual system

### 4.1 Typography

**UI font: the platform font.** Windows: Segoe UI Variable, falling back to Segoe UI (also Windows' Arabic UI font). Linux dev builds bundle Selawik, which Microsoft publishes as metric-compatible with Segoe UI, so dev screenshots keep Windows line breaks and truncation. [MS Fluent; gpui-kit]
- Not Inter: JetBrains, Blender and Linear bundle it so every OS renders alike, but our users are on Windows only, and both higher-ranked sources (Microsoft, gpui-kit) say platform font. Inter is also generic-SaaS default type, and Blender saw small-size blur. [research]
- Plan B, if Segoe UI Variable fails its tests: bundle Inter 4.x (OFL) with `tnum`.
- Conflict: the research report preferred bundling Inter (or IBM Plex Sans) for identical rendering everywhere. Decision: platform font, because our users are Windows-only and both higher-ranked sources say so; Inter gets a side-by-side test in a real window (§13 q8). [decision]
- Tests (test): `tnum` with Segoe UI Variable in GPUI (type 0000 over 1111); 12 and 14 px at 100% and 150%; optical sizing; what `.SystemUIFont` resolves to; GPUI font fallback for Arabic; Selawik's licence and `tnum`.
- Monospace: gpui-kit's platform resolver (Cascadia Mono on Windows), 13/20, only for entity handles, DXF codes and typed command input; never labels, headers or numbers. [gpui-kit; Impeccable]

**Base size: 14 px.** Set `Theme.font_size` = 14, so rem = 14 (gpui-kit default 16). It matches the Windows body ramp and gpui-kit's 12/14/16 steps. JetBrains uses 13 with Inter, but at rem 13 the smaller text steps of compact components would likely fall under 12 px (test). Setting "Interface size": 14 (default) or 16; everything scales with rem. [MS Fluent; gpui-kit; JetBrains]

| Style | Size/line | Weight | Use |
|---|---|---|---|
| caption | 12/16 | 400 | status bar, column headers, tooltips, shortcut hints, secondary metadata |
| body | 14/20 | 400 | default: menus, inputs, buttons, table cells, layer names |
| body-strong | 14/20 | 600 | panel titles, totals row |
| title | 20/28 | 600 | dialog titles, empty-state heading |
| mono | 13/20 | 400 | handles, DXF codes, command input |

- Nothing under 12 px. Semibold only at 14 px or more. No bold (700), italic, light weights or letter-spacing. Every size is relative to rem; never hard-code one. [MS Fluent; OpenAI; JetBrains]
- `tnum` on every number that changes or is compared: table numbers, totals, coordinates, zoom, counts, progress, number inputs. [gpui-kit; Butterick]

### 4.2 Colour

One neutral ramp per theme, tinted to the AutoCAD canvas hue (about 255°, very low chroma). Hex values are computed proposals from the visual-design note; tune them on real drawings. [research inference] (test)

| Role | Dark | Light | Note |
|---|---|---|---|
| frame: title bar, status bar, gutters | #14171C | #E7EAED | |
| panel: docks | #1B1E23 | #F4F7FB | |
| raised: table header, inputs, tool strip | #22262B | #EDF0F4 | |
| popover and menu surface | #292D32 | #F9FCFF | plus border and shadow (§4.3); light value is a proposal |
| hover | #292D32 | #E7EAED | equals the popover surface, so the current item in menus, the palette and lists uses the row selection fill (gpui-kit `accent`) |
| pressed, neutral selected | #30343A | #DFE1E5 | |
| border-subtle: separators, row lines | #353A3F | #D6D9DD | |
| border: panel edges, controls | #44484E | #C6C9CD | |
| border-strong: inputs, focusable outlines | #696E74 | #82878C | ≥3:1 |
| icon-muted, disabled | #7C8187 | #909296 | |
| placeholder | #8E9399 | #5A5E63 | light #73787D fails 4.5:1 |
| text-secondary | #B5B8BB | #5A5E63 | |
| text-primary | #E7EAED | #1C2024 | |

**Accent: one blue**, only for selection, focus, the default commit button and active tools: AutoCAD's window selection is blue, and the room palette has no medium blue. Never decoration, headings or room colours. Status colours never decorate either: always with an icon or text, backgrounds at 12–16% alpha of the same hue, and most badges stay neutral. [Autodesk; Tol; Impeccable; gpui-kit]

| Accent and status | Dark | Light | Rule |
|---|---|---|---|
| accent text, icon, focus ring (2 px) | #5FA7FF | #1F68BC | |
| accent fill (primary button, white text) | #2171CC | #1570D1 | |
| row selection fill | #213957 | #D0E1F4 | gpui-kit `accent`, with `list.active_highlight` off: its default caps the list fill at 20% opacity, which leaves selection nearly invisible |
| success | #5BBD74 | #0A7E3A | |
| warning | #F2AF48 | #A96B00 | light: icons and fills only; text in text-primary |
| danger | #FD736D | #B63132 | |
| info | #43B4D4 | #007694 | rare; most notices stay neutral |

**Default: dark UI with the AutoCAD dark canvas.** The engineers look at AutoCAD's dark model space all day, and chrome tinted to the canvas recedes. This follows the use scene, not the category (Impeccable); confirm it with the engineers (§13). The light theme ships too. UI theme and canvas background are separate settings: dark UI pairs with the dark canvas, light UI with white, until the user changes either. [Autodesk; research inference; proposal]

Canvas tokens live in an app-level canvas theme in the same JSON; gpui-kit's ThemeColor has no canvas roles. [research inference]

| Token | Value | Source |
|---|---|---|
| background | #212830 (AutoCAD's 33,40,48); options black and white. Some Autodesk pages call black the default | [Autodesk] |
| ACI 7 | white on dark and black canvases, black on white; the same rule for room labels and our text overlays | [Autodesk] |
| other ACI and true colours | drawn exactly as stored, never themed; ACI 8/9 RGB values to verify | [research inference] |
| selection | entity keeps its colour, +1 px; 1 px keyline #000000 at 80% (white canvas: #FFFFFF at 90%); 3 px glow #5FA7FF at 60–70% (white canvas: #1F68BC) | [computed; Autodesk glow] (test) |
| pre-selection (hover) | +1 px and a 2 px accent glow at 35–40% | [research inference] (test) |
| window box (drag left→right) | blue, solid 1 px edge, light fill | [Autodesk] |
| crossing box (drag right→left) | green, dashed 1 px edge, light fill; own token, starts at #5BBD74 | [Autodesk; proposal] |

- No single highlight colour reaches even 1.5:1 against all of ACI 1–9 and the canvas, so selection is always two-tone. The dark keyline + #5FA7FF glow pair keeps at least one tone at 3.46:1 or more against every ACI 1–9 colour and the canvas (worst case: pure-blue layers, where the glow carries it). That passes the 3:1 floor for graphics; a pure black/white pair would reach 5.25:1 but loses the AutoCAD-blue cue. Figures are at full opacity; recheck at the real glow alpha [computed; WCAG 1.4.11] (test). GPUI draws overlays over the CPU tiles [ADR-0001]; if its paths cannot blur, draw the glow as a wider translucent stroke, and check the cost on large selections (test).

**Room palette (M1): Paul Tol Muted.** It is colour-blind safe and has no medium blue or clear red, so selection and errors keep theirs: #CC6677 #332288 #DDCC77 #117733 #88CCEE #882255 #44AA99 #999933 #AA4499; unassigned #DDDDDD. [Tol]
- Fill at 35% alpha. Outline 1.5 px in the type colour, shifted in lightness until it reaches 3:1 against the canvas: as stored, 4 colours fail on #212830 (#332288 1.2:1, #882255 1.7, #117733 2.6, #AA4499 2.8) and 4 fail on white (#DDCC77, #88CCEE, #44AA99, #DDDDDD). [computed; WCAG 1.4.11; proposal] (test)
- Every room is labelled: name, then area on a second line, in the ACI 7 colour with a 2 px halo in the canvas colour (5.7:1 or more on dark fills, 10:1 or more on white). [computed; Okabe–Ito: label on the graphic]
- More than 9 types reuse colours with a hatch; colour alone fails past about 9 [Tol]. Room colours appear in chrome only as the swatch beside a type name; status colours never fill rooms; gpui-kit's `chart_1..5` are unused. Run a colour-vision simulation on every palette change. [research inference]

**Revision diff (later):** AutoCAD DWG Compare colours: green = only in the newer drawing, red = only in the older, grey = unchanged. Always add + / − / Δ text, a line-style difference and a legend, and let users change the colours. This keeps AutoCAD familiarity while the extra cues serve the 1 in 12 men with red–green colour blindness. Autodesk's 2019 help reverses the colours: check the office's AutoCAD version. [Autodesk; WCAG 1.4.1; NEI]

### 4.3 Space, shape, depth, density, icons

- Spacing: gpui-kit tokens chosen by relationship, never literals (nominal px): `xxs` 2 optical correction; `xs` 4 parts of one control; `sm` 8 related controls, dialog buttons; `md` 12 one content group; `lg` 16 groups in a section, panel padding; `xl` 24 sections in an inspector or dialog; `xxl` 32 region boundaries, empty-state space. Pair < group < section; equal relationships use the same token. [gpui-kit]
- No 6 px half-step (a research proposal): gpui-kit only supports a custom spacing scale if the app owns the whole snapshot. [gpui-kit]
- No `px(...)` in layout code except audited cases: 1-device-pixel hairlines, the 32 px title bar, canvas geometry, hit tolerance, tile bitmaps. [gpui-kit]
- Radius: 0 for docked panel edges, the canvas, bars, touching parts and maximised windows. 4 (`radius`) for buttons, inputs, row backplates, tooltips. 8 (`radius_lg`) for menus, popovers, dialogs, notifications. Never above 8. Nested: inner = max(0, outer − gap). [MS Fluent geometry; gpui-kit]
- Separation: background steps first, then one 1 px border-subtle where similar values meet; each hairline has one owner. No islands-style gaps (4–8 px lost per seam). [gpui-kit; Linear; JetBrains]
- Elevation: window, docks and canvas are flat. Menus, popovers, tooltips and notifications get the popover surface, a border and a small shadow; dialogs a stronger shadow; nothing else. Panels dock; only transient things float. [gpui-kit; Figma UI3 reversal]
- Density: compact (`Size::Small`) for the tool strip, menus, lists, tables, the issues list and the status bar. Standard (`Medium`) for dialogs, settings, banners and empty-state actions. Never `XSmall`, never a whole-app override. [gpui-kit; MS compact sizing]
- Heights: rows 2 rem (28 px) in tables and in layer, sheet and issue lists, headers the same as rows; panel header and tab bar 28; status bar 24; title bar 32 (fixed). Rows scale with interface size. Pointer targets at least 24×24 px, layer toggles included. [research inference; Carbon; MS Fluent; WCAG 2.5.8] (test)
- Icons: Lucide (bundled with gpui-kit) only, 16 px in chrome, 20 px in the M1 canvas tool strip. Monochrome text-secondary, text-primary on hover, accent for an active tool or toggled state; status colours only on status glyphs. Custom domain icons (room, wall, door, boundary, detect) follow Lucide's 24 grid and 2 px round strokes. [gpui-kit; JetBrains; Lucide]
- gpui-kit sizes icons to the text by default (14 px here). Compare 14 and 16 px at 100% scaling; if soft, size chrome icons to 16 px or switch the whole set to Fluent System Icons. Never mix sets. (test)
- Icon-only buttons only for frequent, familiar commands, with an accessible name and a tooltip giving name and shortcut. Rare, destructive or ambiguous commands get text labels. [NN/g; gpui-kit; Figma]

### 4.4 Numbers in tables

| Rule | Value | Source |
|---|---|---|
| Alignment | numbers and their headers right-aligned; names and IDs left | [gpui-kit; GOV.UK] |
| Figures | `tnum` on; with fixed decimals this aligns decimal points | [gpui-kit; Butterick] |
| Decimals | fixed per column: m² 2, m 2, counts 0, % 1 | [research proposal] |
| Units | in the header ("Net area (m²)"), never in cells; one unit per column | [research proposal] |
| Thousands | comma grouping: 12,345.67 (office practice to verify) | [research proposal] |
| Signs | deltas always signed; minus is U+2212 | [research proposal] |
| Missing | "—" for not applicable; a computing state while working, never 0 | [research proposal; NN/g] |
| Totals | body-strong, border-strong line above, sticky | [research proposal] |
| Zebra rows | on for the wide quantities table (many columns, eyes track across); off in narrow lists such as Layers | [research report] (test) |
| Precision | store full precision, round only for display; the header or export states the rule | [CostX; research inference] |
| Coordinates | drawing units; decimals by unit: mm 0, cm 1, m 3 | [proposal] |

## 5. Layout

### 5.1 M0 window

```
+---------------------------------------------------------------------------+
| [ic] File  Edit  View  Help     plan-A102.dwg - Etqan Toolkit [_] [ ] [X] |
+-----------------+---------------------------------------------------------+
| Layers  Sheets  | [!] 3 SHX fonts and 1 xref are missing.  Show issues    |
| [Filter layers] |     Choose fonts folder…                          [x]   |
| [o] # 0         +---------------------------------------------------------+
| [o] # A-WALL    |                                                         |
| [ ] # A-FURN  F |                   canvas (#212830)                      |
| [o] # A-TEXT    |             256 px tiles + GPUI overlays                |
| …               |                                                         |
+-----------------+---------------------------------------------------------+
| Issues (4): bottom dock, hidden until opened (Ctrl+J)                     |
+---------------------------------------------------------------------------+
| [!] 4 issues  Opening… [====    ] Cancel    X 12,345  Y 8,901  mm  64%    |
+---------------------------------------------------------------------------+
```
Key: `[o]`/`[ ]` layer on/off, `#` colour swatch, `F` frozen in the drawing (read-only). The banner shows only for partial drawings.

- No toolbar in M0: the few view commands live in menus, the context menu, keys and the status bar, and a toolbar would take 32 px of canvas height. [proposal; gpui-kit "do less"]
- Title bar: gpui-kit TitleBar, 32 px, with the menu bar inside. It keeps every system behaviour: all empty space drags, double-click maximises, right-click opens the system menu, caption buttons always visible, dimmed when inactive. Title "<drawing> - Etqan Toolkit", full path in a tooltip; the title text still drags the window like empty space (GPUI passes caption-area pointer moves to the app on Windows, so the tooltip shows; check both on Windows). Alt/F10 access keys and Snap layouts: to verify in gpui-kit. [MS Fluent title bar; MS Win32]
- Menus: File (Open drawing…, Open recent, Close, Choose fonts folder…, Exit; Settings… takes the fonts item's place once it exists), Edit (Undo, Redo), View (zoom commands, Go to sheet…, panels, Reset layout, Theme, Canvas background), Rooms (M1, §5.2a), Help (Keyboard shortcuts, What's new, About). "What's new" (since 0.2.0) lists each version's changes, the newest first, in the user's words: a few words to find the change by and a sentence or two on what to do. Close has focus. A test keeps its first entry at the running version, so a version can't ship without saying what it changed. About shows the name, version and one line on what the app does, with "Copy version info" (name, version, system) for problem reports; Close has focus, so Enter or Esc closes it. [MS Win32 About; proposal]
- Left dock: Layers and Sheets tabs (§6.3). Bottom dock: Issues, hidden until opened. [ADR-0001; research inference]
- Status bar, left: issues count (hidden at 0), layers changed from the file with Reset layers (§6.3; hidden while a tool's prompt shows), running job (label, bar, Cancel), selection count. Right: cursor X and Y, units ("mm" from the drawing, or "Unitless"), zoom as % of the view the drawing opened at. Clicking the zoom opens the zoom commands above it (Zoom in, Zoom out | Zoom to main content, Zoom extents, Back to opening view, Previous view, Next view, the last two greyed without history); Back to opening view shows the file's own view again at 100%, or smaller if the plan has since shrunk too far for it to fit whole, and Alt+Left returns from it; its tooltip says what 100% is. Closing the menu gives focus back to what had it, so a mouse user stays in the drawing. Model space has no natural 100%, and a saved view can be hundreds of times smaller than the main content (D01: 97,662%), so the opening view is the reference; panels and window size never change the number. Segments are separated by space, not middle dots. [NN/g heuristic 1; research inference; proposal]

### 5.2 M1 additions

```
+---------------------------------------------------------------------------+
| [ic] File  Edit  View  Rooms  Help  A102.dwg - Etqan Toolkit [_] [ ] [X]  |
+-----------------+------------------------------------+--------------------+
| Layers  Sheets  | [sel] [+room] [bnd]  Detect rooms… | Inspector          |
| Room types      +------------------------------------+ Office 3           |
| [o] # A-WALL  W |                                    | Confirmed          |
| [o] # A-DOOR  D |  rooms filled by type, labelled:   | Net area 24.50 m²  |
| [ ] # A-FURN  - |            Office 3                | Why: closed by 2   |
| …               |            24.50 m²                | temporary lines    |
+-----------------+------------------------------------+--------------------+
| Quantities  Issues (4)   All|Needs review|Confirmed    Export to Excel…   |
| Ref    Name      Type    Level  Net area (m²)  Perimeter (m)  Status      |
| R-012  Office 3  Office  GF             24.50          20.10  Confirmed   |
| R-013  WC 1      WC      GF              3.20           7.40  Suggested   |
| Confirmed total                      1,234.50   Pending: 25 rooms         |
+---------------------------------------------------------------------------+
| [!] 4 issues  87 confirmed, 25 to review  1 selected  X 12,345  mm  64%   |
+---------------------------------------------------------------------------+
```
- Left dock adds Room types (swatch, name, count, total, "to review" badge). Layers gains a detection-role column (W wall, D door, window, - ignore). [research inference]
- Right dock: Inspector (Ctrl+1, AutoCAD's Properties key) with status, provenance (§8) and Confirm, Reject, Reclassify. Bottom dock: Quantities across the full width (wide tables need width) next to Issues, with a segmented status filter. [Autodesk; research inference; OpenAI]
- Canvas tool strip (32 px, top of canvas): Select, Add room, Boundary as icon buttons, "Detect rooms…" as a labelled button. Status bar adds review counts and save state ("Saving…", then "Saved"). [research inference]

### 5.2a M1 step 1: rooms in view (shipped)

The first M1 step (ADR-0005) measures rooms, links them to the plan and exports them. §5.2 stays the target; this is the part built so far.

```
+---------------------------------------------------------------------------+
| [ic] File  Edit  View  Rooms  Help   A102.dwg - Etqan Toolkit [_] [ ] [X] |
+-----------------+---------------------------------------------------------+
| Layers  Sheets  |  every measured room: dashed outline                    |
| …               |  selected room: glow fill, glow and keyline outline,    |
|                 |  its closed openings dashed in the glow colour          |
+-----------------+---------------------------------------------------------+
| Rooms  Issues (4)                                                     [x] |
| 23 rooms  2,160.33 m²  [!] 9 tags not measured                            |
|                 1 unit = 1 m (guessed) v  Detect rooms in view  Export to Excel… |
| (!) F-01 to F-13 appear twice: another copy of this floor was in view. …   |
| [ ] Room   Name                                Area (m²)  Perimeter (m)   |
|     G-1    بهو المدخل                             160.26          58.31   |
| [!] مستودع  (not measured)                                                |
|     Total                                      2,160.33                   |
+---------------------------------------------------------------------------+
| Detecting rooms… Cancel                                  mm  1,946%       |
+---------------------------------------------------------------------------+
```

- **Rooms menu** (between View and Help): Detect rooms in view (Ctrl+R); Drawing unit ▸ Guess from room tags, then Metres, Centimetres, Millimetres, the one in use checked; separator; Export rooms to Excel… (Ctrl+Shift+E), available once rooms are measured. [proposal; MS Win32 menus]
- **Scope is the view.** The engineer zooms to one floor and detects; nothing runs over the whole drawing on its own (§8). Walls, columns and glazing are read from layers named like WALL, COLS or GLAZ, room tags from layers named like AREA or ROOM (or another layer, §5.2e). Lines on a layer of area boundaries (A-AREA or A-AREA-BNDY, not their tags) are the drafter's room boundaries where no wall stands: they divide rooms as the engineer's lines do (§5.2c), except that a piece they would cut off with no tag, too small to list, stays with its room. Layers that are off count too, so rooms don't change when a layer is switched off. Over 150,000 wall lines in view the command stops and says to zoom in. When Ctrl+R opens the Rooms panel, the plan shows less of itself, around its centre, so only what stays in view is measured. [ADR-0005; office trial, 8 Dec 2026]
- **Unit.** Guessed from the height of the room tags (about 0.3 m on paper's scale) and shown as "1 unit = 1 m (guessed)", with a tooltip saying how and to change it if the areas look wrong. A unit chosen in the menu or the panel's unit button is used until changed, for this drawing, and detection runs again at once where it last looked. Not remembered between sessions yet. [ADR-0005]
- **Running.** Off the UI thread. After 300 ms the status bar shows "Detecting rooms…" with Cancel; Cancel keeps what was shown before (§7). A new detection drops a running one's result. [§7]
- **Bottom dock: Rooms | Issues tabs.** Ctrl+J opens and closes the dock; the tab stays as last left. A drawing opens with the dock on Rooms and its hint, the first thing to do; M0 kept it hidden on Issues, and a layout saved before the office trial shows it once. Detecting opens the dock on Rooms; "Show issues" and the status-bar issues count open it on Issues; ✕ closes the dock. [proposal]
- **Rooms table** (compact rows, §4.3–4.4): room number, name, area (m², 2 decimals), perimeter (m, 2 decimals), largest first. Names are the tag's other lines, read as the drafter wrote them (same row right to left); one space with several numbers is one row, numbers and names joined with " + ". Tags with no closed outline around them follow the rooms, with a warning icon and "not measured", so nothing is dropped silently. The total row sits below the list (sticky, semibold, line above). [§4.4; HAX G10]
- **Room numbers found twice.** A take-off sheet can draw one floor several times side by side (D01 draws its first floor five times), and every copy in view is measured. When a room number appears more than once among the rooms and the tags not measured, a line under the header says so, with the danger icon: "F-01 to F-13 appear twice: another copy of this floor was in view. Zoom to one copy, then press Ctrl+R." Three or more numbers in a row read as one range. A number written twice in one space, or a tag drawn twice on one spot, counts once, and so does a space the engineer tagged with the number of a tag left outside it (their tag stands for the drawing's tag nearest it, so another copy's still counts); rooms without a number are left out, and so are bare numbers among lettered ones (a capacity, as in names). It only warns and never drops a room, because a plan might use a number twice on purpose (to confirm with the office). Export says it first, in its dialog (§5.2f): the line leads the list, the button reads "Export anyway…", and Cancel is the default. The workbook's first note says it too. [office trial, 8 Dec 2026; §8 pre-export checklist]
- **Two-way link (§8):** a click or arrow key selects a row and the plan shows that room with the selection glow, panning it into view only if it is off screen. Double-click or Enter frames it with a 15% margin; Previous view (Alt+Left) goes back. A click on the plan selects the room under the pointer and scrolls its row into view; a click outside every room clears it. Esc clears the selection and returns focus to the drawing. F6 reaches the table. Hover linking comes later. [§8; Bluebeam; Autodesk Takeoff]
- **Canvas.** Each measured room: a dashed 1.5 px outline (6 on, 4 off) in the canvas room colour. The selected room: the glow colour at 15% as fill, a 4 px glow outline and a 1 px keyline, and its closed openings dashed 2 px in the glow colour, so it is clear where the measurement crossed a door. Where the rooms were measured stays on the plan as a 1 px dashed frame (12 on, 6 off) in the room colour, seen once the view moves. Colours live in the canvas theme (dark and light). [§4.2; §8 Suggested]
- **No review yet.** Every room is what §8 calls Suggested (dashed, no fill), and the total is what was measured, labelled "rooms", not "confirmed". Review states, the Inspector, room types, labels on the canvas, hover linking, layer roles, the tool strip, drawn boundaries, the pre-export checklist and saving rooms with the drawing come in later M1 steps. [§8]
- **States and copy** (§9, §10):
  - before detecting: "No rooms detected yet." / "Zoom to one floor, with no other plan in view, then press Ctrl+R." and a primary "Detect rooms in view" button;
  - running, first time: "Detecting rooms…";
  - too much: "Too much in view to detect rooms: 160,000 wall lines." / "Zoom in to one floor plan and detect again.";
  - no walls: "No wall lines in view." / "Rooms are found from walls on layers named like WALL, COLS or GLAZ.";
  - no closed rooms: "No closed rooms in view." / "Rooms need walls that close them and a room name inside." (§5.2e);
  - lines packed like hatching, where detection stops (ADR-0005), until an outline closes a space: "Wall lines in view are packed like hatching, so no rooms could be found." / "Zoom in to a part without it, or outline the rooms (Draw boundary).", with no tags listed as not measured. Once outlines are measured, tags left outside them are listed, and the header's "not measured" tooltip says "Wall lines in view are packed like hatching: only rooms you outlined (Draw boundary) were measured";
  - a unit far too small (the view less than 1 m across in it), before every other state, crowded or not: "With 1 unit = 1 mm, the plan in view is less than 1 m across, too small to hold rooms." / "Choose the drawing unit (Rooms > Drawing unit), or zoom out to a floor." What was measured in that unit is dropped: nothing is drawn, listed, counted, taken off or exported;
  - spaces without tags: "3 closed spaces without room names in view." / "Choose the layer with the room names (Names), or add room tags." (§5.2e);
  - failure: "Room detection stopped: <why>." / "Zoom in to one floor plan and detect again."
- **Export.** The save dialog opens beside the drawing with "<drawing> rooms.xlsx"; the dialog asks before replacing a file (§6.5). The workbook is written off the UI thread. Done: notification "Exported to <name>" with Show in folder. Failed: "Couldn't save <name>: <cause>. If it is open in Excel, close it and export again." A file marked read-only is never replaced: "Couldn't save <name>: the file is marked read-only. Export under another name, or clear Read-only in the file's properties." The sheet is Arabic, right to left: number, name, area, perimeter, a SUM total, a note on how areas are measured with the source drawing, the unmeasured tags, and a second sheet for closed spaces without a name. Notes under a table span its columns and wrap, so they print with it; a warning about repeated room numbers comes first. [§6.5; §9; ADR-0005]

### 5.2b M2: from rooms to BOQ items

M2 (ADR-0006) turns the rooms of one floor into item quantities. **Primary task:** give every room a type, divide the spaces that take more than one finish, and check each item against the plan before exporting. **Object:** the drawing's room setup (boundaries, tags, types, assignments), saved with the drawing in the app, never in the DWG.

```
+---------------------------------------------------------------------------+
| [ic] File  Edit  View  Rooms  Help   A102.dwg - Etqan Toolkit [_] [ ] [X] |
+-----------------+---------------------------------------------------------+
| Layers Sheets   |  rooms with a type: filled in its colour (35%)          |
| Room types      |  boundaries: solid 2 px, points as small squares        |
| [Add room type] |  spaces without a tag: dotted outline                   |
| # Prayer hall 3 |  while drawing: placed part in the glow colour, a       |
| # WC          5 |  dashed rubber band, the snap marker under the pointer  |
| …               |                                                         |
| Name [WC      ] |                                                         |
| Finishes        |                                                         |
| [3-2 Wet-area ceilings              ]                                     |
| [Ceiling area v]        [x]                                               |
| [5-2 Wall tiles                     ]                                     |
| [Walls x height v] [2.4] m [x]                                            |
| [Add finish]  [Delete room type]                                          |
+-----------------+---------------------------------------------------------+
| Rooms  Quantities  Issues (4)                                         [x] |
| 8 items  [!] 3 rooms without a type                      Export to Excel… |
| Item                                     Unit          Quantity           |
| 3-1 Gypsum ceilings                      m²            1,103.93           |
+---------------------------------------------------------------------------+
| Draw boundary: click the next point. Enter ends a line; …   mm  1,946%    |
+---------------------------------------------------------------------------+
```

- **Room types** (left dock, third tab; §5.2). The tab has an "Add room type" button, then the list of types: a swatch in the type's colour, the name, and how many measured rooms have it. The selected type's editor sits under the list:
  - its name (an Input; a name in use or left empty shows the reason under the field, and the old name stays until it is fixed);
  - its finishes, each one an item (an Input, placeholder "Item, number first"), how it is measured (a Select: Floor area, Ceiling area, Walls × height, Wall length), the height in metres for walls (a NumberInput), and a remove button;
  - "Add finish", then "Delete room type" (a text button, last; undoable, so no confirmation).

  A new type is named "Room type 2" and so on, and gets the next colour of the room palette (§4.2). Renaming a type keeps its rooms. [proposal; OST conditions; Bluebeam spaces]
- **Rooms table** adds Type (swatch and name, "—" without one) after Name, and Walls (m) after Perimeter. Walls is the length wall finishes use; its header tooltip says how it is measured (ADR-0006). The Rooms header adds "Room type" (a DropdownMenu for the selected room: the types with the current one checked, then "No type"; disabled until a room is selected), "Draw boundary" and "Add room tag". Right-clicking a room on the plan selects it and offers the same "Room type" submenu. Types are kept by room number, or by name for rooms without one (§5.2e). [§8; gpui-kit command surfaces]
- **Quantities tab** (bottom dock: Rooms, Quantities, Issues). It lists the items: Item, Unit, Quantity (2 decimals, `tnum`), in item-number order. The header shows the item count and "[!] N rooms without a type" (they count towards nothing), and Export to Excel…. Selecting an item shows all its rooms on the plan with the selection glow and brings them into view; Enter or double-click frames them. Empty states:
  - no rooms: "No rooms detected yet." / "Detect the rooms in view first (Ctrl+R).";
  - a unit far too small (§5.2a): "The plan in view is too small to hold rooms in this unit." / "Choose the drawing unit (Rooms > Drawing unit), or zoom out to a floor.";
  - no types: "No room types yet." / "Add room types and their finishes in Room types, then give each room a type." and an "Add room type" button;
  - nothing counted: "Nothing to count yet." / "Give room types their finishes, and rooms their types.".

  [§8 two-way link; CostX]
- **Draw boundary** (Rooms menu, Rooms header, Ctrl+Shift+D). It works like AutoCAD's PLINE:
  - click points; Enter ends an open line, which divides the spaces it crosses;
  - clicking the first point again closes an outline, which becomes one space;
  - Backspace removes the last point; Esc cancels; Shift holds the next segment horizontal or vertical (AutoCAD's temporary ortho);
  - right-click opens Enter, Close, Undo point and Cancel, as AutoCAD's command menu does. The plan's menu runs its commands from the drawing (gpui-kit's `action_context`), where the tool keys and Delete are handled.

  Points snap within 10 px: first to the ends of wall lines and boundary points (a square marker), then to the nearest point on a wall line (an × marker). The status bar's left side says what to do next. The tool needs rooms detected first, since boundaries divide what was found. Boundaries and tags count on the floor where they were drawn: a boundary where it reaches the area measured or the walls taken with it, a tag inside the area measured, as the drawing's own tags do. [Autodesk PLINE, OSNAP, ortho; ADR-0006; office trial, 8 Dec 2026]
- **Add room tag** (Rooms menu, Rooms header). Click a point on the plan, then a dialog "Room tag" asks for the number (required) and the name, with "Add tag" (primary, Enter) and Cancel. It names a space the drawing leaves unnamed, such as an outline just drawn. [ADR-0006]
- **Changing boundaries and tags.** A click on the plan picks a boundary or a placed tag within 6 px before the room under it; the pick shows with the selection glow. Delete removes it, and so does "Delete boundary" (or "Delete room tag") in the context menu. Every change to boundaries, tags, types and assignments is one Ctrl+Z step, in order with layer changes; typing into one field is one step. After any new change, of either kind, there is nothing to redo. After a boundary or tag changes, rooms are detected again where they last were, in the same unit; nothing else moves the view. [§6.5]
- **Canvas.** Colours come from the canvas theme:
  - A room with a type is filled in its type's colour at 35%. The outline stays dashed, because review states come later (§8). Past 9 types the colours repeat; the type always shows in the table.
  - Spaces without a tag have a dotted outline, so the engineer sees what still needs a tag.
  - Boundaries are solid 2 px lines in the room outline colour, and placed tags are a small diamond.
- **Arabic text in the interface** (room names, type names, items) is shown with a left-to-right mark first, so "4-1 بلاط" has its number on the left in the left-to-right tables, on Windows and Linux alike. Inputs show what was typed.
- **Saving.** The setup is saved with the drawing's memory in the app as soon as it changes. Room detection isn't saved: after reopening, Ctrl+R measures again and the setup applies. To take it to another PC or a colleague, save it to a file (§5.2c).
- **Export.** Once any room has a type, Export to Excel… writes the bill of quantities: it asks for the floor and lists what to check (§5.2f), then saves "<drawing> quantities <floor>.xlsx" with the bill, each measured item's working, rooms with their types and wall lengths, and untagged spaces (ADR-0007). Without types it writes the rooms workbook as before.
- **Not in M2:**
  - editing boundary points (delete and draw again instead);
  - room labels on the canvas;
  - types shared between drawings;
  - assigning several rooms at once;
  - hatches past 9 types;
  - review states.

### 5.2c M3: the room setup as a file

M3 puts the app in an engineer's hands at the office. **Primary task:** take a drawing's room setup to another PC or a colleague, keep a copy, and reuse a drawing's room types on the next one. **Object:** the room setup file, the same JSON the CLI reads with `--setup` (ADR-0006), plus the name of the drawing it was made on.

- **Rooms menu** adds "Open room setup…" and "Save room setup…" after Add room type, in their own group. No shortcuts: Ctrl+S is kept for saving the project (§6.5). [proposal; §9 "…"]
- **Save room setup…** asks where, beside the drawing by default, as "<drawing> room setup.json", and writes the whole file or nothing (a temporary file, then a rename). It says "Saved <file>" with Show in folder. A drawing with nothing set up says "Nothing to save yet: <drawing> has no boundaries, room tags or room types." [§6.5 notifications; principle 5]
- **Open room setup…** asks for the file. Its setup replaces the drawing's as one Ctrl+Z step, and the rooms are detected again where they last were. It says "Opened <file>. Ctrl+Z puts back the setup you had."
- **A setup made on another drawing** opens a dialog first, because its boundaries and tags sit where they were on that drawing:
  - title "Room setup from another drawing";
  - text "<file> was made on <other drawing>. Its boundaries and room tags are placed for that drawing, and its rooms get their types by number, or by name where they have none." (§5.2e);
  - buttons: Cancel, "Everything" (for a revised copy of the same plan), and "Room types only" (primary, Enter).

  Room types only adds the file's types to this drawing's. A type with the same name takes the file's finishes, so rooms that already have it keep it; nothing else changes. [§6.5; proposal]
- **Errors** say why: "Can't open <file>: it isn't a room setup." or "Can't open <file>: <reason>." The drawing's setup stays as it was. [§9]
- **Not in M3:** a setup file that follows the drawing automatically; merging two engineers' boundaries.

### 5.2d M3: giving many rooms a type

**Primary task:** give a floor's rooms their types quickly; a floor has 30 rooms or more. **Object:** the room setup's assignments.

- **Give rooms a type** (Rooms menu; "Give rooms this type" in the selected type's editor, under its name; the palette). It works like AutoCAD's Match properties brush: the tool takes the type selected in Room types (the first one if none is), and shows that tab.
  - a click on a room gives it the type; Shift+click takes the type off (Shift removes, as in AutoCAD selection, §6.2);
  - the room under the pointer glows with the selection glow, so the click's target is clear before it lands;
  - the status bar says what the last click did ("G-12 is Offices.", "3 rooms named Bath are WC."), or why it did nothing ("G-12 isn't Offices, so there was nothing to take off.");
  - Enter, Esc or right-click → Enter ends it; what it did stays. The whole run is one Ctrl+Z step, as one AutoCAD command is.

  It needs rooms detected and at least one room type, else it is disabled, with the reason in the button's tooltip. [Autodesk MATCHPROP; §6.5]
- The Rooms header's Room type menu and the plan's Room type submenu still give one room its type.
- **Not in M3:** a window or crossing box that types every room inside it; multi-select in the Rooms table.

### 5.2e M4: the office's other drawings (in progress)

M4 takes off floors of drawings from outside the office's main layer standard. The plan is `docs/proposals/m4-other-drawings.md`; its parts move here as they are built.

**Types by name** (approved 7 Dec 2026). **Primary task:** give types to rooms that have a name and no number, as most of the office's other drawings name them. **Object:** the room setup's assignments.

- **Rule.** A room with a number takes its type by number. A room without one takes it by name: giving one "Bath" a type gives it to every room named "Bath" without a number, in this drawing. Names match after trimming, joining spaces and ignoring Latin letter case ("Bed  room" is "BED ROOM"; "Bedroom" is another name). To give one room its own type, add a room tag with a number on it (§5.2b); a number wins over a name. [ADR-0006; Revit key schedules; BKJ Room Finishes]
- **Why not numbers made up by the app:** they shift when a boundary splits a space or the drawing is revised, so types would move to other rooms without a word (§8). Names survive both, and a floor has fewer names than rooms, so there's less to click. [§8; proposal]
- **Saying who it reaches.** The Room type menu (Rooms header and the plan's menu) for such a room starts with a disabled line, "Applies to 3 rooms named Bath" ("Applies to every room named Bath" when it is the only one), then the types. The header button's tooltip says "Give every room named Bath a type". Give rooms a type says "3 rooms named Bath are WC.", "… have no type now." or "… aren't WC, so there was nothing to take off."; Shift+click takes the type off all of them. [§5.2d; gpui-kit menu label]
- **Unchanged:** the table, the plan's fills, quantities and export show each room's type as before. Rooms with neither number nor name can't take a type, and say so ("That room has no number or name…").

**Where room names come from** (built 8 Dec 2026). **Primary task:** take off a floor whose room names aren't on a layer named like AREA or ROOM. **Object:** the room setup's names layer.

- **Found automatically**, inside Detect rooms:
  - layers named like AREA or ROOM, when their texts name rooms;
  - else the layer with the most different room names inside closed spaces, if it has at least 3 and twice as many as any other layer;
  - else the layers named like AREA or ROOM anyway.

  On a layer not named for tags, a text is read only if it has two letters or more, or if it is a room number beside a name. Texts outside every closed space are listed as not measured only when they name a room, so plan titles and notes stay out of the table. [ADR-0005; HAX G2]
- **Names written elsewhere** (12 Dec 2026). With the tags on layers named like AREA or ROOM, a closed space no tag names takes a room name written inside it on another layer: an office can tag the rooms it schedules and write the lobbies' names among its notes. The name is a text naming a room written as a room's title is, at least as large as the tags and at most three times (smaller notes and callouts don't count), with the lines written beside it on its layer at its size ("بهو المدخل" over "الرئيسي"). A space holding two names apart keeps none, and so does a space with a tagged room inside it, as a sheet's frame holds the plan. Such a room has no number, and these texts are never listed as not measured. [ADR-0005]
- **Names button**, after the unit button in the Rooms header, works like the unit's:
  - "Names: A-AREA-IDEN" when found by layer name;
  - "Names: A-TEXT (guessed)" when guessed;
  - "Names: A_Text" when chosen;
  - "Names: automatic" before any detection;
  - "Names: none found", with a warning icon, when no layer has names or the chosen layer isn't in this drawing.

  An xref's layer shows its own part, after the last "$0$" ("$1$", "$2$"… where binding met a name in use). Names longer than 32 characters end in "…". The tooltip gives the full name and how the layer was found, and adds "Choose another layer if the names look wrong." [§5.2a unit; principle 4]
- **Room names menu.** The button opens it, and Rooms > Room names ▸ has the same lines:
  - "Find automatically", checked when in use;
  - a separator;
  - up to 8 layers with room names inside closed spaces in the last view, the most first ("A-TEXT (3 room names)"), the chosen one checked. A chosen layer that isn't among them is listed too, so the menu always shows what is in use. An xref's layers show their own part, unless two would look alike.

  A disabled line explains an empty list:
  - before any detection: "Detect rooms to list the layers with room names";
  - while they are being found: "Finding the layers with room names…";
  - with none: "No room names inside closed spaces in view".

  Rooms > Room names ends with "Read room names from layer". It changes only while the menu bar doesn't have focus: the app's menus are rebuilt on a change, which closes an open menu, so a list that lands meanwhile waits until focus leaves the menu bar. [gpui-kit command surfaces]
- **Read room names from layer** acts on the layer selected in Layers. It is on a layer row's right-click menu and in Rooms > Room names, so the palette has it too (§6.4). It is unavailable when no layer is selected. [§6.4; cf. Dalux FM custom DWG formats]
- **A choice** is one Ctrl+Z step, and the rooms are detected again where they last were, as after a boundary change. It belongs to the room setup:
  - it is saved with the drawing in the app;
  - in room setup files, "Everything" takes it and "Room types only" doesn't;
  - the CLI reads it from `--setup`.

  [§5.2b undo; §5.2c]
- **Listing the layers** takes a second detection run: 0.02 s on D04's ground floor, about 5 s on a whole sheet. So it runs after the rooms show, and again only for a new view or unit. When the unit can't be guessed (a layer without names was chosen), the layers are listed in a unit guessed from their own room names, so the list is there when it is needed. [§7]
- **Copy (§9):**
  - spaces without tags: "3 closed spaces without room names in view." / "Choose the layer with the room names (Names), or add room tags.";
  - no closed rooms: "Rooms need walls that close them and a room name inside.".
- **Not built:** names drawn as lines rather than text; a different names layer for each floor of one drawing (the choice is per drawing).

### 5.2f M5: a bill you can price

**Primary task:** hand in the office's own bill for a floor, with the measured quantities in it, and price it in Excel without losing the prices at the next export. **Object:** the office's item list, kept in the room setup. The decisions are ADR-0007.

- **Item list.** Rooms > Import item list… reads the office's bill (.xlsx) as the list: its sections, sub-headings, clauses and items. It is one undo step. The notification says what came in ("Imported 77 items in 12 sections from <file>. Ctrl+Z removes the list."; importing over a list says what differs, "Imported 77 items from <file>: 1 added, 1 changed, 1 removed. Ctrl+Z puts back the list you had.") and, when something needs a look, has **Show issues**: each is a row in the Issues tab starting "Item list:". A file that can't be read as a list says why and what to do. One of the app's own bills is refused: the list comes from the office's workbook. Rooms > Remove item list takes it away ("Removed the item list. Ctrl+Z puts it back."). The Room types panel shows "Item list: <file>" with a menu for both commands, or an Import item list… button when there is none. [§8; §9]
- **Picking an item.** With a list, a finish's item field offers its items as the engineer types a number or a word; Up and Down move, Enter takes one. Taking an item sets how the finish is measured from the item's unit (a length: along the walls; an area: the ceiling, the walls or the floor, by the first such word in its description, else in its section's title, else the floor; a wall finish starts at the height that item has elsewhere in the setup), shows the unit after the field, and leaves the measures the unit can't take disabled under a line that says why ("Item 4-2 is in م.ط"). A line under the field says what doesn't fit (a number that isn't in the list, a unit the app can't measure). Typing an item the list hasn't is allowed: it is measured and listed at the end of its section, or under the extra items at the end of the bill when the list has no such section. [NN/g heuristic 5; §8]
- **Quantities tab.** The header reads "N of M items measured" and, when any need a look, "N items to check". A row to check has the warning icon in a fixed slot before its number (never colour alone) and says why in its tooltip and label. Item numbers sit in their own column so descriptions line up. [§4.4; §11]
- **Export dialog.** With room types in use, Export to Excel… first opens "Export to Excel": the **Floor** field (optional; "Shown in the bill's header and file name"), then what to check, most important first: rooms without a type (up to five named), spaces without a room tag, room tags not measured, each item to check, and how many of the list's items have no measured quantity. With nothing to check it says so ("Every room has a type and every item is in the list."). More than eight lines end with "and N more (listed in the bill's notes)". Without a list it offers Import item list…. It is a checklist, never an error dialog: Export… is always there, and Enter in the field exports. When room numbers repeat (§5.2a), that line comes first, the button reads "Export anyway…", and Cancel has focus. [§8 checklist; NN/g]
- **The file.** The save dialog proposes "<drawing> quantities <floor>.xlsx" beside the drawing. A floor exported before comes back with its name in the field, and the save dialog opens on the file it went to, so the priced bill is the one replaced; a name typed that an older bill of that place went under opens on that bill's file. A floor is known by where it is in the drawing, so measuring it a little wider is the same floor. [ADR-0007]
- **After export.** The notification "Exported to <name>" has **Open** (Excel) and a Show in folder link. Under them, only when a bill was replaced or a new one took typed values: what was kept ("Kept 61 prices and 3 typed quantities from the old file."), what wasn't and why (a typed quantity that is measured now; typed rows that match no row; a bill of another drawing or another part of it; an old file that couldn't be read: "The old file couldn't be read: it is protected with a password. Nothing typed in it was kept."), and "Show old copy" when something wasn't kept. A new file says where its prices came from ("Took 61 prices from <file>, this drawing's last bill."): the newest of the drawing's bills that can still be read. The replaced file is copied to the app's backups folder first; if the copy can't be made, nothing is written: "Couldn't replace <name>: the old file couldn't be backed up (<cause>). Nothing was changed." [§8; NN/g heuristic 1]
- **Not built:** rows the engineer adds in the take-off sheet are not kept; one workbook for a whole building; a price library.

### 5.2g M6: openings to check (in progress)

The room finder closes openings by rule, and a wrong closing line shows in no number. So it lists the places where its rooms rest on a guess (ADR-0005), and the app leads the engineer to each. [§8 "Unclear cases ask instead of counting"; HAX G2, G10]

- **What is listed.** An opening closed with no door drawn in it, a room on at least one side and a space behind: an archway, or two walls' ends that only happen to be in line, and then a room is cut in two. And a door drawn at the walls with one room on both sides of it: its opening was not closed, and two rooms may be measured as one. And a space that holds two rooms: two room numbers or more ("G-16 + G-18"), or a balcony's, terrace's or roof's name with a room's: an opening between them was not closed, or no wall is drawn there; its line runs from the first number to the second, or from the one name to the other. Windows, and openings between two spaces without room tags, are not listed: no room's area hangs on them.
- **Header.** After the tags not measured: the warning icon and "8 openings to check", a ghost button. Its tooltip: "Next opening to check (F8). Closed with no door drawn: see that no room is cut in two. A door not closed, or two rooms in one space: see that two rooms are not measured as one. Draw boundary corrects any of them." With none, nothing shows. [§5.2a header; §9]
- **Next opening to check** (F8; Rooms menu, after Detect rooms in view; the header button). The plan frames the next one with 4 m around it, enough to see the rooms either side, and the button reads "Opening 3 of 8: closed with no door drawn", "Opening 3 of 8: a door not closed" or "Opening 3 of 8: two rooms in one space". After the last comes the first. Previous view (Alt+Left) goes back. A new detection starts the count again. [§8 review queue; Bluebeam markups list]
- **Canvas.** Each opening to check: its line 2 px in the canvas check colour (the theme's warning colour, dark and light) with a 6 px diamond at its middle, so it shows when the line is a few pixels long. The one last gone to: 3 px and a 9 px diamond. Drawn over the rooms, under the picked boundary. [§4.2]
- **Not yet.** Marking one as checked, a list of them, and correcting one in place: today the engineer corrects with Draw boundary.

### 5.3 Sizes, persistence, narrowing

| Region | Min | Default | Max | Source |
|---|---|---|---|---|
| Window | 960×600 | maximised on first run; restored size about 75% of the work area | — | [MS Win32: restored size not near-maximised; proposal] |
| Left dock | 200 | 280 | 480 | [Zed panels 240–360; proposal] |
| Right dock (M1) | 240 | 320 | 480 | [proposal] |
| Bottom dock | tabs, header and 3 rows | 224 (M1), open on Rooms; hidden (M0) | 60% of window height | [proposal] |
| Canvas | 400×300 | all remaining space | — | [gpui-kit; proposal] |

- Persist per user: window placement (monitor, size, position, maximised; checked against current monitors, else moved or reset), dock layout (gpui-kit Dock serialises), theme, canvas background, interface size, recent files. Per drawing: last view and layer visibility. Clamp restored splits to the window. A dock that was hidden comes back at the size it had on screen, or its saved size, never squeezed to its smallest (gpui-kit 0.13 does that to a dock first shown in a split, so each dock gets a fresh split as it appears). Wayland: size and maximised state only. "Reset layout" in View and the palette. [MS Win32; gpui-kit; Wayland; JetBrains] (test)
- Narrowing, in order: docks shrink to their minimum; the right dock hides; the left dock hides; the bottom dock hides before the canvas drops under 300 px high; the status bar drops zoom, then coordinates (progress, issues and units stay). Hidden docks return when space returns; their toggles always work. A dock header too narrow for one line puts its commands on the next line, right-aligned, never over its text; the Rooms header needs about 1,300 px for one line, more than a maximised 1366 px window at 125% scale leaves it. [gpui-kit; MS LOB] (test)

## 6. Interaction

### 6.1 Canvas navigation (AutoCAD-exact)

| Input | Action | Source |
|---|---|---|
| Wheel forward / back | zoom in / out at the cursor | [Autodesk] |
| Zoom step | "Zoom speed" setting like ZOOMFACTOR, default matched side by side to AutoCAD at 60; "Reverse wheel" like ZOOMWHEEL | [Autodesk] (test) |
| Hold wheel and drag | pan; grab cursor while dragging | [Autodesk; gpui-kit] |
| Double-click wheel, or Ctrl+0 | zoom to main content (double-click within the OS double-click time) | [ADR-0001; Autodesk; MS Fluent] |
| Right-click | context menu | [Autodesk] |
| Arrows / Ctrl+arrows | pan 10% / 2% of the view | [research inference; MS Win32] (test) |
| Ctrl+= or Ctrl+Plus / Ctrl+- | zoom in / out at the view centre | [MS Fluent] |
| Alt+Left / Alt+Right | previous / next view | [Autodesk view history; proposal for the keys] |
| Touchpad | scroll acts as the wheel; pinch zooms at the cursor | [proposal] (test) |

- First open of a drawing shows the view saved in the DWG (AutoCAD's `*Active` viewport), as AutoCAD does; if it is missing or misses the geometry, main content. Reopening restores our last view for that drawing. [Autodesk; ADR-0001]
- Conflict: in AutoCAD, double-click wheel means zoom extents. Here it means zoom to main content, because stray objects and mixed scales make extents useless on some office drawings. "Zoom extents" stays in View, the context menu and the palette. [ADR-0001]
- View changes are instant (AutoCAD's VTDURATION default of 750 ms is far past the 0.1 s limit) and go into a view history, never the undo stack; an accidental double-click is one Alt+Left away. [Autodesk; Emil; NN/g]
- Canvas cursor: crosshair; the size engineers expect from AutoCAD is to verify. [proposal]

### 6.2 Selection (rules fixed now; ships when the canvas needs it, M1 at the latest)

- Click adds an object; Shift+click removes it (AutoCAD PICKADD = 2, the reverse of Windows). Pick tolerance is in screen pixels, scaled with DPI (test). [Autodesk; research inference]
- Drag left→right = window (objects fully inside). Drag right→left = crossing (anything touched). Shift during either removes. Click–click and press–drag both draw boxes; AutoCAD's press–drag lasso is not built (§13). [Autodesk]
- Esc, in order: close the topmost overlay; cancel the current drag or tool; clear the selection; return focus to the canvas. [gpui-kit; MS Win32; JetBrains]
- Selection count shows in the status bar; Ctrl+A selects all visible objects. Lists and tables keep Windows rules (Shift = range, Ctrl = toggle); only the canvas uses AutoCAD's. [research inference; MS Fluent; proposal; AutoCAD's own layer dialog behaviour to verify]

### 6.3 Layers and sheets

- Row: on/off toggle (24×24), colour swatch (the DWG colour as data, ACI 7 per canvas), name, then read-only frozen and locked icons with tooltips ("Frozen in the drawing"). [Autodesk; research inference]
- One visibility toggle, in AutoCAD's words: On and Off. Layers that are off or frozen in the DWG load off, so the drawing looks as its author left it; turning one on changes only our view. Locked layers draw normally. [Autodesk; research inference]
- Isolate (selected rows, or the layers of selected objects) turns every other layer off. Unisolate restores the exact previous state. One behaviour only: no lock-and-fade mode. While active, the panel header shows "2 layers isolated" and Unisolate. [Autodesk LAYISO/LAYUNISO; Autodesk support]
- Filter field on top (Ctrl+F when the panel has focus); natural sort by name; Space toggles the selected rows. Layer changes never write the DWG; they are undoable (Ctrl+Z) and remembered per drawing. [MS Fluent; proposal]
- Layers changed from the file show in the panel header and the status bar as "Layers changed: 5 off" (or "5 off, 1 on") with Reset layers, which turns every layer on or off as the file has it, frozen ones off, in one undo step; Isolate ends with it. While layers are isolated, the panel header keeps "2 layers isolated" and Unisolate. Because changes are remembered, this is how a drawing reopened days later says it isn't showing what the file shows. Reset layers is also in the View menu and both right-click menus. [office trial, 8 Dec 2026]
- Sheets lists the content clusters in model space: name ("Sheet 3" until titles are read) and object count, ordered top to bottom, then left to right. Stray objects come last as one row, "Stray objects (12)". Enter or double-click zooms to a sheet; "Go to sheet…" (Ctrl+G) finds one by keyboard. The sheet in view is highlighted while panning. Which clusters count as main content is the detector's job: test it on all 13 benchmark drawings, including the one with 91% of its objects in a tiny cluster (test). [ADR-0001; proposal]

### 6.4 Commands, palette, shortcuts

- Every command is a GPUI Action with one name, reachable from a menu and the palette. Nothing is shortcut-only or context-menu-only. [MS Win32; NN/g; gpui-kit]
- Palette: Ctrl+Shift+P; fuzzy search; "Category: Command" names identical to menu labels; shortcut on the right; recent first; AutoCAD aliases as synonyms (LA, LAYISO, LAYUNISO, Z E); no emoji. [VS Code; JetBrains; research inference]
- Shortcuts appear in menus, tooltips ("Zoom to main content (Ctrl+0)"), context menus, the palette and a searchable sheet (Ctrl+?). Win32 says to leave them out of context menus; we show them for learning, since that rule is a display preference, not a habit. [MS Fluent; NN/g; GNOME; Figma]
- The shortcut sheet (Help > Keyboard shortcuts, Ctrl+? or F1) is read from the menus and the keymap, so it never disagrees with them. It lists only commands that have a key, under their menu name, with every key that runs them (the menu's key first): Redo shows Ctrl+Y and Ctrl+Shift+Z. Then come keys outside the menus (Space on a layer, F6, Esc, Shift+F10 or Menu) and the canvas keys and mouse gestures. The search matches names, sections and keys ("ctrl+j"); Up and Down move through the rows, so the whole sheet works by keyboard. It is a reference: nothing in it runs a command (the palette does). F1 opens it until the app has a help page. [GNOME shortcuts window; VS Code; proposal]
- Keep standard keys: Ctrl+N/O/S/W/P/Z/Y/X/C/V/A/F/H, F1, F2, F5, F6/Shift+F6, Shift+F10, Esc, Ctrl+0/+/−. Accept both Ctrl+Y and Ctrl+Shift+Z for redo. [MS Fluent; GNOME]
- AutoCAD keys keep AutoCAD meanings: Ctrl+1 Inspector (Properties); Ctrl+9 reserved for a command box; F3 reserved for snap in the canvas (find-next elsewhere); F8 reserved for ortho. Don't bind Ctrl+L. [Autodesk]
- New keys only for frequent commands, from Win32's free set: Ctrl+G/J/K/M/R/T, Ctrl+digit, F7/F9/F12, Shift+F-keys, Alt+F-keys except F4; Ctrl+Shift+letter for less frequent ones. Never Alt+letter, Ctrl+Alt (AltGr), the Windows key, three modifiers, locale-specific characters (@ $ { } [ ] \ ~ | ^ ' < >) or Ctrl+Q. No single-letter keys in M0–M1: typing in the canvas is kept for a possible AutoCAD-style command box. [MS Win32; GNOME; research inference]
- Bindings are scoped by context (Workspace, Canvas, Table, TextInput) and live in a user-editable keymap. Every shortcut must work with the Arabic keyboard layout active (test). [Zed; MS scoped accelerators]
- New bindings in M0–M1: Ctrl+Shift+P palette; Ctrl+0 main content; Alt+Left/Right view history; Ctrl+G go to sheet; Ctrl+Shift+L layers dock; Ctrl+J bottom dock; Ctrl+M hide or show all docks; Ctrl+, settings; Ctrl+? shortcut sheet; M1: Ctrl+R detect rooms in view, Ctrl+1 inspector, Ctrl+Shift+E export to Excel. M2: Ctrl+Shift+D draw boundary; while a tool runs on the canvas, Enter, Backspace and Delete as in AutoCAD. [proposal; research inference; GNOME]

### 6.5 Menus, undo, saving, files

- Context menus: 10–12 items at most, in order of use; separators between groups; destructive items last; unavailable items disabled, not hidden. They open at the pointer, or at the focus with Shift+F10 or the Menu key. M0 has two:
  - **Drawing:** Zoom to main content, Zoom extents, Back to opening view, Previous view, Next view | Undo, Redo, Unisolate layers, Reset layers.
  - **Layer row:** Turn layer off (or on), Isolate layer, Unisolate layers, Reset layers | Read room names from layer | Undo, Redo.
  - **Behaviour:** right-clicking a row selects it first, as in Explorer. Availability comes from the app's state, because gpui-kit builds a menu before the click's changes are drawn.
  - **Known gap:** from the keyboard, the menu opens at the bottom-left of the drawing or the list, not at the row. gpui-kit lists can't open a row's menu yet; only its tree can, and that is crate-internal.

  [NN/g; GNOME]
- Undo: M0 covers layer visibility; M1 covers every model change (confirm, reject, reclassify, boundaries, overrides), with a visible history. View history stays separate. [NN/g heuristic 3; research inference]
- Confirmation dialogs only for irreversible loss: overwriting an existing Excel file, discarding reviewed work. Exporting rooms whose numbers repeat (§5.2a) is a line in the export dialog's checklist (§5.2f), with Cancel as the default, because a wrong total leaves the app unnoticed. A replaced export is copied to backups first (§5.2f). The title names the decision, the button names the result ("Replace file"), and Cancel is the default. Everything else is undoable. [NN/g; gpui-kit; MS Win32]
- Saving: M0 restores the last session on launch (drawing, view, layers, layout). M1 autosaves the project continuously (about 1 s debounce), writes atomically with a backup, uses a versioned format and restores after a crash without prompts. Ctrl+S flushes and shows "Saved". [VS Code; Zed; PlanSwift reviews; research inference]
- Files: a .dwg dropped anywhere opens, and the window shows the drop-target state while a valid file hovers; other files get "Only .dwg files can be opened"; with several, open the first and say so. Recent files: the last 10, in File > Open recent and the empty state, with name, folder (full path in a tooltip) and last opened (relative under a week, then the date); missing ones show "Not found" with "Remove from list". [research inference; Emil; proposal]
- Notifications: one at a time, only for results that aren't otherwise visible ("Exported to BOQ-A102.xlsx", with Open as its action and Show in folder in its content); they never take focus. Tooltips: the first one is delayed, neighbours open at once. Arrow cursor on controls; pointing hand only for real links. [VS Code; MS Win32; gpui-kit; Vercel; Emil]

## 7. Performance and feedback budgets

| Situation | Budget | Source |
|---|---|---|
| Pan/zoom frame | ≤8.3 ms at 120 Hz; never over 16.7 ms | [Zed] |
| Pan/zoom vs rendering | never wait: transform cached tiles at once, render sharp tiles off-thread, swap them in place without fades | [ADR-0001; research inference; gpui-kit] |
| Sharp view after input stops | ≤100 ms (measured: full redraw 28–79 ms, zoomed 2–23 ms) | [ADR-0001; NN/g] |
| Uncovered area while panning or zooming out | low-res overview tiles of the whole drawing, else plain canvas colour; no spinner, no checkerboard | [ADR-0001; proposal] |
| Discrete input (click, toggle, menu, key) | visible reaction ≤100 ms | [NN/g] |
| Background work | nothing under 300 ms; then a status-bar label and bar, shown at least 500 ms | [Vercel; MS Win32] |
| 2–10 s (the two largest drawings open in ~3.5 s; others under 2 s) | named stages, determinate bar, Cancel | [MS Win32; NN/g; ADR-0001] |
| Over 10 s | add % and time remaining, updated at least every 5 s | [NN/g; MS Win32] |
| Over 2 min | runs in the background; notify when done | [MS Win32] |

- Progress is honest: determinate whenever stages or counts are known (stage weights from measured times), starts at 33% or less, only moves forward, never shows 100% before done, and stops moving when work stalls. The button says "Cancel" when stopping restores the previous state, "Stop" when partial results remain. [MS Win32]
- UI thread: nothing longer than a frame. Reading, compiling, indexing, tiles, detection and export run off-thread with cancellation; stale results are dropped, never applied out of order. Windows marks a window "Not Responding" after 5 s. [MS; research inference]
- Startup: show the window (empty state or restored layout) before loading anything; no splash. A cached reopen shows no progress at all. [Impeccable operate; ADR-0001; proposal]
- Before merging canvas changes, measure input-to-paint latency and p99 frame time on the two largest benchmark drawings. They are private, so run this locally. [research inference; ADR-0001]

## 8. Trust and automation (mostly M1; rules fixed now)

- Two-way link: selecting a row highlights its geometry with the canvas selection glow and pans it into view; double-click frames it. Selecting a room on the plan selects and scrolls to its row. Hovering either highlights the other. [Bluebeam; Autodesk Takeoff; research inference]
- Provenance ("why is this number this?") in the Inspector: value, unit and rounding; basis and formula (e.g., net area = boundary − shafts); contributing items as clickable rows (rooms, entities, handles, layers); source drawing, content hash and modified date; rule-set version; status with who and when. [Excel trace; PAIR; research inference]

| State | On the canvas | Counts in totals |
|---|---|---|
| Suggested | dashed outline, light hatch, no fill | no; shown as "Pending" |
| Confirmed | type-colour fill, solid outline | yes |
| Edited | as Confirmed plus a marker; reason recorded | yes |
| Rejected | hidden; restorable from a filter | no |

- Totals show Confirmed and Pending separately, never summed together. Unclear cases ask instead of counting, with the alternatives shown when there are several readings. [OpenTakeoff; HAX G10; research inference]
- Confidence is categorical (High, Medium, Low) with a plain reason and an action per level ("Low: boundary open at 2 points. Check it."); no raw percentages. The review queue starts with Low. [PAIR; HAX G2, G11]
- Each correction is one undoable action: confirm, reject and next from the keyboard; click inside an area to make a room, Shift+click to add or remove an area (AutoCAD Quick Measure); temporary boundaries close door gaps without editing the DWG; merge, split, reclassify, apply to repeats. Bulk actions carry the count in the label ("Confirm 24 rooms"). [HAX G9; Autodesk MEASUREGEOM; Bluebeam Dynamic Fill; Togal]
- Scope before running: the engineer confirms wall, door and window layers (pre-filled guesses), the region and the area basis. Never detect over everything silently. [HAX G10, G17; research inference]
- A recompute never silently changes a confirmed number: changed rooms return to "Needs review" and show old → new. [HAX G14, G18; CostX]
- Before export, a checklist, not an error dialog: pending suggestions, zero quantities, unused room types, overlaps and gaps, unreadable text, missing fonts. Exporting with pending items is an explicit choice. [CostX; WCAG 3.3.4]
- Export: values or live formulas; a provenance sheet (source, hash, time, app and rule versions, reviewer); stable row IDs mapped to handles; unreviewed and edited rows marked. An append-only audit log records confirmations, overrides and exports (who, when, what, why) and is viewable in the app. [CostX; research inference]
- Revision compare (later): §4.2 colours with glyphs; next/previous change zooms to each change set; base / overlay / both toggle; align before matching; confirmed rooms carry forward and changed ones need review. [Autodesk DWG Compare; OST; CostX]

## 9. Copy and language

- Sentence case everywhere, menus included; acronyms keep their case (DWG, SHX, ACI). No ALL-CAPS labels: gpui-kit allows short ones, Microsoft's sentence-case rule wins. [MS Fluent; gpui-kit]
- Nouns for objects (Layers, Sheets, Issues), verbs for commands (Open, Isolate, Export to Excel), short phrases for states (Off, Frozen in the drawing, Pending). One verb per command everywhere it appears. [gpui-kit]
- "…" (one character) on commands that need more input or open a dialog ("Open drawing…", "Export to Excel…"); none on immediate commands. Progress labels are a verb plus "…" ("Opening plan-A102.dwg…"). [gpui-kit; MS Win32]
- Never: "successfully", "please", "Are you sure…", "Would you like…", "Oops", exclamation marks, "Error" or "Warning" as titles, error codes in the main text (they go in Details). [gpui-kit; NN/g]
- Errors say what happened, why if known, and what to do. Empty states give the status, then the next action. No apologies, no jokes. Numbers in text use digits, thousands separators and a space before units ("24.50 m²"). [NN/g; Anthropic]

| Term | Means | Don't say |
|---|---|---|
| drawing | a DWG file open in the app | file, document, model |
| sheet | one cluster of content in model space (a plan, elevation or titled sheet) | cluster, region, area |
| main content | all sheets, without stray objects | extents (extents include strays) |
| layer: On, Off, Frozen, Locked | AutoCAD's meanings | visible, hidden, show, hide |
| isolate, unisolate | AutoCAD's LAYISO and LAYUNISO | solo, focus |
| issue | something we could not read or show | error, problem |
| room, room type (M1) | a closed area on the plan; its category, with a colour | space, zone, polygon; class, condition |
| quantity (M1) | a measured value with a unit | metric, value |
| Suggested, Confirmed, Edited, Rejected | review states | AI result, auto, verified |
| Detect rooms | the command; "Detect rooms in view" in M1 step 1 | AI, smart, magic |
| room tag (M1) | the number and name written in a room, on the names layer | label, text, annotation |
| names layer (M4) | the layer room tags are read from | text layer, label layer |
| not measured (M1) | a room tag with no closed outline around it | failed, error, missing |
| drawing unit (M1) | what one unit of the drawing is in metres | scale, units setting |
| boundary (M2) | a line the engineer draws on the plan: open, it divides spaces; closed, it is one space | zone, polygon, split |
| finish, item (M2) | what a room type is finished with; the BOQ line it counts towards, number first | condition, assembly, part |
| walls (M2) | the length wall finishes are measured on (ADR-0006) | perimeter (that is the room's outline) |
| room setup (M3) | a drawing's boundaries, room tags, room types, and which room has which type | project, config, settings |
| item list (M5) | the office's bill rows, imported from its workbook | catalogue, library, template |
| section, sub-heading, clause (M5) | the item list's rows that aren't items | group, chapter, note |
| general items (M5) | بنود عامة: the block of typed rows at the top of the bill | extras, overheads |
| floor (M5) | the name a bill is exported for | level, storey |
| backup (M5) | a copy of a replaced export | archive, version |
| opening to check (M6) | a place where the rooms rest on a guess: closed with no door drawn, a door not closed, or two rooms in one space | doubt, warning, low confidence, error |

Examples: "3 SHX fonts are missing, so 214 texts use a stand-in font; Arabic may show as Latin letters. Choose fonts folder…", not "Font error!". "Can't open plan.dwg: this DWG version isn't supported. In AutoCAD, save a copy in an older DWG format and open that.", not an error code. "Exported to BOQ-A102.xlsx" with Show in folder, not "Export completed successfully!".

## 10. States (M0)

| State | Canvas | Layers and Sheets | Status bar |
|---|---|---|---|
| Empty | title "No drawing open"; "Drop a .dwg file here or press Ctrl+O."; button "Open drawing…"; recent drawings list (arrows and Enter) | "No drawing open" | nothing |
| Loading | "Opening plan-A102.dwg"; stages Reading file, Preparing geometry, Finishing, each marked done, current or waiting; determinate bar; Cancel returns to the previous drawing or the empty state. The title shows the file name within 100 ms | "Reading layers…", filled as soon as the layer table is read; never "No layers" early | label, bar, Cancel |
| Error | title "Can't open plan-A102.dwg"; reason and fix (§9); "Open drawing…" and "Details". If a drawing was already open, it stays and the error is a banner | unchanged | nothing |
| Partial | drawing shown; a one-line banner above the canvas (never over it): what is missing, Show issues, Choose fonts folder…, dismiss (remembered per drawing). Issues lists each item: icon, name, effect ("214 texts drawn in a stand-in font", "Not drawn"), Copy path; its header repeats Choose fonts folder… while fonts are missing | normal | "4 issues" with a warning icon |
| Read-only | every drawing is read-only, so no badge. If the file changes on disk: banner "plan-A102.dwg changed on disk." with Reload (M0 if cheap) | normal | nothing |

- M0 issue sources: missing SHX and TrueType fonts, unresolved xrefs and images, hatches drawn as stand-ins, drawing units not set. What acadrust reports for proxy objects: to verify. On first run, look for AutoCAD Fonts folders and the office font folder (paths to verify); Settings lists font folders. [ADR-0001; ADR-0003; ADR-0004; Autodesk]
- Fonts: each missing font is listed with the number of texts it changes, most first: "TrueType font arial.ttf not found", "6,481 texts drawn in Liberation Sans" (the font drawn instead, by name; an SHX row says "a stand-in font"). The banner adds "Arabic may show as Latin letters" when fonts are the only problem and an SHX font is missing, said once there rather than on every row. Choose fonts folder… (File menu, palette, banner, Issues) searches the folder and its subfolders, three levels down, ignoring letter case. If the open drawing misses fonts and the folder has none of them, the folder isn't kept and a notification says so; otherwise the folder is remembered and the drawing reopens with its view and layers, which shows the result. With no drawing open, a notification says the fonts will be used for drawings opened next. [ADR-0003; ADR-0004; proposal]
- No tour, wizard, tips pop-up or "What's new" modal; "What's new" is a Help menu item. [NN/g onboarding; VS Code]

## 11. Accessibility

- Contrast: text 4.5:1, large text 3:1; controls, focus rings, selection and room outlines 3:1 against neighbours. A CI test checks every token pair in §4.2. [WCAG 1.4.3, 1.4.11; Rerun]
- Never colour alone: layer state = icon and tooltip; room type = label; review state = line style and text; diff = glyph and label; status = icon and text. [WCAG 1.4.1]
- Focus: always visible after keyboard input; a 2 px accent ring with a 3:1 change, never clipped or hidden under sticky headers. The canvas shows a 2 px inset ring when it has keyboard focus, and so do the panel lists; a click focuses without the ring, as `:focus-visible` does. [WCAG 2.4.7, 2.4.11, 2.4.13; gpui-kit; proposal]
- Keyboard: every task works without a mouse. F6/Shift+F6 cycle title bar (lands on File; Enter opens it), left dock, canvas, bottom dock, right dock, skipping hidden ones; from outside them F6 goes to the canvas. Esc that nothing closer uses returns focus to the canvas. Focus never goes nowhere: when what had it disappears (a dialog closes after being opened from a menu that has since closed), it goes to the canvas, or to the start screen when no drawing is open. Dialogs take focus on their first frame, because a menu puts focus back as it closes, after its command ran. In a dialog, Enter does what the focused button does, and in a field what the primary button does: gpui-kit's dialog takes Enter as its OK before a focused button sees it, so each dialog's OK checks which button has focus. Tab moves within a region; arrows within lists. No traps: F6 always leaves the canvas. Splitters take focus and resize with arrows (the non-drag alternative). Targets at least 24×24 px. [WCAG 2.1.1, 2.1.2, 2.5.7, 2.5.8; MS Win32]
- Text: honour Windows text scaling (100–225%) for chrome text, not drawing content; nothing clips at interface size 16. GPUI support to verify. [MS text scaling; WCAG 1.4.4]
- High contrast: chrome switches to Windows system colour pairs with 2 px borders on menus and dialogs; rooms become outline and hatch. GPUI support to verify. Reduced motion from the OS is honoured (gpui-kit reads it); icon-only controls have accessible names (AccessKit; UIA coverage to verify). [MS contrast themes; gpui-kit; research inference]
- DPI: Per-Monitor V2; on a DPI change, use the suggested rectangle and re-rasterise text, icons and tiles; line weights and pick tolerance scale with DPI. [MS high DPI; research inference]

## 12. Review checklist (every UI change)

gpui-kit's eight questions, adapted [gpui-kit]:
1. **Task clear?** The drawing dominates; with accent colour hidden, the primary action and next step are still obvious.
2. **Promises kept?** Label, scope, feedback and result agree; same verb, icon and shortcut everywhere.
3. **Hierarchy restrained?** One focal point; colour, bold, badges and banners stay scarce.
4. **Could it do less?** Remove one thing.
5. **Structure exact?** Shared alignment spines; equal gaps equal to the rendered pixel at 100% and 150%; scrollbars at their region's edge.
6. **Component system?** gpui-kit components and tokens; no raw hex, rgb or hsla in app code (grep); no `px()` outside audited cases.
7. **Every state and constraint?** Empty, loading, error, partial, read-only; minimum window; narrow and short; interface size 16; reduced motion.
8. **Real window?** Tried with real office drawings, including the two largest.

App checks:
9. AutoCAD gestures unchanged: wheel zoom at the cursor, middle-drag pan, double-middle, window and crossing, Shift removes, right-click, Esc.
10. Budgets: no dropped frames panning the two largest drawings; reaction within 100 ms; no heavy work on the UI thread.
11. Provenance (M1): every new number reaches its geometry, and back.
12. Windows screenshots at 100% and 150% scaling, dark and light, attached to the PR; then a keyboard-only pass (task finished, focus always visible, F6 cycle, Esc).
13. §3 scan (silhouette test: could this be any app? no listed tell, no emoji in UI strings) and §9 copy check (lexicon, sentence case, "…", no banned phrases).

## 13. Open questions (settle with the engineers or by testing)

1. Their AutoCAD canvas: dark grey (33,40,48), black or white? Do they want a dark or light UI? This sets the defaults.
2. Dual monitors (pop-out panels later)? Monitor sizes and Windows scaling (100, 125, 150%)?
3. AutoCAD version(s) in the office (DWG Compare colour direction, DWG versions to support, ZOOMFACTOR in use), and what Ctrl+0, Ctrl+G, F7, F9 and F12 do in their setup before we bind them.
4. Window selection by press–drag (lasso) or click–click? Has anyone switched PICKADD to Windows-style Shift-to-add?
5. Palette key: Ctrl+Shift+P or Ctrl+K? Do they want AutoCAD aliases, or an AutoCAD-style command box (Ctrl+9)?
6. Their word for the separate drawings in one model space: "sheets", "plans", something else?
7. Where SHX fonts live (AutoCAD Fonts folder, office fonts; xarab.shx was found in project folders, xarb, x-arab1 and JADID not yet), and where drawings live (local, network share, OneDrive sync); this affects open time and file locking.
8. Windows 10 or 11 on office PCs (Segoe UI Variable availability), and Segoe UI Variable against Inter in a real window (§4.1).
9. BOQ conventions (decimals, thousands separator, net and gross bases, Arabic in Excel exports), and confidence levels and review statuses that match their QA habits.
