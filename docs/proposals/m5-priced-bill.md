# M5 proposal: one plan per Ctrl+R, and a bill you can price

Status: **proposed 9 Dec 2026; §3 built** on the branch `m5-priced-bill` (ADR-0005, M5 update). M5 is to be built before the next office visit. This file goes when M5 is done.
Evidence: the 8 Dec office trial and its fix plan; a read of the office's bill workbooks (D01's, and two copies from another project, called B02 here); three designs scored by three judges and checked against the code and the libraries. All kept outside the repo.

## 1. Why

At the 8 Dec trial, on D01's first floor:

- **The bill isn't the office's.** The engineer asked for a unit price and a total column, and for بنود عامة, and pointed to the office's own Excel as the example. Today's bill lists the measured items only: no prices, sections, totals or print setup. Every floor exports to the same file name.
- **Rooms were counted twice.** Ctrl+R measures everything in view. After the panel opened, the engineer zoomed out and measured again: 27 rooms, 1,410.63 m², with ten rooms of the next copy listed twice, instead of 13 rooms, 1,014.33 m². The trial fixes warn about repeated numbers; they don't prevent the double count.
- **Items are free text.** "4-1 بلاط" and "4-1 بلاط تيرازو" make two lines in the bill, and nothing ties a finish to the office's numbering.
- **Walls changed with the view.** F-01 read 148.40 to 150.80 m of wall in different views. Fixed (§3).

**Primary task:** hand in the office's own bill for one floor, priced. **Object:** the bill, and the office's item list it follows.

## 2. Scope (one milestone, about 2 weeks)

1. Walls the same in any view (§3). Built.
2. The priced bill, first without an item list (§4). **First ship point:** a Windows build whose bill has unit prices, totals, بنود عامة, VAT and A4 printing.
3. One plan per Ctrl+R, and a box for anything else (§5).
4. The office's item list: import, and picking items for finishes (§6). **Second ship point:** the CLI makes D01's priced bill from the office's own list.
5. One export dialog, and typed work kept when exporting again (§7).
6. Done test (§8).

Not in M5:
- a building workbook gathering the floors' bills, and a summary sheet of section totals;
- prices typed or stored in the app, and a price library;
- counting doors and windows from blocks for counted items (عدد);
- items worked out from others (paint = plaster − claddings);
- a logo in the header;
- picking a floor from a list instead of zooming (fix plan, later).

## 3. Walls the same in any view (built 9 Dec)

- A room now reads the same walls, within about a millimetre, in every view and every copy: F-01 reads 148.40 m in all seven views, and D01, D02 and D03, three drawings of one building, agree.
- How: drawing points go on a 1 µm lattice tied to the drawing, all geometry runs on one integer grid, slivers and spikes under 1 mm² are taken off, and openings close between their drawn ends. A pilaster drawn exactly 0.6 m thick, the fill's limit, is always filled. ADR-0005's M5 update has the evidence.
- Cost: whole sheets got slower (all of D01: 5 → 17 s). §5 keeps whole sheets out of Ctrl+R.

## 4. The priced bill

The office's bill, filled in. The workbook's sheets: **جدول الكميات** (the bill), **حصر الكميات** (take-off blocks, replacing التفصيل), **الغرف** and **مساحات بلا اسم** as now.

**The bill, top to bottom** (right to left; columns A–F):

| Rows | A البند | B وصف البند | C الكمية | D الوحدة | E سعر الوحدة | F الإجمالي |
|---|---|---|---|---|---|---|
| header | المشروع / … الدور / | project, site, stage, floor | | | | |
| total | | إجمالي تكلفة الأعمال المعمارية: | **total before VAT** | | | |
| headings | البند | وصف البند | الكمية | الوحدة | سعر الوحدة | الإجمالي |
| general block | | بنود عامة, three typed rows, its total | typed | typed | typed | amount |
| each section | 4 | its title, its clauses word for word | | | | |
| measured item | 4-1 | description | formula → take-off | م2 | typed | amount |
| other item | 7-1-1 | description | typed (blank) | عدد | typed | amount |
| section total | | إجمالي + title | | | | subtotal |
| extras | | بنود مقاسة خارج قائمة البنود (only if needed) | formula | | typed | amount |
| grand total, VAT | | the total; ضريبة القيمة المضافة; the total with VAT | | | 15% | |

- **Look.** The office's widths, Arial, borders and fills, from the workbook's theme colours.
- **Formulas that keep adding up:**
  - an amount is `ROUND(N(C)*N(E),2)`, so "-" or "مشمول" typed as a quantity or price gives 0, never `#VALUE!`;
  - section totals and the grand total are `SUBTOTAL(9, from the heading to the row above)`: a row inserted anywhere is counted, even right above a total; a deleted row leaves no `#REF!`; nested totals aren't counted twice;
  - an amount that doesn't match its quantity × price (a row inserted without the formula, or an amount typed over) is coloured.
- **Rounding.** The bill rounds quantities and amounts to 2 decimals, so the printed figures add up to the halala; the take-off sheet keeps full precision. A price of 10 on D01's 4-1 (1,307.588 m²) gives 13,075.90, not the fix plan's 13,075.88. An exception to DESIGN §4.4.
- **Items the app doesn't measure** get their row with a blank quantity to type. Counts and lump sums stay blank: on a bill per floor, a prefilled 1 would charge a building-wide lump sum once per floor.
- **VAT.** Two rows after the grand total, with 15% in a cell. They can be deleted, and a re-export remembers it.
- **Printing.** A4 portrait, one page wide, the headings repeated, and a footer with the date, "صفحة n من m", the project and the floor. It opens in page-break preview with the headings frozen and the cursor on the first price.
- **Notes.** Printed: how quantities were measured and rounded, the source (drawing, floor, item list, app version, date), and the repeated-numbers warning. Not printed (below the print area): the engineer's checks, such as rooms without a type, spaces without a tag and items not in the list.
- **Traceability.** Each measured quantity refers to its block in حصر الكميات: one row per room with count, length, area, height and quantity, then the block's total. Go to precedents (Ctrl+[ in Excel) jumps from a quantity to its rooms.
- **Without an item list:** the same layout, with one row per measured item and no sections.

## 5. One plan per Ctrl+R

- **What the engineer sees.** Ctrl+R measures the plan in the middle of the screen. Other plans in view are left out, and the Rooms panel says so: "Measured the plan in the middle of the view; 2 other plans in view were left out." The measured area stays outlined, as since the trial fixes.
- **When it picks wrong.** Rooms > Measure a box… (Ctrl+Shift+R): drag a box round a floor, or several; everything in the box is measured, as Ctrl+R does today.
- **How plans are told apart.** Plans on a sheet stand apart, with empty strips between them. The wall lines reaching into the view are split at strips with no wall line across them, then each part again, until no strip is left: the recursive XY cut that page layout analysis uses to split a page into columns. Inside one plan the walls join up, so no strip crosses it. The part whose tags lie nearest the middle of the screen is measured.
  - A strip is at least 10 times the height of the texts in view (their median), so it follows the drawing's own lettering in any unit: 2.2 m on D01's floors, 1.5–6.5 m across its sheet.
  - A line across more than half a part, such as a frame or a long stray line, doesn't hold the part together: it is left out of that cut and the parts after it.
  - Tried on D01–D13 before building: all 85 plans found give the same rooms measured alone as with the whole sheet in view, and a plan cut out again stays whole.
  - Plans closer than about 10 text heights stay one part: two of D09's, 39 × 106 m together. Ctrl+Shift+R is the way round.
- **Cheap.** It runs on the lines before anything is measured, so a zoomed-out sheet costs the time of one plan.
- **CLI.** `etk rooms` measures the plan in the middle of `--view`; `--all` measures everything in it, as today.
- **Done when:** the zoomed-out view that gave 27 rooms gives 13 rooms, 1,014.34 m², and every one-plan view on D01–D13 gives the same rooms as before.

## 6. The office's item list

- **Import.** Rooms > Import item list… reads the office's bill workbook (.xlsx) into the drawing's room setup: sections, sub-headings, clauses and items, word for word. It is one Ctrl+Z step, travels in room setup files, and the CLI reads it with `--setup` or `--items`. The reader uses the zip and XML crates already in the app; no new crate is compiled.
  - D01's bill: 12 sections, 3 sub-headings, 19 clauses and 77 items, with no issues.
  - B02's two copies import too, with their issues listed in the Issues tab: a section numbered twice, and headings with nothing under them.
- **Rules.** The heading row is found by its words (البند, وصف البند, الوحدة). Below it, a row with a unit is an item, a whole number is a section, a short numbered line is a sub-heading, and anything else is a clause.
- **Errors say what to do.** An old .xls, a password, a file that isn't a workbook, or no heading row each get a sentence with the fix ("In Excel, save it as .xlsx and import that."). A bill the app exported is refused.
- **Binding.** A finish binds to an item by its number: "4-1", "٤-١" and "4.1" read alike. One number written two ways is one line, with a note. Nothing measured goes unpriced:
  - a number not in the list goes at the end of its section;
  - a sub-heading's number, a unit that doesn't fit (an area item measured as a length) or no number goes under "بنود مقاسة خارج قائمة البنود";
  - a line under the item field says why.
- **Picking.** The finish's item field gets a search list of the list's measurable items (area and length items; 39 on D01), grouped by section. "تيرازو" or "4-1" both find 4-1. The field still takes free text.
  - A pick writes "4-1 " and the description's first line. It sets the measure from the item's unit and words (ceiling, walls, floor), and the wall height from the same item elsewhere, else the most used. Ctrl+Z undoes the whole pick.
  - Measures the unit doesn't allow are disabled in the menu, with a line saying why ("Item 4-1 is in م2").

## 7. Export

- **One dialog,** Export to Excel (Ctrl+Shift+E):
  - the floor, optional: it goes in the header, the footer and the file name ("D01 quantities الأرضي.xlsx");
  - a checklist (DESIGN §8): rooms without a type, spaces without a tag, repeated room numbers, items written two ways or not in the list, items left to type.

  It replaces the repeated-numbers dialog: one dialog, never two (DESIGN §6.5). When numbers repeat, Cancel is the default.
- **Typed work survives a re-export.** Exporting again over the app's bill keeps the prices, typed quantities, header, general rows and VAT choice, matched by item number, never by row. Typed quantities are kept only for the same part of the same drawing, so one floor's counts never land in another's bill.
- **Nothing is lost.** The replaced file is copied to the app's data folder first (the 50 newest are kept), and the new one is written beside it, then renamed over it.
- **The notification** has Open, and Show in folder.

## 8. Done test

- **Automated (public, synthetic):** an item list and rooms whose 4-1 floors sum to 1,307.588 m². A price of 10 on 4-1 gives 13,075.90 in its row and in its section's total. With 2 × 100 on 7-1-1 and a general row of 1 × 50, the grand total is 13,325.90, VAT 1,998.89 and the total with VAT 15,324.79. Exporting again over the file gives the same figures.
- **Private:** D01's bill imports as 12 / 3 / 19 / 77 with no issues, and B02's copies with theirs. D01's ground floor, with the office's list, gives the same figures as above, and the quantities match today's.
- **Human (the fix plan's test):** an engineer goes from D01's opening screen to a priced, printed floor-1 bill without help:
  1. import the office's bill;
  2. pick items for a new room type;
  3. export floor 1 with its name;
  4. type prices and counts, and print on A4;
  5. change a type, export again, and find the prices and counts still there.

## 9. Decisions made without the office

The fix plan's questions 2, 3 and 5 are still open. Each default below works whatever the answer:

| Question | Default in M5 | Why it is safe |
|---|---|---|
| Which rows are بنود عامة: the clauses at the start of a section, the items the app doesn't measure, or general conditions before item 1? | All three: clauses print in place, every item gets its row, and a بنود عامة block sits on top. | Each reading finds its rows; the block can be deleted without breaking a total. |
| Where do unit prices come from? | Typed in Excel, kept across re-exports; taken from the office's workbook when it has prices. | A tender leaves them empty and prints "-"; an estimate is typed once. |
| One Excel per floor or per building? | Per Ctrl+R, usually a floor, named in the dialog. | Measuring a whole building gives one bill; a building workbook is parked. |
| A VAT line? | Yes: 15% in a cell, after the total. | Two rows to delete, and the deletion is remembered. |

## 10. Order of work

Each step is a commit that passes on its own.

1. Bind finishes by item number, with the checks.
2. Keep the item list in the room setup (version 0.2.0, so builds can be told apart).
3. Lay out the bill (rows, formulas, notes), without Excel.
4. Write it to Excel, with the take-off blocks and print setup. **First ship point.**
5. One plan per Ctrl+R, and the box.
6. Read .xlsx cells.
7. Import the item list in the CLI. **Second ship point.**
8. Import in the app.
9. Pick items from the list.
10. The export dialog.
11. Keep typed work, with backups.
12. DESIGN.md §5.2f, ADR-0007 (the item list and the bill), and ADR-0006 decision 6 superseded.

**Cut line,** in this order, to M6: guessing the measure from the item's words; remembering floor names; keeping rows the engineer added inside take-off blocks.
