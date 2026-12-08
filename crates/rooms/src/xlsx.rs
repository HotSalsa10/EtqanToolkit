//! Rooms to an Excel sheet, laid out right to left like the office's own
//! take-off sheets. Totals are formulas, so a row changed by hand still adds up.

use std::path::Path;

use rust_xlsxwriter::{Format, FormatAlign, FormatBorder, Formula, Workbook, Worksheet, XlsxError};

use crate::boq::{Measure, Setup, TakeOff};
use crate::{Found, Label};

/// Write the rooms and untagged spaces of `found` to `path`. `labels` are
/// the plan's tags, to name the ones that were not measured; `source` names
/// the drawing in the sheet's note.
pub fn write(found: &Found, labels: &[Label], source: &str, path: &Path) -> anyhow::Result<()> {
    let mut book = workbook(found, labels, source, None)?;
    book.save(path)?;
    Ok(())
}

/// The same sheet in memory.
pub fn to_bytes(found: &Found, labels: &[Label], source: &str) -> anyhow::Result<Vec<u8>> {
    Ok(workbook(found, labels, source, None)?.save_to_buffer()?)
}

/// The bill of quantities of `found` with `setup`: one row per item, then
/// each room's share and how it was measured, then the rooms.
pub fn write_boq(found: &Found, labels: &[Label], setup: &Setup, source: &str, path: &Path) -> anyhow::Result<()> {
    let mut book = workbook(found, labels, source, Some(setup))?;
    book.save(path)?;
    Ok(())
}

/// The same workbook in memory.
pub fn boq_to_bytes(found: &Found, labels: &[Label], setup: &Setup, source: &str) -> anyhow::Result<Vec<u8>> {
    Ok(workbook(found, labels, source, Some(setup))?.save_to_buffer()?)
}

struct Formats {
    head: Format,
    num: Format,
    total: Format,
    total_label: Format,
    note: Format,
    warning: Format,
}

const BOQ_SHEET: &str = "جدول الكميات";
const PARTS_SHEET: &str = "التفصيل";

fn workbook(found: &Found, labels: &[Label], source: &str, setup: Option<&Setup>) -> Result<Workbook, XlsxError> {
    let mut book = Workbook::new();
    let f = Formats {
        head: Format::new().set_bold().set_border_bottom(FormatBorder::Thin).set_align(FormatAlign::Center),
        num: Format::new().set_num_format("#,##0.00"),
        total: Format::new().set_bold().set_border_top(FormatBorder::Thin).set_num_format("#,##0.00"),
        total_label: Format::new().set_bold().set_border_top(FormatBorder::Thin),
        note: Format::new().set_text_wrap().set_align(FormatAlign::Top),
        warning: Format::new().set_text_wrap().set_align(FormatAlign::Top).set_bold(),
    };
    // Room numbers found more than once: the first note on each sheet.
    let repeats = repeats_note(found, labels, setup);
    if let Some(setup) = setup {
        let take = crate::boq::take_off(found, setup);
        boq_sheets(&mut book, found, repeats.as_deref(), &take, source, &f)?;
    }
    let (num, total, total_label) = (&f.num, &f.total, &f.total_label);

    let sheet = book.add_worksheet().set_name("الغرف")?;
    sheet.set_right_to_left(true);
    let mut titles = vec!["رقم الغرفة", "اسم الغرفة", "المساحة (م²)", "المحيط (م)"];
    if setup.is_some() {
        titles.extend(["طول الجدران (م)", "النوع"]);
    }
    for (col, title) in titles.into_iter().enumerate() {
        sheet.write_string_with_format(0, col as u16, title, &f.head)?;
    }
    for (i, room) in found.rooms.iter().enumerate() {
        let row = i as u32 + 1;
        sheet.write_string(row, 0, &room.number)?;
        sheet.write_string(row, 1, &room.name)?;
        sheet.write_number_with_format(row, 2, room.area_m2, num)?;
        sheet.write_number_with_format(row, 3, room.perimeter_m, num)?;
        if let Some(setup) = setup {
            sheet.write_number_with_format(row, 4, room.wall_m, num)?;
            sheet.write_string(row, 5, setup.type_of(room).map_or("", |t| t.name.as_str()))?;
        }
    }
    let last = found.rooms.len() as u32 + 1;
    sheet.write_string_with_format(last, 0, "الإجمالي", total_label)?;
    sheet.write_string_with_format(last, 1, "", total_label)?;
    let sum = |col: &str, value: f64| Formula::new(format!("=SUM({col}2:{col}{last})")).set_result(format!("{value}"));
    let perimeters: f64 = found.rooms.iter().map(|r| r.perimeter_m).sum();
    sheet.write_formula_with_format(last, 2, sum("C", found.total_m2()), total)?;
    sheet.write_formula_with_format(last, 3, sum("D", perimeters), total)?;
    if setup.is_some() {
        let walls: f64 = found.rooms.iter().map(|r| r.wall_m).sum();
        sheet.write_formula_with_format(last, 4, sum("E", walls), total)?;
    }
    let widths = [12.0, 34.0, 14.0, 12.0, 14.0, 18.0];
    let widths = if setup.is_some() { &widths[..] } else { &widths[..4] };
    for (col, &width) in widths.iter().enumerate() {
        sheet.set_column_width(col as u16, width)?;
    }
    let mut notes = Vec::new();
    if let Some(text) = repeats.clone() {
        notes.push((text, &f.warning));
    }
    let basis =
        format!("المساحة داخل الجدران حتى خطوطها، ولا تُخصم الأعمدة داخل الغرفة. المصدر: {source} (Etqan Toolkit)");
    notes.push((basis, &f.note));
    if let Some(text) = open_note(found, labels) {
        notes.push((text, &f.note));
    }
    for (i, (text, format)) in notes.iter().enumerate() {
        note(sheet, last + 2 + i as u32, widths, text, format)?;
    }
    sheet.set_freeze_panes(1, 0)?;

    if !found.untagged.is_empty() {
        let sheet = book.add_worksheet().set_name("مساحات بلا اسم")?;
        sheet.set_right_to_left(true);
        sheet.write_string_with_format(0, 0, "#", &f.head)?;
        sheet.write_string_with_format(0, 1, "المساحة (م²)", &f.head)?;
        for (i, space) in found.untagged.iter().enumerate() {
            sheet.write_number(i as u32 + 1, 0, i as f64 + 1.0)?;
            sheet.write_number_with_format(i as u32 + 1, 1, space.area_m2, num)?;
        }
        sheet.set_column_width(1, 14)?;
    }
    Ok(book)
}

/// The warning for room numbers found more than once ([`crate::repeats`]),
/// which may be rooms counted twice.
fn repeats_note(found: &Found, labels: &[Label], setup: Option<&Setup>) -> Option<String> {
    let repeats = crate::repeats::repeated_numbers(found, labels, setup.map_or(&[], |s| &s.tags));
    let numbers: Vec<&str> = repeats.iter().map(|r| r.number.as_str()).collect();
    let list = crate::repeats::number_list(&numbers, " إلى ", "، ", "، ");
    let times = if repeats.iter().all(|r| r.times == 2) { "مرتين" } else { "أكثر من مرة" };
    match repeats.len() {
        0 => None,
        1 => Some(format!("تنبيه: ظهر رقم الغرفة {list} {times} عند القياس، فقد تكون الغرفة محسوبة {times}.")),
        _ => Some(format!("تنبيه: ظهرت أرقام الغرف {list} {times} عند القياس، فقد تكون بعض الغرف محسوبة {times}.")),
    }
}

/// A note under a table on `row`, across the table's columns (`widths`, in
/// characters) and wrapped, so it prints with the table instead of running
/// past its last column.
fn note(sheet: &mut Worksheet, row: u32, widths: &[f64], text: &str, format: &Format) -> Result<(), XlsxError> {
    sheet.merge_range(row, 0, row, widths.len() as u16 - 1, text, format)?;
    // Excel doesn't fit a merged row to its text: a line per row's width of
    // characters, with room to spare for wider letters.
    let lines = (text.chars().count() as f64 * 1.2 / widths.iter().sum::<f64>()).ceil().max(1.0);
    sheet.set_row_height(row, 15.0 * lines)?;
    Ok(())
}

/// The total of the item on row `r` of the items sheet: the per-room rows
/// up to `last` with exactly its text and unit.
fn item_total(last: u32, r: usize) -> String {
    let p = format!("'{PARTS_SHEET}'!");
    format!("=SUMPRODUCT(EXACT({p}$A$2:$A${last},A{r})*({p}$B$2:$B${last}=B{r})*{p}$H$2:$H${last})")
}

/// The items sheet and the per-room sheet it adds up. Each item's quantity
/// is a formula over its rows, and each row's over its length and height,
/// so the engineer can follow every number and change one by hand.
/// `repeats` warns of room numbers found more than once, first under the
/// items.
fn boq_sheets(
    book: &mut Workbook,
    found: &Found,
    repeats: Option<&str>,
    take: &TakeOff,
    source: &str,
    f: &Formats,
) -> Result<(), XlsxError> {
    // Rows: item, unit, room number, room name, measured as, length or area, height, quantity.
    let mut parts = Worksheet::new();
    parts.set_name(PARTS_SHEET)?;
    parts.set_right_to_left(true);
    let titles = ["البند", "الوحدة", "رقم الغرفة", "اسم الغرفة", "القياس", "المساحة أو الطول", "الارتفاع (م)", "الكمية"];
    for (col, title) in titles.into_iter().enumerate() {
        parts.write_string_with_format(0, col as u16, title, &f.head)?;
    }
    let mut row = 1u32;
    for line in &take.lines {
        for part in &line.parts {
            let room = &found.rooms[part.room];
            parts.write_string(row, 0, &line.item)?;
            parts.write_string(row, 1, line.unit)?;
            parts.write_string(row, 2, &room.number)?;
            parts.write_string(row, 3, &room.name)?;
            let r = row + 1;
            let (how, base, formula) = match part.measure {
                Measure::Floor => ("أرضية: المساحة", room.area_m2, format!("=F{r}")),
                Measure::Ceiling => ("سقف: المساحة", room.area_m2, format!("=F{r}")),
                Measure::Walls { height_m } => {
                    parts.write_number_with_format(row, 6, height_m, &f.num)?;
                    ("جدران: الطول × الارتفاع", room.wall_m, format!("=F{r}*G{r}"))
                }
                Measure::WallLength => ("طول الجدران", room.wall_m, format!("=F{r}")),
            };
            parts.write_string(row, 4, how)?;
            parts.write_number_with_format(row, 5, base, &f.num)?;
            parts.write_formula_with_format(
                row,
                7,
                Formula::new(formula).set_result(format!("{}", part.quantity)),
                &f.num,
            )?;
            row += 1;
        }
    }
    for (col, width) in [(0, 30), (1, 8), (2, 12), (3, 30), (4, 22), (5, 16), (6, 12), (7, 12)] {
        parts.set_column_width(col, width)?;
    }
    parts.set_freeze_panes(1, 0)?;

    let sheet = book.add_worksheet().set_name(BOQ_SHEET)?;
    sheet.set_right_to_left(true);
    for (col, title) in ["البند", "الوحدة", "الكمية"].into_iter().enumerate() {
        sheet.write_string_with_format(0, col as u16, title, &f.head)?;
    }
    // Each item adds up its rows below by exact text. Not SUMIFS: its
    // criteria read `*`, `?` and `~` as wildcards ("60*60" tiles) and fail
    // past 255 characters.
    let last = row;
    for (i, line) in take.lines.iter().enumerate() {
        let (row, r) = (i as u32 + 1, i + 2);
        sheet.write_string(row, 0, &line.item)?;
        sheet.write_string(row, 1, line.unit)?;
        let formula = item_total(last, r);
        sheet.write_formula_with_format(
            row,
            2,
            Formula::new(formula).set_result(format!("{}", line.quantity)),
            &f.num,
        )?;
    }
    let widths = [40.0, 8.0, 14.0];
    for (col, &width) in widths.iter().enumerate() {
        sheet.set_column_width(col as u16, width)?;
    }
    let mut notes = Vec::new();
    if let Some(text) = repeats {
        notes.push((text.to_string(), &f.warning));
    }
    let walls =
        format!("الجدران: محيط الغرفة ما عدا الحدود المرسومة يدويًا، دون خصم الأبواب. المصدر: {source} (Etqan Toolkit)");
    notes.push((walls, &f.note));
    if !take.untyped.is_empty() {
        let rooms = take.untyped_rooms(found);
        notes.push((format!("لم يُحدَّد نوع هذه الغرف فلم تدخل في أي بند: {}", rooms.join("، ")), &f.note));
    }
    for (i, (text, format)) in notes.iter().enumerate() {
        note(sheet, take.lines.len() as u32 + 2 + i as u32, &widths, text, format)?;
    }
    sheet.set_freeze_panes(1, 0)?;
    book.push_worksheet(parts);
    Ok(())
}

/// The rooms sheet's note on tags that weren't measured: said, never
/// dropped, with why.
fn open_note(found: &Found, labels: &[Label]) -> Option<String> {
    let open: Vec<&str> = found.open_tags.iter().filter_map(|&i| labels.get(i)).map(|l| l.text.trim()).collect();
    // Detection stopped at lines packed like hatching: only the engineer's
    // outlines were measured, and an outline isn't missing around these.
    let why = if found.crowded {
        "خطوط الجدران متراصة كالتهشير"
    } else {
        "حدودها غير مغلقة"
    };
    (!open.is_empty()).then(|| format!("لم تُقَس هذه الغرف لأن {why}: {}", open.join("، ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Room, Space};

    #[test]
    fn a_sheet_is_written() {
        let found = Found {
            rooms: vec![Room {
                number: "G-1".into(),
                name: "بهو".into(),
                outline: vec![],
                area_m2: 40.0,
                perimeter_m: 28.0,
                wall_m: 28.0,
                labels: vec![],
            }],
            untagged: vec![Space { outline: vec![], area_m2: 3.5 }],
            ..Found::default()
        };
        let labels = vec![Label { text: "مستودع".into(), at: [0.0, 0.0], height: 0.3 }];
        let found = Found { open_tags: vec![0], ..found };
        let bytes = to_bytes(&found, &labels, "D01").unwrap();
        // An xlsx is a zip file.
        assert_eq!(&bytes[..2], b"PK");
        assert_eq!(open_note(&found, &labels).unwrap(), "لم تُقَس هذه الغرف لأن حدودها غير مغلقة: مستودع");
        // Where detection stopped at hatching, the outline isn't to blame.
        let crowded = Found { crowded: true, ..found };
        assert_eq!(open_note(&crowded, &labels).unwrap(), "لم تُقَس هذه الغرف لأن خطوط الجدران متراصة كالتهشير: مستودع");
        assert_eq!(open_note(&Found::default(), &labels), None);
    }

    #[test]
    fn a_bill_of_quantities_is_written() {
        use crate::boq::{Finish, RoomType};
        let found = Found {
            rooms: vec![Room {
                number: "G-1".into(),
                name: "بهو".into(),
                outline: vec![],
                area_m2: 40.0,
                perimeter_m: 28.0,
                wall_m: 26.0,
                labels: vec![],
            }],
            ..Found::default()
        };
        let mut setup = Setup::default();
        setup.types.push(RoomType {
            name: "بهو".into(),
            finishes: vec![Finish { item: "1-1 لياسة".into(), measure: Measure::Walls { height_m: 4.0 } }],
        });
        setup.assign.insert("G-1".into(), "بهو".into());
        let bytes = boq_to_bytes(&found, &[], &setup, "D01").unwrap();
        assert_eq!(&bytes[..2], b"PK");
    }

    /// Every part of an xlsx as text, to look for what was written.
    fn xml(bytes: &[u8]) -> String {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut out = String::new();
        for i in 0..zip.len() {
            std::io::Read::read_to_string(&mut zip.by_index(i).unwrap(), &mut out).unwrap();
        }
        out
    }

    /// The text in `cell` ("A4") of the `sheet`th sheet, from 1, when it
    /// holds a string.
    fn cell_text(bytes: &[u8], sheet: usize, cell: &str) -> Option<String> {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut part = |name: &str| {
            let mut out = String::new();
            std::io::Read::read_to_string(&mut zip.by_name(name).unwrap(), &mut out).unwrap();
            out
        };
        let rows = part(&format!("xl/worksheets/sheet{sheet}.xml"));
        let strings = part("xl/sharedStrings.xml");
        let c = &rows[rows.find(&format!("<c r=\"{cell}\" "))?..];
        let c = &c[..c.find("</c>")?];
        if !c.contains(r#"t="s""#) {
            return None;
        }
        let i: usize = c[c.find("<v>")? + 3..c.find("</v>")?].parse().ok()?;
        let s = strings.split("<si>").nth(i + 1)?;
        let s = &s[s.find("<t")?..];
        Some(s[s.find('>')? + 1..s.find("</t>")?].to_string())
    }

    #[test]
    fn room_numbers_found_twice_are_noted_where_they_print() {
        use crate::boq::{Finish, RoomType, Tag};
        let room = |number: &str| Room {
            number: number.into(),
            name: String::new(),
            outline: vec![],
            area_m2: 10.0,
            perimeter_m: 14.0,
            wall_m: 14.0,
            labels: vec![],
        };
        let twice = Found { rooms: vec![room("F-01"), room("F-01")], ..Found::default() };
        let warning = "تنبيه: ظهر رقم الغرفة F-01 مرتين عند القياس، فقد تكون الغرفة محسوبة مرتين.";
        let bytes = to_bytes(&twice, &[], "D01").unwrap();
        // First under the total (row 4), across the table's four columns,
        // then the note on how areas are measured.
        assert_eq!(cell_text(&bytes, 1, "A6").as_deref(), Some(warning), "the rooms sheet says so first");
        assert!(cell_text(&bytes, 1, "A7").unwrap().starts_with("المساحة داخل الجدران"));
        let book = xml(&bytes);
        assert!(book.contains(r#"<mergeCell ref="A6:D6"/>"#), "the note spans the table");
        assert!(book.contains(r#"<mergeCell ref="A7:D7"/>"#));

        let once = Found { rooms: vec![room("F-01"), room("F-02")], ..Found::default() };
        assert!(!xml(&to_bytes(&once, &[], "D01").unwrap()).contains("تنبيه"), "no warning without repeats");

        // The bill of quantities says it first on its items sheet too.
        let mut setup = Setup::default();
        let finishes = vec![Finish { item: "4-1 بلاط".into(), measure: Measure::Floor }];
        setup.types.push(RoomType { name: "مستودع".into(), finishes });
        setup.assign.insert("F-01".into(), "مستودع".into());
        let bytes = boq_to_bytes(&twice, &[], &setup, "D01").unwrap();
        assert_eq!(cell_text(&bytes, 1, "A4").as_deref(), Some(warning), "under the one item");
        assert!(cell_text(&bytes, 1, "A5").unwrap().starts_with("الجدران:"), "then the note on walls");
        assert_eq!(cell_text(&bytes, 3, "A6").as_deref(), Some(warning), "and on the rooms sheet");
        let book = xml(&bytes);
        assert!(book.contains(r#"<mergeCell ref="A4:C4"/>"#), "across the items' three columns");
        assert!(book.contains(r#"<mergeCell ref="A6:F6"/>"#), "and the rooms' six");

        // A space the engineer tagged with the number the drawing writes
        // beside it, outside every closed outline, isn't another copy.
        let labels = [
            Label { text: "F-02".into(), at: [12.0, 1.5], height: 0.3 },
            Label { text: "F-02".into(), at: [5.75, 1.5], height: 0.3 },
        ];
        let tagged = Found { rooms: vec![room("F-01"), room("F-02")], open_tags: vec![0], ..Found::default() };
        assert!(xml(&to_bytes(&tagged, &labels, "D01").unwrap()).contains("تنبيه"), "read without their tag");
        setup.tags.push(Tag { number: "F-02".into(), name: String::new(), at: [5.75, 1.5] });
        assert!(!xml(&boq_to_bytes(&tagged, &labels, &setup, "D01").unwrap()).contains("تنبيه"));
    }

    #[test]
    fn item_totals_match_item_text_exactly() {
        use crate::boq::{Finish, RoomType};
        let p = format!("'{PARTS_SHEET}'!");
        assert_eq!(item_total(9, 2), format!("=SUMPRODUCT(EXACT({p}$A$2:$A$9,A2)*({p}$B$2:$B$9=B2)*{p}$H$2:$H$9)"));
        // A workbook with items whose text SUMIFS would read as wildcards,
        // to open in a spreadsheet app: ETK_BOQ_OUT=<file.xlsx>.
        let room = |number: &str| Room {
            number: number.into(),
            name: String::new(),
            outline: vec![],
            area_m2: 10.0,
            perimeter_m: 14.0,
            wall_m: 14.0,
            labels: vec![],
        };
        let found = Found { rooms: vec![room("G-1"), room("G-2")], ..Found::default() };
        let mut setup = Setup::default();
        for (name, item) in [("A", "4-2 Porcelain 60*60"), ("B", "4-2 Porcelain 60x60")] {
            let finishes = vec![Finish { item: item.into(), measure: Measure::Floor }];
            setup.types.push(RoomType { name: name.into(), finishes });
        }
        setup.assign.insert("G-1".into(), "A".into());
        setup.assign.insert("G-2".into(), "B".into());
        if let Some(out) = std::env::var_os("ETK_BOQ_OUT") {
            write_boq(&found, &[], &setup, "D01", std::path::Path::new(&out)).unwrap();
        }
    }
}
