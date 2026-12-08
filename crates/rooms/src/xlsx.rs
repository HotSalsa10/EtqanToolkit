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
    };
    if let Some(setup) = setup {
        let take = crate::boq::take_off(found, setup);
        boq_sheets(&mut book, found, &take, source, &f)?;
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
        sheet.set_column_width(4, 14)?;
        sheet.set_column_width(5, 18)?;
    }
    sheet.write_string(
        last + 2,
        0,
        format!("المساحة داخل الجدران حتى خطوطها، ولا تُخصم الأعمدة داخل الغرفة. المصدر: {source} (Etqan Toolkit)"),
    )?;
    if let Some(note) = open_note(found, labels) {
        sheet.write_string(last + 3, 0, note)?;
    }
    sheet.set_column_width(0, 12)?;
    sheet.set_column_width(1, 34)?;
    sheet.set_column_width(2, 14)?;
    sheet.set_column_width(3, 12)?;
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

/// The total of the item on row `r` of the items sheet: the per-room rows
/// up to `last` with exactly its text and unit.
fn item_total(last: u32, r: usize) -> String {
    let p = format!("'{PARTS_SHEET}'!");
    format!("=SUMPRODUCT(EXACT({p}$A$2:$A${last},A{r})*({p}$B$2:$B${last}=B{r})*{p}$H$2:$H${last})")
}

/// The items sheet and the per-room sheet it adds up. Each item's quantity
/// is a formula over its rows, and each row's over its length and height,
/// so the engineer can follow every number and change one by hand.
fn boq_sheets(book: &mut Workbook, found: &Found, take: &TakeOff, source: &str, f: &Formats) -> Result<(), XlsxError> {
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
    let mut note = take.lines.len() as u32 + 2;
    sheet.write_string(
        note,
        0,
        format!("الجدران: محيط الغرفة ما عدا الحدود المرسومة يدويًا، دون خصم الأبواب. المصدر: {source} (Etqan Toolkit)"),
    )?;
    if !take.untyped.is_empty() {
        note += 1;
        let rooms = take.untyped_rooms(found);
        sheet.write_string(note, 0, format!("لم يُحدَّد نوع هذه الغرف فلم تدخل في أي بند: {}", rooms.join("، ")))?;
    }
    sheet.set_column_width(0, 40)?;
    sheet.set_column_width(1, 8)?;
    sheet.set_column_width(2, 14)?;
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
