//! Rooms to an Excel sheet, laid out right to left like the office's own
//! take-off sheets. Totals are formulas, so a row changed by hand still adds up.

use std::path::Path;

use rust_xlsxwriter::{Format, FormatAlign, FormatBorder, Formula, Workbook, XlsxError};

use crate::{Found, Label};

/// Write the rooms and untagged spaces of `found` to `path`. `labels` are
/// the plan's tags, to name the ones that were not measured; `source` names
/// the drawing in the sheet's note.
pub fn write(found: &Found, labels: &[Label], source: &str, path: &Path) -> anyhow::Result<()> {
    let mut book = workbook(found, labels, source)?;
    book.save(path)?;
    Ok(())
}

/// The same sheet in memory.
pub fn to_bytes(found: &Found, labels: &[Label], source: &str) -> anyhow::Result<Vec<u8>> {
    Ok(workbook(found, labels, source)?.save_to_buffer()?)
}

fn workbook(found: &Found, labels: &[Label], source: &str) -> Result<Workbook, XlsxError> {
    let mut book = Workbook::new();
    let head = Format::new().set_bold().set_border_bottom(FormatBorder::Thin).set_align(FormatAlign::Center);
    let num = Format::new().set_num_format("#,##0.00");
    let total = Format::new().set_bold().set_border_top(FormatBorder::Thin).set_num_format("#,##0.00");
    let total_label = Format::new().set_bold().set_border_top(FormatBorder::Thin);

    let sheet = book.add_worksheet().set_name("الغرف")?;
    sheet.set_right_to_left(true);
    for (col, title) in ["رقم الغرفة", "اسم الغرفة", "المساحة (م²)", "المحيط (م)"].into_iter().enumerate()
    {
        sheet.write_string_with_format(0, col as u16, title, &head)?;
    }
    for (i, room) in found.rooms.iter().enumerate() {
        let row = i as u32 + 1;
        sheet.write_string(row, 0, &room.number)?;
        sheet.write_string(row, 1, &room.name)?;
        sheet.write_number_with_format(row, 2, room.area_m2, &num)?;
        sheet.write_number_with_format(row, 3, room.perimeter_m, &num)?;
    }
    let last = found.rooms.len() as u32 + 1;
    sheet.write_string_with_format(last, 0, "الإجمالي", &total_label)?;
    sheet.write_string_with_format(last, 1, "", &total_label)?;
    let sum = |col: &str, value: f64| Formula::new(format!("=SUM({col}2:{col}{last})")).set_result(format!("{value}"));
    let perimeters: f64 = found.rooms.iter().map(|r| r.perimeter_m).sum();
    sheet.write_formula_with_format(last, 2, sum("C", found.total_m2()), &total)?;
    sheet.write_formula_with_format(last, 3, sum("D", perimeters), &total)?;
    sheet.write_string(
        last + 2,
        0,
        format!("المساحة داخل الجدران حتى خطوطها، ولا تُخصم الأعمدة داخل الغرفة. المصدر: {source} (Etqan Toolkit)"),
    )?;
    // Tags with no closed outline around them: said, never dropped.
    let open: Vec<&str> = found.open_tags.iter().filter_map(|&i| labels.get(i)).map(|l| l.text.trim()).collect();
    if !open.is_empty() {
        sheet.write_string(last + 3, 0, format!("لم تُقَس هذه الغرف لأن حدودها غير مغلقة: {}", open.join("، ")))?;
    }
    sheet.set_column_width(0, 12)?;
    sheet.set_column_width(1, 34)?;
    sheet.set_column_width(2, 14)?;
    sheet.set_column_width(3, 12)?;
    sheet.set_freeze_panes(1, 0)?;

    if !found.untagged.is_empty() {
        let sheet = book.add_worksheet().set_name("مساحات بلا اسم")?;
        sheet.set_right_to_left(true);
        sheet.write_string_with_format(0, 0, "#", &head)?;
        sheet.write_string_with_format(0, 1, "المساحة (م²)", &head)?;
        for (i, space) in found.untagged.iter().enumerate() {
            sheet.write_number(i as u32 + 1, 0, i as f64 + 1.0)?;
            sheet.write_number_with_format(i as u32 + 1, 1, space.area_m2, &num)?;
        }
        sheet.set_column_width(1, 14)?;
    }
    Ok(book)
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
    }
}
