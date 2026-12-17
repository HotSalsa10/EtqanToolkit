# 0007: The office's item list and a bill to price

Status: accepted, 11 Dec 2026 (M5). The screens are DESIGN §5.2f.

## What we found

- **What the office hands in.** Its own bill: six columns (number, description, quantity, unit, price, amount), sections with subtotals, a grand total and VAT. Every project starts from a copy of an earlier bill. M2's workbook listed only the measured items, so the engineer retyped each quantity into the office's file.
- **What tells an item from a heading.** Three copies of D01's bill differ in numbering, merged cells and styles. In all three a row with a unit is an item and a row without one is a heading or a clause.
- **Where prices come from.** They are typed in Excel after the take-off, and the take-off is exported again each time the drawing changes. A bill that loses its prices at the second export is not used twice.

## Decision

1. **The item list lives in the room setup** (`Setup.item_list: Option<Arc<ItemList>>`), so it is saved, undone and carried to another drawing with the room types. Opening a setup as "Room types only" also takes its list when the drawing has none.
2. **A finish is bound to an item by its number and the kind of its unit**, never by its words or its row: rows move when the list changes, and one number written two ways is one line. A finish whose number isn't in the list is measured all the same and listed under the extra items.
3. **The workbook is read in-house**, on `zip` and `roxmltree` (both already compiled into the app through other crates): cell values, formulas with their saved results, merged ranges, sheet names and custom properties. No styles are read.
4. **How the office's workbook is read as an item list** (`crates/rooms/src/import.rs`). What makes a row an item is its unit. Numbers, merged cells and styles vary from copy to copy of the same bill, so nothing is read from fonts, fills or borders.

   What makes a row an item is its unit. Numbers, merged cells and styles vary from copy to copy of the same bill, so nothing is read from fonts, fills or borders.

   1. **The sheet.** The first sheet whose first 200 rows have a unit heading and a description heading in one row (or on two rows, the unit's under a group heading). A sheet that can't be read is left out and named; a sheet with headings and no row with a unit (a cover, a summary) doesn't hide a bill on a later sheet. A bill this app exported is refused: the list comes from the office's own workbook.
   2. **The headings.** Compared folded (as searches fold text), without a trailing ":" or "." or a bracketed part, so "سعر الوحدة (ريال):" is "سعر الوحدة". A heading typed in two languages in one cell ("الوحدة / Unit", or one over the other) is the part the app knows.
      - Unit: الوحدة, وحدة, وحدة القياس. Description: وصف البند, الوصف, البيان, بيان الأعمال, وصف الأعمال, المواصفات. Quantity: الكمية, كمية. Price: السعر, سعر الوحدة, سعر, الفئة.
      - Number: رقم البند first, then البند, رقم, الرقم, No, and last the serials (م, ت, مسلسل, التسلسل, ر.م, #). Of the columns headed as numbers, one that holds numbers in most rows with a unit comes before one that doesn't, and a column with a levelled number (4-1) anywhere under it numbers the items however many of its cells are empty.
      - "البند" beside a description heading, over names ("الوزرات"), is the names' column: the name is read in front of the description, on its own line.
      - "البند" with no description heading: merged over the number and the description when the next column has no heading; the descriptions' column when words are under it (a list without numbers if no other column has them); both in one when each cell is "1-1 لياسة داخلية". Numbers under it beside a heading the app doesn't know: refused, not guessed.
   3. **Above the headings.** The project's lines as the office types them: a label in the number's column and its value in the description's. Only in a sheet with no line typed so: a label with its value in the next cell, or "label: value" in one cell. Text holding "اجمالي" is the total's label; other words alone are the band. A date beside a label (a stored number that is a day between 2000 and 2100) is left empty and named: styles aren't read, so it can't be printed as a date.
   4. **Each row under the headings.**
      - A unit is a cell with a letter; a dash or a number in the unit's column is none.
      - A lump sum typed across the quantity's and the unit's cells is read from the quantity's cell (when that column is right before the unit's): a unit the app knows, or any word in a row with a number or a price. Words beside a signature are neither.
      - A row with nothing in its own cells: words in a cell between the table's first column and the number's (a row merged across the table, with a serial column first) are read as the row; else a total's label in any other cell; else the row is passed over.
      - Headings typed again at the top of a printed page are passed over, on one row or two, in the same words or others; so is a price's second heading row ("إفرادي | إجمالي") and the row of the columns' own numbers ("(1) (2) (3)") straight under them.
      - A number typed with spaces is the same number ("4 - 1"). Direction marks and zero-width characters pasted from Word or a PDF are dropped.
      - Totals, subtotals, VAT rows and a page's carried sums are told by their words (الإجمالي…, المجموع, المبلغ الإجمالي, Total, ضريبة القيمة المضافة 15%, ما قبله, منقول, يرحل) and never become rows.
   5. **Where the list ends.** At the first total at or after its last item. An item is a row with a unit and a number, a unit the app knows, or a price above zero; a unit-less row numbered under a number seen above ("11-1" under "11") counts too. What comes after (a summary of sections, notes, a payment schedule, signatures) is no part of the list. Two notices say what was left out when it may matter: whole numbers that carry the numbering on, or rows with a unit and words that a total comes under.
   6. **What each row is.**
      - A unit: an item, with its price when the workbook has one above zero.
      - No unit and a whole number: a section. Its title is the first line of its text; the rest is a clause.
      - No unit and a levelled number: a sub-heading when its text is one line of at most 80 characters, else a clause.
      - No unit and no number: a clause.
      - **A numbered row merged across the table** ("1- أعمال اللياسة") is a section when its own numbers follow it (1-1…), and a note kept as typed when they don't ("1- السعر يشمل المونة"). Of two with one number over the same rows, the lower is the note when it counts on from the merged row above it and the section when it starts again; the upper is the note when it counts on by one from the merged row right above it. Where the items aren't numbered under their sections (a serial, letters, no numbers), it is the section when it stands over items, alone or first of a run that starts again, with a number above the last section's and a title no longer than a sub-heading.
   7. **What the engineer is told** (`ListIssue`, shown under the list's line and in the import's notification): a section or item number used twice, or two that read alike; sub-headings with nothing numbered under them (an item that lost its unit); what was left out after the total; an item without a number, or with one the app doesn't read; a number Excel stored as a date (five digits); a unit the app doesn't know, once per spelling with its rows; a date beside a header label; another sheet with bill columns; a sheet that couldn't be read. Each says what to change in the office's file.
   8. **Units, however written** (`unit_kind`): areas (م2, م², متر مربع, بالمتر المربع, M2), lengths (م.ط, م/ط, ط.م, متر طولي, م, ML), counts (عدد, بالعدد, حبة, قطعة), lump sums (مقطوعية, بالمقطوع, مبلغ مقطوع, LS, Lump Sum), volumes (م3, متر مكعب). Dots, slashes and tatweel are ignored and the article is dropped from each word. Any other unit is kept as written and can't be measured by the app.
5. **The bill is laid out as the office's** (`bill.rs`, written by `xlsx.rs`): six columns; the project's lines and the floor above the headings; a general-items block of typed rows; every list row in place, measured or not; measured items the list hasn't, under their own heading; a subtotal per section (`SUBTOTAL`, so the grand total adds the column once); amounts as `ROUND(N(quantity)*N(price),2)`; VAT rows after the grand total; A4, one page wide, printed down to the source line. Notes for the engineer sit below the printed area. Quantities show 2 decimals and are rounded in the bill, where the office rounds them.
6. **Each measured quantity is shown its working.** The second sheet has a block per item: its rooms, what was measured, the height, and a total. The bill's quantity is a formula on that total. This replaces ADR-0006 decision 6's `SUMPRODUCT`/`EXACT` rows.
7. **Prices are typed in Excel and the app keeps them** (`previous.rs`).
   - **What is kept** when an export replaces one of the app's bills: prices, the quantities typed for items the app doesn't measure, the general items, the VAT rate and the project's lines. A row is known by its number and the kind of its unit, or by its words when it has no number. The take-off sheet is written anew.
   - **Guards.** The workbook records its drawing and where its rooms were measured. A bill of another drawing gives nothing. A bill of another part of the drawing (the two areas share less than half of the smaller) gives its prices only, so one floor's typed quantities never land in another's.
   - **Nothing is lost in silence.** The file being replaced is copied to the app's backups folder first (the newest 50 are kept); if the copy can't be made, nothing is written. A typed quantity that a measured one replaces, and a typed row that matches no row of the new bill, are named in the notification and in the bill's notes.
   - **Floors.** The app remembers, with the drawing, each exported bill's floor name, area and file (the newest 20). Exporting a floor again starts from its name and file. A new file starts from the drawing's last bill, under the same guards.
   - The command line keeps typed values the same way, without a copy and without a date.

## Evidence

- **D01, ground floor** (private done test, also exported twice): item 4-1 at a price of 10 comes to 13,075.90; the grand total to 13,325.90; VAT to 1,998.89; the total with VAT to 15,324.79. The second export reads the first and comes to the same figures.
- **The reader and the layout** were checked by opening the written workbook in a spreadsheet engine: formulas recalculate to the saved results.
- **The office's own lists.** Three copies of D01's bill (private) read as spec §2.4 says: 12 sections with 3 / 8 / 7 sub-headings, 19 / 19 / 20 clauses, 77 / 58 / 58 items, 0 / 1 / 2 notices. Through every rework the three read byte for byte the same (the JSON of `etk items --json`).
- **Other offices' layouts.** No second office's file was at hand, so four review rounds wrote about 900 workbooks in the styles offices use (ministry forms with a serial and carried pages, quotations without numbers, trade lists, names beside specifications, headings in two languages or on two rows, lump sums typed across cells) and checked each reading. Every rule above has a test named for it in import.rs.
- **Self-check.** 332 one-line changes to the rules and the reader (a word dropped from a list, a condition removed, a limit moved by one), each of which must make a test fail.

## Known gaps

- Deleting a section's heading row shows `#REF!` in its subtotal.
- A subtotal the engineer types with `SUM` is counted twice by the grand total.
- Sorting the take-off sheet scrambles its blocks.
- Row heights rely on Excel fitting wrapped text.
- Formulas in kept rows that refer to other rows are kept as written.
- Rows the engineer adds inside a take-off block are not kept: that sheet is written anew, and the bill's notes say so.
- Typed rows that match no row of the new bill are named, not moved into the general items.
- A bill opened in Excel can't be replaced: the export says to close it and export again.
- Builds before 0.2.0 drop the item list from a setup they save; install 0.2.0 everywhere at once.
- Letters in item numbers ("4-1-أ", "E-01") aren't part of the number: such an item is listed and priced, and told as "number not read", but a finish can't be bound to it by number.
- A section titled without a number ("أولاً: أعمال اللياسة") with numbered notes between it and items numbered 1-1…: the note numbered 1 reads as the section.
- A lone numbered note typed across the table directly over items that aren't numbered under sections reads as their section: it can't be told from a title.
- A last section typed without units or numbers after a subtotal at the side isn't read.
- A unit-less row numbered under a number seen above, typed after the grand total, extends the list.
- Numbered notes in merged rows after the total, when the list is cut later than they are, read as sections; the "appears twice" notice names them.
- A tatweel typed for a dash in a number isn't read as one.
- Dates aren't rendered: no styles are read. A date beside a header label is left empty with a notice.
- A band with its translation in the next cell, in a sheet with no line typed the office's way, reads as a project line.
- Reader: UTF-16 parts read as damaged; a cell without a reference after a dropped empty one takes the wrong column; time offsets in ISO date cells are ignored; a hand-built file with thousands of namespace declarations reads slowly.

## Update, 17 Dec 2026: what the engineer changes by hand survives an export

A review of the branch found three ways a bill written again lost what was typed in the one it replaces, without a word:

- **A quantity formula changed by hand.** Any quantity formula naming the take-off sheet was taken for the app's own and dropped, so `=ROUND('…'!$I$5,2)*1.05` (waste added) went unnoticed. Now only the app's own formula is, however Excel spaces or anchors it. Changed in any other way it is the engineer's: kept where the app doesn't measure the item, and named in the notes where it does and the formula comes back. Kept, it is the number it gave, not the formula, since the take-off sheet is written again and its rows are other items' now.
- **An amount typed over the formula.** With no quantity or price on its row (a lump sum on a general item), it was read as nothing and came back as 0. Now it is kept as one at that price, so the amount stays and the formula is back. And any amount typed over the formula turns red, not only one that differs from quantity × price: the red rule adds `NOT(ISFORMULA(F))`.
- **Rows that share a key.** Rows were known by the number as finishes match it, so 7-1-أ and 7-1-ب were both 7-1, and rows numbered with a mark ("-", "أ") were all that mark: the first one's price went to all. Now a row's number keeps its letters, and a mark is taken with the row's words. The office's list has neither (its two "-" rows are clauses, with no price), but a row the engineer adds may.

Not changed: two rows of the list with the very same number still share what was typed on the first; the office's list has none.

## Update, 17 Dec 2026: the export says when it couldn't read the old bill

- An old file that can't be read (a password, damage) was replaced without a word about what was typed in it. Now the note says "The old file couldn't be read: <why>. Nothing typed in it was kept." with "Show old copy".
- A new file took prices only from the newest remembered bill; deleted or offline, nothing was carried. Now it takes them from the newest that can still be read.
- A floor's file is the newest bill of that place under that floor's name, not the newest of the place only when its name matches.
- Enter on "Import item list…" in the export dialog imports, as clicking it does; it exported.
- Not changed: the note after importing a list judges the finishes by what is measured, so before detection it says nothing of them (the Room types tab does).
