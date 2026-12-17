//! Rooms and bills of quantities to Excel, right to left like the office's
//! own sheets. With room types, the office's bill laid out by
//! [`crate::bill`], the take-off sheet its quantities come from, and the
//! rooms; without, the rooms alone. Totals are formulas, so a row changed by
//! hand still adds up.

use std::path::Path;

use rust_xlsxwriter::{
    Color, ConditionalFormatFormula, DocProperties, Format, FormatAlign, FormatBorder, Formula, Workbook, Worksheet,
    XlsxError,
};

use crate::bill::{self, Bill, Carried, Cell, HEADINGS_ROW, Kind, Options, Previous, Value, open_note, repeats_note};
use crate::boq::Setup;
use crate::repeats::Repeat;
use crate::rtl::rtl;
use crate::{Found, Label};

/// Write the rooms and untagged spaces of `found` to `path`. `labels` are
/// the plan's tags, to name the ones that were not measured; `repeats` are
/// the room numbers found more than once in the detection
/// ([`crate::repeats::repeated_numbers`]), noted first, as the Rooms panel
/// shows them; `source` names the drawing in the sheet's note.
pub fn write(found: &Found, labels: &[Label], repeats: &[Repeat], source: &str, path: &Path) -> anyhow::Result<()> {
    save(&mut rooms_book(found, labels, repeats, source)?, path)
}

/// The same sheet in memory.
pub fn to_bytes(found: &Found, labels: &[Label], repeats: &[Repeat], source: &str) -> anyhow::Result<Vec<u8>> {
    Ok(rooms_book(found, labels, repeats, source)?.save_to_buffer()?)
}

/// The priced bill of `found`'s rooms with `setup` ([`bill::lay_out`]), the
/// take-off sheet its quantities come from, and the rooms, to `path`.
/// `previous` is what was typed in the bill it replaces. The file is written
/// beside `path` and then moved over it, so a failed export never damages
/// the bill already there; one marked read-only is not replaced
/// ([`ReadOnly`]). Says what was kept of `previous`.
pub fn write_bill(
    found: &Found,
    labels: &[Label],
    setup: &Setup,
    previous: &Previous,
    options: &Options,
    path: &Path,
) -> anyhow::Result<Carried> {
    let (mut book, carried) = bill_book(found, labels, setup, previous, options)?;
    save(&mut book, path)?;
    Ok(carried)
}

/// The same workbook in memory.
pub fn bill_to_bytes(
    found: &Found,
    labels: &[Label],
    setup: &Setup,
    previous: &Previous,
    options: &Options,
) -> anyhow::Result<Vec<u8>> {
    Ok(bill_book(found, labels, setup, previous, options)?.0.save_to_buffer()?)
}

/// The custom document property a bill written here carries: how the app
/// knows its own bills, to keep what was typed in one and to refuse it as an
/// item list.
pub const OWN_BILL: &str = "Etqan Toolkit bill";

/// Why an export was refused: the file already at its path is marked
/// read-only. Someone protected it, so it is left as it is.
#[derive(Debug)]
pub struct ReadOnly;

impl std::fmt::Display for ReadOnly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the file is marked read-only")
    }
}

impl std::error::Error for ReadOnly {}

/// Save `book` to a temporary file beside `path`, then move it over `path`.
/// A read-only file there is not replaced ([`ReadOnly`]): moving a file over
/// it would succeed where writing into it is refused.
fn save(book: &mut Workbook, path: &Path) -> anyhow::Result<()> {
    if std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().readonly()) {
        return Err(ReadOnly.into());
    }
    let bytes = book.save_to_buffer()?;
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let temp = path.with_file_name(format!(".{name}.tmp"));
    let written = std::fs::write(&temp, bytes).and_then(|()| std::fs::rename(&temp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    Ok(written?)
}

fn rooms_book(found: &Found, labels: &[Label], repeats: &[Repeat], source: &str) -> Result<Workbook, XlsxError> {
    let mut book = Workbook::new();
    rooms_sheets(&mut book, found, labels, repeats, source, None)?;
    Ok(book)
}

fn bill_book(
    found: &Found,
    labels: &[Label],
    setup: &Setup,
    previous: &Previous,
    options: &Options,
) -> Result<(Workbook, Carried), XlsxError> {
    let bill = bill::lay_out(found, labels, setup, previous, options);
    let mut book = Workbook::new();
    book.set_properties(&properties(options, &bill.listed));
    bill_sheet(&mut book, &bill, options)?;
    take_off_sheet(&mut book, &bill)?;
    rooms_sheets(&mut book, found, labels, options.repeats, options.source, Some(setup))?;
    Ok((book, bill.carried))
}

/// What marks a workbook as one of the app's bills, and for what: carry-over
/// reads them back, and the import refuses such a file as an item list.
/// `listed` is what the item list gave for the header ([`Bill::listed`]).
fn properties(options: &Options, listed: &[String; 3]) -> DocProperties {
    let mut p =
        DocProperties::new().set_custom_property(OWN_BILL, "1").set_custom_property("Etqan drawing", options.source);
    if let Some([x0, y0, x1, y1]) = options.area {
        p = p.set_custom_property("Etqan area", format!("{x0},{y0},{x1},{y1}"));
    }
    if !options.floor.trim().is_empty() {
        p = p.set_custom_property("Etqan floor", options.floor.trim());
    }
    for (i, value) in listed.iter().enumerate().filter(|(_, value)| !value.is_empty()) {
        p = p.set_custom_property(format!("Etqan list header {}", i + 1), value);
    }
    p
}

const FONT: &str = "Arial";
/// Amounts: thousands, two decimals, and "-" for nothing.
const AMOUNT: &str = r#"_(* #,##0.00_);_(* \(#,##0.00\);_(* "-"??_);_(@_)"#;
/// The bill's column widths, A to F. C is wider than the office's 9.86, which
/// can't show "4,004.44" in Arial 14.
const WIDTHS: [f64; 6] = [12.71, 72.0, 13.0, 9.14, 15.43, 17.29];

/// The fill of the bill's column `col`, the office's own: theme colours, so
/// they follow the workbook's theme.
fn column_fill(col: u16) -> Color {
    match col {
        0 => Color::Theme(3, 2),
        1 => Color::Theme(2, 1),
        _ => Color::Theme(9, 1),
    }
}

/// Column `col`'s font, alignment and number format, which cells typed in it
/// later take too. No borders or fills: the bill's own cells have them, and
/// the notes below it are not part of the table.
fn column_format(col: u16) -> Format {
    let f = Format::new()
        .set_font_name(FONT)
        .set_font_size(if col <= 2 { 14 } else { 12 })
        .set_align(if col == 1 { FormatAlign::Right } else { FormatAlign::Center })
        .set_align(FormatAlign::Top)
        .set_text_wrap()
        .set_reading_direction(2);
    match col {
        0 | 3 => f.set_num_format("@"),
        4 => f.set_num_format("#,##0.00"),
        5 => f.set_num_format(AMOUNT),
        _ => f,
    }
}

/// The format of the bill's cell in column `col` on a row of `kind`.
fn body_format(col: u16, kind: Kind) -> Format {
    let mut f = column_format(col).set_border(FormatBorder::Thin).set_background_color(column_fill(col));
    if col == 2 && kind == (Kind::Item { measured: true }) {
        f = f.set_num_format("#,##0.00");
    }
    if col == 4 && kind == Kind::Vat {
        f = f.set_num_format("0%");
    }
    let bold = match kind {
        Kind::Section | Kind::Heading => col <= 1,
        Kind::Block | Kind::Vat => col == 1,
        Kind::Subtotal => col == 1 || col == 5,
        Kind::Total | Kind::WithVat => true,
        _ => false,
    };
    if bold {
        f = f.set_bold();
    }
    if matches!(kind, Kind::Total | Kind::WithVat) {
        f = f.set_background_color(Color::Theme(4, 3)).set_border_bottom(FormatBorder::Double);
    }
    f
}

/// Write `cell` at `row`, `col` (from 0).
fn put(sheet: &mut Worksheet, row: u32, col: u16, cell: &Cell, format: &Format) -> Result<(), XlsxError> {
    match cell {
        Cell::Empty => sheet.write_blank(row, col, format)?,
        Cell::Text(s) => sheet.write_string_with_format(row, col, s, format)?,
        Cell::Number(x) => sheet.write_number_with_format(row, col, *x, format)?,
        Cell::Formula(formula, value) => {
            let result = match value {
                Value::Number(x) => format!("{x}"),
                Value::Text(s) => s.clone(),
            };
            sheet.write_formula_with_format(row, col, Formula::new(formula).set_result(result), format)?
        }
    };
    Ok(())
}

/// The bill: the office's header and six columns, the rows of
/// [`Bill::rows`], what prints under them, and the engineer's notes below
/// the print area. It prints on A4, one page wide, with the headings on
/// every page.
fn bill_sheet(book: &mut Workbook, bill: &Bill, options: &Options) -> Result<(), XlsxError> {
    let sheet = book.add_worksheet().set_name(bill::BILL_SHEET)?;
    sheet.set_right_to_left(true);
    for (col, &width) in WIDTHS.iter().enumerate() {
        sheet.set_column_width(col as u16, width)?;
        sheet.set_column_format(col as u16, &column_format(col as u16))?;
    }
    let text = Format::new().set_font_name(FONT).set_font_size(14).set_align(FormatAlign::Top).set_reading_direction(2);
    // Row 2: the warning, so it prints first.
    if let Some(warning) = &bill.warning {
        let format = text.clone().set_bold().set_font_color(Color::Theme(5, 4)).set_text_wrap();
        sheet.write_string_with_format(1, 1, rtl(warning), &format)?;
    }
    // Rows 3 to 6: the project, and the floor.
    for (i, (label, value)) in bill.header.iter().enumerate() {
        let row = 2 + i as u32;
        sheet.write_string_with_format(row, 0, label, &text.clone().set_bold())?;
        put(sheet, row, 1, value, &text)?;
    }
    // Row 7: the total before VAT, in C7:D7.
    let total_label = text.clone().set_bold().set_align(FormatAlign::Center);
    sheet.write_string_with_format(6, 1, &bill.total_label, &total_label)?;
    let total = text
        .clone()
        .set_bold()
        .set_align(FormatAlign::Center)
        .set_font_color(Color::Theme(5, 4))
        .set_num_format("#,##0.00");
    sheet.merge_range(6, 2, 6, 3, "", &total)?;
    put(sheet, 6, 2, &bill.total, &total)?;
    // Row 8: the band; row 9: the headings.
    for col in 0..6u16 {
        let band =
            column_format(col).set_bold().set_border(FormatBorder::Thin).set_background_color(Color::Theme(8, 1));
        let band_text = if col == 1 { Cell::text(&bill.band) } else { Cell::Empty };
        put(sheet, HEADINGS_ROW - 2, col, &band_text, &band)?;
        let heading = column_format(col)
            .set_font_size(14)
            .set_bold()
            .set_align(FormatAlign::Center)
            .set_border(FormatBorder::Thin)
            .set_background_color(Color::Theme(4, 3));
        sheet.write_string_with_format(HEADINGS_ROW - 1, col, bill::HEADINGS[col as usize], &heading)?;
    }
    // Only the header has fixed heights: Excel fits every other row to its
    // wrapped text, which it can't on a row whose height is set.
    for (row, height) in [(2, 24.75), (3, 21.0), (4, 18.0), (5, 18.0), (6, 18.75), (7, 18.75), (8, 21.0)] {
        sheet.set_row_height(row, height)?;
    }
    for (i, row) in bill.rows.iter().enumerate() {
        let r = Bill::row(i) - 1;
        for (col, cell) in row.cells.iter().enumerate() {
            put(sheet, r, col as u16, cell, &body_format(col as u16, row.kind))?;
        }
    }
    // What the bill turns red, down to the total, so a row inserted right
    // above it is inside. An amount that isn't its row's quantity times its
    // price, or is typed over the formula: a row inserted without the
    // formula, or an amount typed in.
    let (first, last) = (HEADINGS_ROW + 1, bill.total_row());
    let red = Format::new().set_background_color(Color::Theme(5, 3)).set_font_color(Color::Theme(5, 5));
    let (c, e, f) = (format!("$C{first}"), format!("$E{first}"), format!("$F{first}"));
    let rule = format!(
        "=OR(AND(ISNUMBER({c}),ISNUMBER({e}),ABS(N({f})-ROUND({c}*{e},2))>0.004),AND(ISNUMBER({f}),NOT(ISFORMULA({f}))))"
    );
    let wrong = ConditionalFormatFormula::new().set_rule(rule.as_str()).set_format(&red);
    sheet.add_conditional_format(first - 1, 5, last - 1, 5, &wrong)?;
    // A quantity or a price that is a number stored as text, which the
    // amount counts as nothing.
    let rule = format!("=AND(ISTEXT(C{first}),ISNUMBER(VALUE(C{first})))");
    let as_text = ConditionalFormatFormula::new()
        .set_rule(rule.as_str())
        .set_multi_range(format!("C{first}:C{last} E{first}:E{last}"))
        .set_format(&red);
    sheet.add_conditional_format(first - 1, 2, last - 1, 4, &as_text)?;

    let note = Format::new()
        .set_font_name(FONT)
        .set_font_size(12)
        .set_text_wrap()
        .set_align(FormatAlign::Top)
        .set_reading_direction(2);
    for (i, line) in bill.printed.iter().enumerate() {
        sheet.write_string_with_format(Bill::row(bill.rows.len()) + i as u32, 1, rtl(line), &note)?;
    }
    if !bill.notes.is_empty() {
        let at = bill.notes_row() - 1;
        sheet.write_string_with_format(at, 1, bill::NOTES_HEADING, &note.clone().set_bold())?;
        for (i, line) in bill.notes.iter().enumerate() {
            sheet.write_string_with_format(at + 1 + i as u32, 1, rtl(line), &note)?;
        }
    }

    sheet.set_paper_size(9).set_portrait().set_print_fit_to_pages(1, 0);
    sheet.set_repeat_rows(HEADINGS_ROW - 1, HEADINGS_ROW - 1)?;
    sheet.set_footer(footer(bill, options));
    // The office's margins, the bottom raised for the footer.
    sheet.set_margins(0.12, 0.28, 0.24, 0.59, 0.12, 0.20);
    sheet.set_print_center_horizontally(true);
    sheet.set_print_area(0, 0, bill.last_printed() - 1, 5)?;
    sheet.set_view_page_break_preview();
    // The total and the headings stay in view while prices are typed, from
    // the first item's.
    sheet.set_freeze_panes(HEADINGS_ROW, 0)?;
    if let Some(row) = bill.first_item() {
        sheet.set_selection(row - 1, 4, row - 1, 4)?;
    }
    Ok(())
}

/// The bill's footer, two lines. The project has the first to itself, on
/// the right, so a long name can't run into the page number; on the second,
/// the date it was exported on the left, the page in the middle and the
/// floor on the right. Excel reads "&" as a code, so it is doubled, and
/// drops a footer past 255 characters, so each part is cut to fit. A line
/// break that ended the footer could be dropped on reading, which would put
/// the project back beside the page number: without a floor the second line
/// holds a no-break space.
fn footer(bill: &Bill, options: &Options) -> String {
    // `text` on one line, in at most `max` characters as Excel counts them.
    let fit = |text: &str, max: usize| -> String {
        let (mut out, mut len) = (String::new(), 0);
        for c in text.split_whitespace().collect::<Vec<_>>().join(" ").chars() {
            len += if c == '&' { 2 } else { c.len_utf16() };
            if len > max {
                break;
            }
            if c == '&' {
                out.push('&');
            }
            out.push(c);
        }
        out
    };
    let header = |i: usize, max: usize| -> String {
        match bill.header.get(i).map(|(_, value)| value) {
            Some(Cell::Text(s) | Cell::Formula(_, Value::Text(s))) => fit(s, max),
            Some(Cell::Number(x) | Cell::Formula(_, Value::Number(x))) => fit(&format!("{x}"), max),
            Some(Cell::Empty) | None => String::new(),
        }
    };
    let (project, floor) = (header(0, 100), header(3, 40));
    let mut out = String::new();
    if let Some(date) = options.date {
        out.push_str(&format!("&L\n{}", fit(date, 30)));
    }
    out.push_str("&C\nصفحة &P من &N");
    if !project.is_empty() || !floor.is_empty() {
        let floor = if floor.is_empty() { "\u{00A0}" } else { floor.as_str() };
        out.push_str(&format!("&R{project}\n{floor}"));
    }
    out
}

/// The take-off sheet: a block per measured row of the bill, its rooms and
/// how each was measured, and the total the bill's quantity rounds.
fn take_off_sheet(book: &mut Workbook, bill: &Bill) -> Result<(), XlsxError> {
    let sheet = book.add_worksheet().set_name(bill::TAKE_OFF_SHEET)?;
    sheet.set_right_to_left(true);
    let base = Format::new().set_font_name(FONT).set_font_size(12).set_align(FormatAlign::Top).set_reading_direction(2);
    let heading =
        base.clone().set_bold().set_text_wrap().set_align(FormatAlign::Center).set_border_bottom(FormatBorder::Thin);
    for (col, title) in bill::TAKE_OFF_HEADINGS.iter().enumerate() {
        sheet.write_string_with_format(0, col as u16, *title, &heading)?;
    }
    for (col, width) in [10.0, 12.0, 28.0, 26.0, 8.0, 12.0, 14.0, 12.0, 14.0].into_iter().enumerate() {
        sheet.set_column_width(col as u16, width)?;
    }
    for (i, row) in bill.take_off.iter().enumerate() {
        let r = Bill::take_off_row(i) - 1;
        for (col, cell) in row.cells.iter().enumerate() {
            let mut f = base.clone();
            if (1..=3).contains(&col) {
                f = f.set_text_wrap();
            }
            if col >= 5 {
                f = f.set_num_format("#,##0.00");
            }
            match row.kind {
                Kind::TakeOffItem => f = f.set_bold().set_background_color(Color::Theme(2, 1)),
                Kind::TakeOffTotal => f = f.set_bold().set_border_top(FormatBorder::Thin),
                _ => {}
            }
            put(sheet, r, col as u16, cell, &f)?;
        }
    }
    sheet.set_freeze_panes(1, 0)?;
    sheet.set_repeat_rows(0, 0)?;
    sheet.set_paper_size(9).set_portrait().set_print_fit_to_pages(1, 0);
    sheet.set_footer("&Cصفحة &P من &N");
    Ok(())
}

struct Formats {
    head: Format,
    num: Format,
    total: Format,
    total_label: Format,
    note: Format,
    warning: Format,
}

/// The rooms sheet, with each room's type when there is a `setup`, and the
/// untagged spaces' sheet when there are any.
fn rooms_sheets(
    book: &mut Workbook,
    found: &Found,
    labels: &[Label],
    repeats: &[Repeat],
    source: &str,
    setup: Option<&Setup>,
) -> Result<(), XlsxError> {
    let f = Formats {
        head: Format::new().set_bold().set_border_bottom(FormatBorder::Thin).set_align(FormatAlign::Center),
        num: Format::new().set_num_format("#,##0.00"),
        total: Format::new().set_bold().set_border_top(FormatBorder::Thin).set_num_format("#,##0.00"),
        total_label: Format::new().set_bold().set_border_top(FormatBorder::Thin),
        note: Format::new().set_text_wrap().set_align(FormatAlign::Top),
        warning: Format::new().set_text_wrap().set_align(FormatAlign::Top).set_bold(),
    };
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
    let mut sums = vec![("C", found.total_m2()), ("D", found.rooms.iter().map(|r| r.perimeter_m).sum())];
    if setup.is_some() {
        sums.push(("E", found.rooms.iter().map(|r| r.wall_m).sum()));
    }
    for (i, (col, value)) in sums.into_iter().enumerate() {
        if found.rooms.is_empty() {
            // A sum of no rows would take in its own cell.
            sheet.write_number_with_format(last, 2 + i as u16, 0.0, total)?;
        } else {
            let sum = Formula::new(format!("=SUM({col}2:{col}{last})")).set_result(format!("{value}"));
            sheet.write_formula_with_format(last, 2 + i as u16, sum, total)?;
        }
    }
    let widths = [12.0, 34.0, 14.0, 12.0, 14.0, 24.0];
    let widths = if setup.is_some() { &widths[..] } else { &widths[..4] };
    for (col, &width) in widths.iter().enumerate() {
        sheet.set_column_width(col as u16, width)?;
    }
    let mut notes = Vec::new();
    // Room numbers found more than once: the first note.
    if let Some(text) = repeats_note(repeats) {
        notes.push((text, &f.warning));
    }
    let basis =
        format!("المساحة داخل الجدران حتى خطوطها، ولا تُخصم الأعمدة داخل الغرفة. المصدر: {source} (Etqan Toolkit)");
    notes.push((basis, &f.note));
    if let Some(text) = open_note(found, labels) {
        notes.push((text, &f.note));
    }
    for (i, (text, format)) in notes.iter().enumerate() {
        note(sheet, last + 2 + i as u32, widths, &rtl(text), format)?;
    }
    sheet.set_freeze_panes(1, 0)?;
    sheet.set_repeat_rows(0, 0)?;
    sheet.set_paper_size(9).set_portrait().set_print_fit_to_pages(1, 0);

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
        sheet.set_paper_size(9).set_portrait();
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::bill::RowKey;
    use crate::boq::{Finish, Measure, RoomType};
    use crate::{Room, Space};

    fn room(number: &str, area_m2: f64, wall_m: f64) -> Room {
        Room { number: number.into(), area_m2, perimeter_m: wall_m, wall_m, ..Room::default() }
    }

    /// Rooms of one type, each with `finishes`.
    fn typed(rooms: Vec<Room>, finishes: &[(&str, Measure)]) -> (Found, Setup) {
        let mut setup = Setup::default();
        let finishes = finishes.iter().map(|&(item, measure)| Finish { item: item.into(), measure }).collect();
        setup.types.push(RoomType { name: "غرفة".into(), finishes });
        for r in &rooms {
            setup.assign.insert(r.number.clone(), "غرفة".into());
        }
        (Found { rooms, ..Found::default() }, setup)
    }

    fn options(source: &str) -> Options<'_> {
        Options { source, ..Options::default() }
    }

    #[test]
    fn a_sheet_is_written() {
        let found = Found {
            rooms: vec![Room { name: "بهو".into(), ..room("G-1", 40.0, 28.0) }],
            untagged: vec![Space { outline: vec![], area_m2: 3.5, islands: vec![] }],
            ..Found::default()
        };
        let labels = vec![Label { text: "مستودع".into(), at: [0.0, 0.0], height: 0.3 }];
        let found = Found { open_tags: vec![0], ..found };
        let bytes = to_bytes(&found, &labels, &[], "01_D01.dwg").unwrap();
        // An xlsx is a zip file.
        assert_eq!(&bytes[..2], b"PK");
        // The drawing's name reads left to right in the Arabic note, and
        // both sheets print on A4, the rooms one page wide under its
        // headings.
        assert!(xml(&bytes).contains(&rtl("المصدر: 01_D01.dwg (Etqan Toolkit)")));
        let rooms = part(&bytes, "xl/worksheets/sheet1.xml");
        assert!(rooms.contains(r#"paperSize="9""#) && rooms.contains(r#"fitToHeight="0""#), "{rooms}");
        assert!(part(&bytes, "xl/worksheets/sheet2.xml").contains(r#"paperSize="9""#));
        assert!(part(&bytes, "xl/workbook.xml").contains(r#"الغرف!$1:$1</definedName>"#));
        assert_eq!(open_note(&found, &labels).unwrap(), "لم تُقَس هذه الغرف لأن حدودها غير مغلقة: مستودع");
        // Where detection stopped at hatching, the outline isn't to blame.
        let crowded = Found { crowded: true, ..found };
        assert_eq!(open_note(&crowded, &labels).unwrap(), "لم تُقَس هذه الغرف لأن خطوط الجدران متراصة كالتهشير: مستودع");
        assert_eq!(open_note(&Found::default(), &labels), None);
    }

    #[test]
    fn a_bill_of_quantities_is_written() {
        let (found, setup) = typed(vec![room("G-1", 40.0, 26.0)], &[("1-1 لياسة", Measure::Walls { height_m: 4.0 })]);
        let bytes = bill_to_bytes(&found, &[], &setup, &Previous::default(), &options("D01")).unwrap();
        assert_eq!(&bytes[..2], b"PK");
        // Written beside the file first, then moved over it.
        let dir = std::env::temp_dir().join(format!("etk-bill-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("D01 quantities.xlsx");
        std::fs::write(&path, b"old").unwrap();
        // A second name for the old file shows what became of it.
        let old = dir.join("old");
        std::fs::hard_link(&path, &old).unwrap();
        write_bill(&found, &[], &setup, &Previous::default(), &options("D01"), &path).unwrap();
        assert_eq!(&std::fs::read(&path).unwrap()[..2], b"PK");
        assert_eq!(std::fs::read(&old).unwrap(), b"old", "the old file is replaced whole, never written over");
        let mut left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, ["D01 quantities.xlsx", "old"], "no temporary file is left");
        std::fs::remove_dir_all(&dir).unwrap();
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

    /// One part of an xlsx as text, empty when there is no such part.
    fn part(bytes: &[u8], name: &str) -> String {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut out = String::new();
        if let Ok(mut file) = zip.by_name(name) {
            std::io::Read::read_to_string(&mut file, &mut out).unwrap();
        }
        out
    }

    fn unescape(s: &str) -> String {
        s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
    }

    /// The cells of the `sheet`th sheet (from 1) by reference ("C17"): the
    /// formula without its "=", and the value, strings looked up.
    fn cells(bytes: &[u8], sheet: usize) -> HashMap<String, (String, String)> {
        let rows = part(bytes, &format!("xl/worksheets/sheet{sheet}.xml"));
        let strings: Vec<String> = part(bytes, "xl/sharedStrings.xml")
            .split("<si>")
            .skip(1)
            .map(|s| {
                let s = &s[s.find("<t").unwrap()..];
                unescape(&s[s.find('>').unwrap() + 1..s.find("</t>").unwrap()])
            })
            .collect();
        let mut out = HashMap::new();
        for c in rows.split("<c r=\"").skip(1) {
            let r = c[..c.find('"').unwrap()].to_string();
            let head = &c[..c.find('>').unwrap()];
            if head.ends_with('/') {
                out.insert(r, (String::new(), String::new()));
                continue;
            }
            let body = &c[head.len() + 1..c.find("</c>").unwrap()];
            let tag = |t: &str| {
                body.find(&format!("<{t}>")).map_or(String::new(), |i| {
                    let rest = &body[i + t.len() + 2..];
                    unescape(&rest[..rest.find(&format!("</{t}>")).unwrap()])
                })
            };
            let (formula, mut value) = (tag("f"), tag("v"));
            if head.contains(r#"t="s""#) {
                value = strings[value.parse::<usize>().unwrap()].clone();
            }
            out.insert(r, (formula, value));
        }
        out
    }

    /// The row (from 1) whose B holds `text`.
    fn row_of(cells: &HashMap<String, (String, String)>, text: &str) -> u32 {
        let found: Vec<u32> = cells
            .iter()
            .filter(|(r, (_, v))| r.starts_with('B') && v == text)
            .map(|(r, _)| r[1..].parse().unwrap())
            .collect();
        assert_eq!(found.len(), 1, "{text}: {found:?}");
        found[0]
    }

    #[test]
    fn room_numbers_found_twice_are_noted_where_they_print() {
        let twice = Found { rooms: vec![room("F-01", 10.0, 14.0), room("F-01", 10.0, 14.0)], ..Found::default() };
        let repeats = crate::repeats::repeated_numbers(&twice, &[], &[]);
        let warning = rtl("تنبيه: ظهر رقم الغرفة F-01 مرتين عند القياس، فقد تكون الغرفة محسوبة مرتين.");
        let bytes = to_bytes(&twice, &[], &repeats, "D01").unwrap();
        // First under the total (row 4), across the table's four columns,
        // then the note on how areas are measured.
        let rooms = cells(&bytes, 1);
        assert_eq!(rooms["A6"].1, warning, "the rooms sheet says so first");
        assert!(rooms["A7"].1.starts_with("المساحة داخل الجدران"));
        let book = xml(&bytes);
        assert!(book.contains(r#"<mergeCell ref="A6:D6"/>"#), "the note spans the table");
        assert!(book.contains(r#"<mergeCell ref="A7:D7"/>"#));

        // It notes the numbers it is given, as the Rooms panel showed them,
        // and doesn't count again.
        assert!(!xml(&to_bytes(&twice, &[], &[], "D01").unwrap()).contains("تنبيه"));

        // The bill says it above its header, in a cell of its own that
        // prints, and the rooms sheet after it.
        let (_, setup) = typed(vec![room("F-01", 10.0, 14.0)], &[("4-1 بلاط", Measure::Floor)]);
        let options = Options { source: "D01", repeats: &repeats, ..Options::default() };
        let bytes = bill_to_bytes(&twice, &[], &setup, &Previous::default(), &options).unwrap();
        let bill = cells(&bytes, 1);
        assert_eq!(bill["B2"].1, warning);
        let book = xml(&bytes);
        assert!(!book.contains(r#"<mergeCell ref="B2"#) && !book.contains(r#"<mergeCell ref="A2"#));
        // How walls are measured is in the printed basis line.
        assert!(bill.values().any(|(_, v)| v.starts_with("أساس الحساب:") && v.contains("الجدران محيط الغرفة")));
        assert_eq!(cells(&bytes, 3)["A6"].1, warning, "and on the rooms sheet");
        assert!(book.contains(r#"<mergeCell ref="A6:F6"/>"#), "across the rooms' six columns");
    }

    /// Two rooms whose floors make 1,307.588 m² of item 4-1, at 10 a metre,
    /// and two general items, 1 × 50 and 2 × 100.
    fn priced() -> (Found, Setup, Previous) {
        let (found, setup) =
            typed(vec![room("G-1", 1000.5, 130.0), room("G-2", 307.088, 70.0)], &[("4-1 بلاط", Measure::Floor)]);
        let general = |text: &str, quantity: f64, unit: &str, price: f64| {
            [Cell::Empty, Cell::text(text), Cell::Number(quantity), Cell::text(unit), Cell::Number(price)]
        };
        let previous = Previous {
            prices: HashMap::from([(RowKey::of("4-1", "", "م2"), Cell::Number(10.0))]),
            general: vec![general("تجهيز الموقع", 1.0, "مقطوعة", 50.0), general("أعمال أخرى", 2.0, "عدد", 100.0)],
            ..Previous::default()
        };
        (found, setup, previous)
    }

    #[test]
    fn a_priced_bill_adds_up_without_a_list() {
        let (found, setup, previous) = priced();
        let options = Options { source: "D01.dwg", date: Some("2026-12-09 14:30"), ..Options::default() };
        let bytes = bill_to_bytes(&found, &[], &setup, &previous, &options).unwrap();
        let c = cells(&bytes, 1);
        let value = |cell: &str| -> f64 { c[cell].1.parse().unwrap() };
        let tiles = row_of(&c, "بلاط");
        assert_eq!(c[&format!("C{tiles}")].0, "ROUND('حصر الكميات'!$I$5,2)");
        assert_eq!(value(&format!("C{tiles}")), 1307.59);
        assert_eq!(value(&format!("F{tiles}")), 13075.9, "1,307.59 × 10, not 13,075.88");
        assert_eq!(value(&format!("F{}", row_of(&c, "إجمالي البنود العامة"))), 250.0);
        let total = row_of(&c, "إجمالي تكلفة الأعمال المعمارية");
        assert_eq!(value(&format!("F{total}")), 13325.9);
        assert_eq!(c["C7"], (format!("F{total}"), "13325.9".to_string()));
        let vat = row_of(&c, "ضريبة القيمة المضافة");
        assert_eq!((vat, value(&format!("E{vat}")), value(&format!("F{vat}"))), (total + 1, 0.15, 1998.89));
        let with = row_of(&c, "الإجمالي شامل ضريبة القيمة المضافة");
        assert_eq!(format!("{:.2}", value(&format!("F{with}"))), "15324.79");
        // The basis and source print, two rows under the last total.
        let source = row_of(
            &c,
            &rtl(&format!("المصدر: D01.dwg، Etqan Toolkit {}، 2026-12-09 14:30.", env!("CARGO_PKG_VERSION"))),
        );
        assert_eq!(source, with + 3);
        assert!(xml(&bytes).contains(&format!("'جدول الكميات'!$A$1:$F${source}")), "the print area ends there");
        // The take-off keeps the full figure.
        let take = cells(&bytes, 2);
        assert_eq!(take["I5"].0, "SUM(I2:INDEX(I:I,ROW()-1))");
        assert!((take["I5"].1.parse::<f64>().unwrap() - 1307.588).abs() < 1e-9);
        // To look at in a spreadsheet app: ETK_BOQ_OUT=<file.xlsx>.
        if let Some(out) = std::env::var_os("ETK_BOQ_OUT") {
            write_bill(&found, &[], &setup, &previous, &options, std::path::Path::new(&out)).unwrap();
        }
    }

    #[test]
    fn item_quantities_come_from_their_take_off_block() {
        let (found, setup) = typed(
            vec![room("G-10", 20.0, 18.0), room("G-2", 10.0, 13.0)],
            &[("4-1 بلاط", Measure::Floor), ("1-1 لياسة", Measure::Walls { height_m: 3.0 })],
        );
        let bytes = bill_to_bytes(&found, &[], &setup, &Previous::default(), &options("D01")).unwrap();
        let bill = cells(&bytes, 1);
        let take = cells(&bytes, 2);
        // 1-1 first, in order of number; each quantity rounds its block's
        // total, referred to absolutely so a copied row can't drift.
        let plaster = row_of(&bill, "لياسة");
        assert_eq!(bill[&format!("C{plaster}")], ("ROUND('حصر الكميات'!$I$5,2)".to_string(), "93".to_string()));
        assert_eq!(bill[&format!("C{}", plaster + 1)], ("ROUND('حصر الكميات'!$I$10,2)".to_string(), "30".to_string()));
        assert_eq!(take["A2"].1, "1-1");
        assert_eq!((take["B3"].1.as_str(), take["I3"].0.as_str(), take["I3"].1.as_str()), ("G-2", "E3*F3*H3", "39"));
        assert_eq!((take["B4"].1.as_str(), take["I4"].1.as_str()), ("G-10", "54"));
        assert_eq!(take["I5"], ("SUM(I2:INDEX(I:I,ROW()-1))".to_string(), "93".to_string()));
        assert_eq!(take["C5"].1, "إجمالي كمية البند");
        assert!(!take.contains_key("A6"), "a blank row between blocks");
        assert_eq!((take["A7"].1.as_str(), take["I8"].0.as_str()), ("4-1", "E8*G8"));
        // The sheets in order, the bill first and active.
        let book = part(&bytes, "xl/workbook.xml");
        let names: Vec<&str> = book.split("<sheet name=\"").skip(1).map(|s| &s[..s.find('"').unwrap()]).collect();
        assert_eq!(names, ["جدول الكميات", "حصر الكميات", "الغرف"]);
        assert!(part(&bytes, "xl/worksheets/sheet1.xml").contains(r#"tabSelected="1""#));
        assert!(!part(&bytes, "xl/worksheets/sheet2.xml").contains("tabSelected"));
    }

    #[test]
    fn body_rows_have_no_fixed_height() {
        let (found, setup, previous) = priced();
        let bytes = bill_to_bytes(&found, &[], &setup, &previous, &options("D01")).unwrap();
        let sheet = part(&bytes, "xl/worksheets/sheet1.xml");
        let fixed: Vec<u32> = sheet
            .split("<row r=\"")
            .skip(1)
            .filter(|r| r[..r.find('>').unwrap()].contains("customHeight"))
            .map(|r| r[..r.find('"').unwrap()].parse().unwrap())
            .collect();
        // Excel fits the rest to their wrapped text.
        assert_eq!(fixed, [3, 4, 5, 6, 7, 8, 9]);
    }

    #[test]
    fn bill_prints_on_a4_one_page_wide() {
        let (found, setup, previous) = priced();
        let options =
            Options { source: "D01.dwg", floor: "الأرضي", date: Some("2026-12-09 14:30"), ..Options::default() };
        let bytes = bill_to_bytes(&found, &[], &setup, &previous, &options).unwrap();
        let sheet = part(&bytes, "xl/worksheets/sheet1.xml");
        assert!(sheet.contains(r#"paperSize="9""#) && sheet.contains(r#"fitToHeight="0""#), "A4, one page wide");
        assert!(sheet.contains(r#"<pageSetUpPr fitToPage="1"/>"#) && sheet.contains(r#"orientation="portrait""#));
        assert!(sheet.contains(r#"horizontalCentered="1""#) && sheet.contains(r#"view="pageBreakPreview""#));
        assert!(sheet.contains(r#"bottom="0.59""#), "room for the footer");
        let odd = &sheet[sheet.find("<oddFooter>").unwrap()..sheet.find("</oddFooter>").unwrap()];
        assert_eq!(odd, "<oddFooter>&amp;L\n2026-12-09 14:30&amp;C\nصفحة &amp;P من &amp;N&amp;R\nالأرضي");
        // The headings repeat on every page; the notes below the source
        // line don't print.
        let book = part(&bytes, "xl/workbook.xml");
        assert!(
            book.contains(
                r#"<definedName name="_xlnm.Print_Titles" localSheetId="0">'جدول الكميات'!$9:$9</definedName>"#
            )
        );
        let c = cells(&bytes, 1);
        let source = row_of(
            &c,
            &rtl(&format!(
                "المصدر: D01.dwg، الدور: الأرضي، Etqan Toolkit {}، 2026-12-09 14:30.",
                env!("CARGO_PKG_VERSION")
            )),
        );
        assert!(book.contains(&format!("'جدول الكميات'!$A$1:$F${source}</definedName>")));
        assert_eq!(row_of(&c, bill::NOTES_HEADING), source + 2);
        // The take-off and the rooms print the same way, under their
        // headings.
        for (n, titles) in [(2, "'حصر الكميات'!$1:$1"), (3, "الغرف!$1:$1")] {
            let sheet = part(&bytes, &format!("xl/worksheets/sheet{n}.xml"));
            assert!(sheet.contains(r#"paperSize="9""#) && sheet.contains(r#"fitToHeight="0""#), "sheet {n}");
            assert!(book.contains(&format!("{titles}</definedName>")), "{titles}");
        }
        // Frozen under the headings, the cursor on the first item's price.
        assert!(sheet.contains(r#"topLeftCell="A10""#), "{sheet}");
        assert!(sheet.contains(r#"<selection pane="bottomLeft" activeCell="E15" sqref="E15"/>"#), "{sheet}");
        // The project has the footer's first line to itself, its "&"
        // doubled, and is cut so that Excel keeps the footer.
        let bill = bill::lay_out(&found, &[], &setup, &previous, &options);
        let page = "&C\nصفحة &P من &N";
        let mut named = bill.clone();
        named.header[0].1 = Cell::text(&format!("A&B  {}", "x".repeat(300)));
        let f = footer(&named, &options);
        assert_eq!(f, format!("&L\n2026-12-09 14:30{page}&RA&&B {}\nالأرضي", "x".repeat(95)));
        // Without a floor the project stays on its line, and without a
        // project the floor on its own; with neither there is no right part.
        named.header[3].1 = Cell::Empty;
        // The line under the project is kept by a no-break space: a line
        // break at the footer's end may be dropped when the file is read.
        let alone = footer(&named, &Options::default());
        assert_eq!(alone, format!("{page}&RA&&B {}\n\u{00A0}", "x".repeat(95)));
        assert_eq!(footer(&bill, &Options::default()), format!("{page}&R\nالأرضي"));
        named.header[0].1 = Cell::Empty;
        assert_eq!(footer(&named, &Options::default()), page);
        for f in [&f, &alone, &footer(&bill, &Options::default())] {
            assert!(!f.ends_with([' ', '\n', '\r', '\t']), "{f:?}");
        }
        // At its longest it is still a footer Excel keeps.
        let ands = "&".repeat(300);
        named.header[0].1 = Cell::text(&ands);
        named.header[3].1 = Cell::text(&ands);
        let longest = footer(&named, &Options { date: Some(&ands), ..Options::default() });
        assert_eq!(longest.encode_utf16().count(), 3 + 30 + page.encode_utf16().count() + 2 + 100 + 1 + 40);
        assert!(longest.encode_utf16().count() <= 255);
        // And the file holds the no-break space as it is.
        named.header[3].1 = Cell::Empty;
        assert!(footer(&named, &Options::default()).ends_with("\n\u{00A0}"));
    }

    #[test]
    fn bill_is_marked_with_its_drawing_area_and_floor() {
        let (found, setup, previous) = priced();
        let marked = Options {
            source: "D01.dwg",
            floor: "الأرضي",
            area: Some([0.0, -5.5, 1200.25, 800.0]),
            ..Options::default()
        };
        let bytes = bill_to_bytes(&found, &[], &setup, &previous, &marked).unwrap();
        let custom = part(&bytes, "docProps/custom.xml");
        for (name, value) in [
            ("Etqan Toolkit bill", "1"),
            ("Etqan drawing", "D01.dwg"),
            ("Etqan area", "0,-5.5,1200.25,800"),
            ("Etqan floor", "الأرضي"),
        ] {
            assert!(custom.contains(&format!(r#"name="{name}"><vt:lpwstr>{value}</vt:lpwstr>"#)), "{name}: {custom}");
        }
        let bytes = bill_to_bytes(&found, &[], &setup, &previous, &options("D01.dwg")).unwrap();
        let custom = part(&bytes, "docProps/custom.xml");
        assert!(
            custom.contains("Etqan Toolkit bill") && !custom.contains("Etqan floor") && !custom.contains("Etqan area")
        );
        // What the item list gave for the header, so a cell the engineer
        // clears is not filled again; nothing for what it didn't give.
        assert!(!custom.contains("Etqan list header"));
        let mut listed = setup.clone();
        listed.item_list = Some(std::sync::Arc::new(crate::items::ItemList {
            source: "list.xlsx".into(),
            sheet: "bill".into(),
            header: vec![("المشروع /".into(), " مبنى A&B ".into()), ("الموقع /".into(), "".into())],
            total_label: String::new(),
            band: String::new(),
            rows: Vec::new(),
            issues: Vec::new(),
        }));
        let previous = Previous { header: Some(std::array::from_fn(|_| Cell::text("مكتوب"))), ..previous };
        let custom = part(&bill_to_bytes(&found, &[], &listed, &previous, &marked).unwrap(), "docProps/custom.xml");
        assert!(custom.contains(r#"name="Etqan list header 1"><vt:lpwstr>مبنى A&amp;B</vt:lpwstr>"#), "{custom}");
        assert!(!custom.contains("Etqan list header 2") && !custom.contains("Etqan list header 3"));
        // The rooms alone are no bill.
        assert_eq!(part(&to_bytes(&found, &[], &[], "D01.dwg").unwrap(), "docProps/custom.xml"), "");
    }

    #[test]
    fn wrong_amounts_and_numbers_stored_as_text_turn_red() {
        let (found, setup, previous) = priced();
        let bytes = bill_to_bytes(&found, &[], &setup, &previous, &options("D01")).unwrap();
        let sheet = part(&bytes, "xl/worksheets/sheet1.xml");
        let c = cells(&bytes, 1);
        let total = row_of(&c, "إجمالي تكلفة الأعمال المعمارية");
        // Down to the total, so a row inserted right above it is inside.
        assert!(sheet.contains(&format!(r#"<conditionalFormatting sqref="F10:F{total}">"#)), "{sheet}");
        assert!(sheet.contains(
            "<formula>OR(AND(ISNUMBER($C10),ISNUMBER($E10),ABS(N($F10)-ROUND($C10*$E10,2))&gt;0.004),AND(ISNUMBER($F10),NOT(_xlfn.ISFORMULA($F10))))</formula>"
        ));
        // The quantities and the prices, each cell by what it holds.
        assert!(sheet.contains(&format!(r#"<conditionalFormatting sqref="C10:C{total} E10:E{total}">"#)), "{sheet}");
        assert!(sheet.contains("<formula>AND(ISTEXT(C10),ISNUMBER(VALUE(C10)))</formula>"));
        // Both in a red that stands out from the columns' pale fills.
        let styles = part(&bytes, "xl/styles.xml");
        let rules: Vec<&str> = sheet.split("<cfRule ").skip(1).collect();
        assert_eq!(rules.len(), 2);
        for rule in rules {
            let dxf = nth(&styles, "dxfs", "dxf", attr(rule, "dxfId").parse().unwrap());
            let colour = |tag: &str| {
                let at = dxf.find(tag).unwrap_or_else(|| panic!("no {tag} in {dxf}"));
                let colour = &dxf[at..at + dxf[at..].find("/>").unwrap()];
                format!("{} {:+.1}", attr(colour, "theme"), attr(colour, "tint").parse::<f64>().unwrap())
            };
            assert_eq!((colour("<bgColor"), colour("<color")), ("5 +0.4".to_string(), "5 -0.5".to_string()));
        }
    }

    /// The value of attribute `name` in the tag `tag`, empty when it has none.
    fn attr<'a>(tag: &'a str, name: &str) -> &'a str {
        let Some(at) = tag.find(&format!(" {name}=\"")) else { return "" };
        let rest = &tag[at + name.len() + 3..];
        &rest[..rest.find('"').unwrap()]
    }

    /// The `n`th `<item …>` of the styles' `<list>…</list>`.
    fn nth(styles: &str, list: &str, item: &str, n: usize) -> String {
        let from = styles.find(&format!("<{list}")).unwrap();
        let list = &styles[from..from + styles[from..].find(&format!("</{list}>")).unwrap()];
        let open = format!("<{item}");
        let starts: Vec<usize> = list
            .match_indices(&open)
            .filter(|(i, _)| matches!(list.as_bytes()[i + open.len()], b' ' | b'>' | b'/'))
            .map(|(i, _)| i)
            .collect();
        list[starts[n]..starts.get(n + 1).copied().unwrap_or(list.len())].to_string()
    }

    /// How a cell is drawn: its number format, whether it is bold, its font
    /// size, its fill as "theme tint", and its bottom border.
    type Look = (String, bool, String, String, String);

    fn drawn(format: &str, bold: bool, size: &str, fill: &str, bottom: &str) -> Look {
        (format.into(), bold, size.into(), fill.into(), bottom.into())
    }

    /// The look of style `s` of the workbook.
    fn style(bytes: &[u8], s: usize) -> Look {
        let styles = part(bytes, "xl/styles.xml");
        let xf = nth(&styles, "cellXfs", "xf", s);
        let id = |name: &str| attr(&xf, name).parse::<usize>().unwrap();
        let format = match id("numFmtId") {
            0 => "General".to_string(),
            n => {
                let at = styles.find(&format!("<numFmt numFmtId=\"{n}\"")).unwrap();
                unescape(attr(&styles[at..at + styles[at..].find("/>").unwrap()], "formatCode"))
            }
        };
        let font = nth(&styles, "fonts", "font", id("fontId"));
        let size = attr(&font[font.find("<sz").unwrap()..], "val").to_string();
        let fill = nth(&styles, "fills", "fill", id("fillId"));
        let fill = fill.find("<fgColor").map_or(String::new(), |at| {
            let colour = &fill[at..at + fill[at..].find("/>").unwrap()];
            format!("{} {:+.1}", attr(colour, "theme"), attr(colour, "tint").parse::<f64>().unwrap_or(0.0))
        });
        let border = nth(&styles, "borders", "border", id("borderId"));
        let bottom = &border[border.find("<bottom").unwrap()..];
        let bottom = attr(&bottom[..bottom.find('>').unwrap()], "style").to_string();
        (format, font.contains("<b/>"), size, fill, bottom)
    }

    /// The look of `cell` ("C17") on the `sheet`th sheet (from 1).
    fn look(bytes: &[u8], sheet: usize, cell: &str) -> Look {
        let rows = part(bytes, &format!("xl/worksheets/sheet{sheet}.xml"));
        let c = &rows[rows.find(&format!("<c r=\"{cell}\"")).unwrap_or_else(|| panic!("no {cell}"))..];
        style(bytes, attr(&c[..c.find('>').unwrap()], "s").parse().unwrap())
    }

    #[test]
    fn cells_are_drawn_like_the_office_bill() {
        let (found, setup, previous) = priced();
        let bytes = bill_to_bytes(&found, &[], &setup, &previous, &options("D01")).unwrap();
        let c = cells(&bytes, 1);
        let at = |col: char, row: u32| look(&bytes, 1, &format!("{col}{row}"));
        // An item's row: the office's three fills inside thin borders, the
        // quantity and price to two decimals, the amount "-" when nothing.
        let item = row_of(&c, "بلاط");
        assert_eq!(at('A', item), drawn("@", false, "14", "3 +0.6", "thin"));
        assert_eq!(at('B', item), drawn("General", false, "14", "2 -0.1", "thin"));
        assert_eq!(at('C', item), drawn("#,##0.00", false, "14", "9 +0.8", "thin"));
        assert_eq!(at('D', item), drawn("@", false, "12", "9 +0.8", "thin"));
        assert_eq!(at('E', item), drawn("#,##0.00", false, "12", "9 +0.8", "thin"));
        assert_eq!(at('F', item), drawn(AMOUNT, false, "12", "9 +0.8", "thin"));
        // A general item's quantity is shown as typed.
        let general = row_of(&c, "تجهيز الموقع");
        assert_eq!(at('C', general), drawn("General", false, "14", "9 +0.8", "thin"));
        // The block's heading and its subtotal: the words and the sum bold.
        let block = row_of(&c, "بنود عامة");
        assert_eq!((at('A', block).1, at('B', block).1, at('F', block).1), (false, true, false));
        let subtotal = row_of(&c, "إجمالي البنود العامة");
        assert_eq!(at('A', subtotal), drawn("@", false, "14", "3 +0.6", "thin"));
        assert_eq!(at('B', subtotal), drawn("General", true, "14", "2 -0.1", "thin"));
        assert_eq!(at('F', subtotal), drawn(AMOUNT, true, "12", "9 +0.8", "thin"));
        // The total and the total with VAT: bold on the headings' blue, over
        // a double line. The VAT row between them: its rate as a percentage.
        let total = row_of(&c, "إجمالي تكلفة الأعمال المعمارية");
        for row in [total, total + 2] {
            assert_eq!(at('A', row), drawn("@", true, "14", "4 +0.4", "double"));
            assert_eq!(at('B', row), drawn("General", true, "14", "4 +0.4", "double"));
            assert_eq!(at('F', row), drawn(AMOUNT, true, "12", "4 +0.4", "double"));
        }
        assert_eq!(at('B', total + 1), drawn("General", true, "14", "2 -0.1", "thin"));
        assert_eq!(at('E', total + 1), drawn("0%", false, "12", "9 +0.8", "thin"));
        assert_eq!(at('F', total + 1), drawn(AMOUNT, false, "12", "9 +0.8", "thin"));
        // The band and the headings above the rows.
        assert_eq!(at('B', 8), drawn("General", true, "14", "8 +0.8", "thin"));
        for col in ['A', 'D', 'F'] {
            let (_, bold, size, fill, bottom) = at(col, 9);
            assert_eq!((bold, size.as_str(), fill.as_str(), bottom.as_str()), (true, "14", "4 +0.4", "thin"), "{col}9");
        }
        // The header: labels bold, and the total in the amounts' format.
        assert_eq!(at('A', 3), drawn("General", true, "14", "", ""));
        assert_eq!(at('B', 3), drawn("General", false, "14", "", ""));
        assert_eq!(at('C', 7), drawn("#,##0.00", true, "14", "", ""));
        // What prints under the table, and the notes, are plain text.
        assert_eq!(at('B', total + 4), drawn("General", false, "12", "", ""));
        assert_eq!(at('B', row_of(&c, bill::NOTES_HEADING)), drawn("General", true, "12", "", ""));
        // A cell typed in a column later takes its font and number format,
        // with no fill or border: the notes sit in the same columns.
        let sheet = part(&bytes, "xl/worksheets/sheet1.xml");
        let cols = &sheet[sheet.find("<cols>").unwrap()..sheet.find("</cols>").unwrap()];
        let columns: Vec<Look> =
            cols.split("<col ").skip(1).map(|col| style(&bytes, attr(col, "style").parse().unwrap())).collect();
        assert_eq!(
            columns,
            [
                drawn("@", false, "14", "", ""),
                drawn("General", false, "14", "", ""),
                drawn("General", false, "14", "", ""),
                drawn("@", false, "12", "", ""),
                drawn("#,##0.00", false, "12", "", ""),
                drawn(AMOUNT, false, "12", "", ""),
            ]
        );
        // The take-off: a block's heading bold on the description's fill,
        // its total bold, and lengths to two decimals.
        let take = |cell: &str| look(&bytes, 2, cell);
        assert_eq!(take("A2"), drawn("General", true, "12", "2 -0.1", ""));
        assert_eq!(take("G3"), drawn("#,##0.00", false, "12", "", ""));
        assert_eq!(take("I5"), drawn("#,##0.00", true, "12", "", ""));
    }

    /// How the text of `cell` on the `sheet`th sheet sits in it: across,
    /// up and down, wrapped or not, and its reading order.
    fn sits(bytes: &[u8], sheet: usize, cell: &str) -> String {
        let rows = part(bytes, &format!("xl/worksheets/sheet{sheet}.xml"));
        let c = &rows[rows.find(&format!("<c r=\"{cell}\"")).unwrap_or_else(|| panic!("no {cell}"))..];
        let xf =
            nth(&part(bytes, "xl/styles.xml"), "cellXfs", "xf", attr(&c[..c.find('>').unwrap()], "s").parse().unwrap());
        let Some(at) = xf.find("<alignment") else { return String::new() };
        let a = &xf[at..at + xf[at..].find("/>").unwrap()];
        let wrap = if attr(a, "wrapText") == "1" { "wrapped" } else { "one line" };
        let order = if attr(a, "readingOrder") == "2" { "right to left" } else { "by its text" };
        format!("{} {}, {wrap}, {order}", attr(a, "horizontal"), attr(a, "vertical"))
    }

    #[test]
    fn the_bill_is_laid_out_in_the_office_columns_right_to_left() {
        let (found, setup, mut previous) = priced();
        previous.header = Some([Cell::text("مشروع D01"), Cell::text("حي النخيل"), Cell::Empty, Cell::text("الأرضي")]);
        let rooms = vec![room("G-1", 1000.5, 130.0), room("G-2", 307.088, 70.0), room("G-9", 5.0, 9.0)];
        let found = Found { rooms, ..found };
        let bytes = bill_to_bytes(&found, &[], &setup, &previous, &options("D01.dwg")).unwrap();
        let c = cells(&bytes, 1);
        let sheet = part(&bytes, "xl/worksheets/sheet1.xml");
        // The header: each label with what was typed beside it, and the
        // total before VAT across C7:D7.
        let header: Vec<(&str, &str)> =
            (3..=6).map(|r| (c[&format!("A{r}")].1.as_str(), c[&format!("B{r}")].1.as_str())).collect();
        assert_eq!(
            header,
            [("المشروع /", "مشروع D01"), ("الموقع /", "حي النخيل"), ("المرحلة /", ""), ("الدور /", "الأرضي")]
        );
        assert_eq!(c["B7"].1, "إجمالي تكلفة الأعمال المعمارية:");
        assert!(sheet.contains(r#"<mergeCell ref="C7:D7"/>"#) && sheet.contains(r#"<mergeCells count="1">"#));
        assert_eq!(c["B8"].1, "الأعمال المعمارية");
        let headings: Vec<&str> = "ABCDEF".chars().map(|col| c[&format!("{col}9")].1.as_str()).collect();
        assert_eq!(headings, bill::HEADINGS);
        // The office's widths, as Excel stores them, the quantity's wider.
        let cols = &sheet[sheet.find("<cols>").unwrap()..sheet.find("</cols>").unwrap()];
        let widths: Vec<f64> = cols.split("<col ").skip(1).map(|col| attr(col, "width").parse().unwrap()).collect();
        for (width, office) in widths.iter().zip([12.71, 72.0, 13.0, 9.14, 15.43, 17.29]) {
            assert!((width - office - 0.7109375).abs() < 0.006, "{widths:?}");
        }
        assert_eq!(widths.len(), 6);
        // One page wide is the default; no width of pages is written.
        assert!(!sheet.contains("fitToWidth"));
        // Every sheet reads right to left, and so does each cell, whatever
        // its text starts with. Descriptions sit at the right, the rest in
        // the middle, all at the top of rows that grow with wrapped text.
        for n in 1..=3 {
            assert!(part(&bytes, &format!("xl/worksheets/sheet{n}.xml")).contains(r#"rightToLeft="1""#), "sheet {n}");
        }
        let item = row_of(&c, "بلاط");
        assert_eq!(sits(&bytes, 1, &format!("B{item}")), "right top, wrapped, right to left");
        for col in ['A', 'C', 'D', 'E', 'F'] {
            assert_eq!(sits(&bytes, 1, &format!("{col}{item}")), "center top, wrapped, right to left", "{col}");
        }
        assert_eq!(sits(&bytes, 1, "B3"), " top, one line, right to left");
        assert_eq!(sits(&bytes, 1, "C7"), "center top, one line, right to left");
        // Under the rows: the basis and the source, which print, then the
        // heading of the notes and each note under it, wrapped in B.
        let bill = bill::lay_out(&found, &[], &setup, &previous, &options("D01.dwg"));
        let last = Bill::row(bill.rows.len() - 1);
        assert!(bill.notes.len() >= 3, "{:?}", bill.notes);
        let under: Vec<&str> = (last + 1..=last + 5 + bill.notes.len() as u32)
            .map(|r| c.get(&format!("B{r}")).map_or("", |(_, v)| v.as_str()))
            .collect();
        let mut written = vec![String::new(), rtl(&bill.printed[0]), rtl(&bill.printed[1]), String::new()];
        written.push(bill::NOTES_HEADING.to_string());
        written.extend(bill.notes.iter().map(|note| rtl(note)));
        assert_eq!(under, written);
        assert!(under[5].starts_with("لم يُحدَّد نوع هذه الغرف"), "{}", under[5]);
        for r in [last + 2, last + 6] {
            assert_eq!(sits(&bytes, 1, &format!("B{r}")), " top, wrapped, right to left");
        }
    }

    #[test]
    fn a_read_only_bill_is_not_replaced() {
        let (found, setup) = typed(vec![room("G-1", 40.0, 26.0)], &[("1-1 لياسة", Measure::Walls { height_m: 4.0 })]);
        let dir = std::env::temp_dir().join(format!("etk-bill-read-only-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("D01 quantities.xlsx");
        std::fs::write(&path, b"priced").unwrap();
        let before = std::fs::metadata(&path).unwrap().permissions();
        let mut protected = before.clone();
        protected.set_readonly(true);
        std::fs::set_permissions(&path, protected).unwrap();
        let refused = write_bill(&found, &[], &setup, &Previous::default(), &options("D01"), &path).unwrap_err();
        assert!(refused.downcast_ref::<ReadOnly>().is_some(), "{refused}");
        assert!(write(&found, &[], &[], "D01", &path).unwrap_err().downcast_ref::<ReadOnly>().is_some());
        assert_eq!(std::fs::read(&path).unwrap(), b"priced");
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["D01 quantities.xlsx"], "no temporary file is left");
        // Once it is no longer protected, it is replaced.
        std::fs::set_permissions(&path, before).unwrap();
        write_bill(&found, &[], &setup, &Previous::default(), &options("D01"), &path).unwrap();
        assert_eq!(&std::fs::read(&path).unwrap()[..2], b"PK");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_rooms_total_nothing() {
        // A sum from row 2 down to the total's own row would count itself.
        let (found, setup) = typed(vec![], &[("4-1 بلاط", Measure::Floor)]);
        for bytes in [
            to_bytes(&found, &[], &[], "D01").unwrap(),
            bill_to_bytes(&found, &[], &setup, &Previous::default(), &options("D01")).unwrap(),
        ] {
            let sheets = part(&bytes, "xl/workbook.xml").matches("<sheet name=").count();
            let rooms = cells(&bytes, sheets);
            assert_eq!(rooms["A2"].1, "الإجمالي");
            for cell in ["C2", "D2"] {
                assert_eq!(rooms[cell], (String::new(), "0".to_string()), "{cell}");
            }
            assert_eq!(rooms.get("E2").map(|(f, v)| (f.as_str(), v.as_str())), (sheets > 1).then_some(("", "0")));
        }
        // With rooms, they are sums a changed row still adds up in.
        let (found, _) = typed(vec![room("G-1", 40.0, 26.0), room("G-2", 2.5, 7.0)], &[]);
        let rooms = cells(&to_bytes(&found, &[], &[], "D01").unwrap(), 1);
        assert_eq!(rooms["C4"], ("SUM(C2:C3)".to_string(), "42.5".to_string()));
        assert_eq!(rooms["D4"], ("SUM(D2:D3)".to_string(), "33".to_string()));
    }

    #[test]
    fn a_failed_export_leaves_the_old_file_and_nothing_else() {
        let (found, setup) = typed(vec![room("G-1", 40.0, 26.0)], &[("1-1 لياسة", Measure::Walls { height_m: 4.0 })]);
        let dir = std::env::temp_dir().join(format!("etk-bill-failed-{}", std::process::id()));
        // A folder with something in it, where the file should go: the move
        // over it fails.
        let path = dir.join("D01 quantities.xlsx");
        std::fs::create_dir_all(path.join("kept")).unwrap();
        assert!(write_bill(&found, &[], &setup, &Previous::default(), &options("D01"), &path).is_err());
        assert!(write(&found, &[], &[], "D01", &path).is_err());
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["D01 quantities.xlsx"], "no temporary file is left");
        assert!(path.join("kept").is_dir());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
