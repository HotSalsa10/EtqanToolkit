//! The cells of an xlsx workbook, read with zip and roxmltree: the office's
//! item list, and the bill an export replaces. Only what those need is
//! opened: the sheets in order, each cell's value and formula, and the
//! workbook's custom properties. Styles and pictures are never read.

use std::collections::HashMap;
use std::fmt;
use std::io::{BufRead, BufReader, Cursor, Read};
use std::path::Path;

use roxmltree::{Document, Node, ParsingOptions};
use zip::ZipArchive;

/// Why a file can't be read as a workbook.
#[derive(Clone, Debug, PartialEq)]
pub enum ReadError {
    /// Not an xlsx workbook: not a zip file, or a zip of something else.
    NotAWorkbook,
    /// An Excel 97-2003 workbook (.xls).
    OldXls,
    /// A workbook protected with a password.
    Password,
    /// The file, or a part of it, is larger than a bill can be.
    TooLarge,
    /// A workbook with something wrong inside: the part and what.
    Damaged(String),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::NotAWorkbook => f.write_str("it isn't an Excel workbook (.xlsx)"),
            ReadError::OldXls => f.write_str("it is in the old Excel format (.xls)"),
            ReadError::Password => f.write_str("it is protected with a password"),
            ReadError::TooLarge => f.write_str("it is too large to be a bill"),
            ReadError::Damaged(what) => write!(f, "it is damaged ({what})"),
        }
    }
}

impl std::error::Error for ReadError {}

/// The most that is read: the file and one unzipped part in bytes, a sheet's
/// part with its empty rows, the nodes of one part's XML, and the rows of
/// one sheet that hold something.
#[derive(Clone, Copy)]
struct Limits {
    file: u64,
    part: u64,
    sheet: u64,
    nodes: u32,
    rows: usize,
}

const LIMITS: Limits = Limits { file: 100 << 20, part: 64 << 20, sheet: 256 << 20, nodes: 5_000_000, rows: 100_000 };

/// Excel's last row and column, from 0.
const LAST_ROW: u32 = 1_048_575;
const LAST_COL: u16 = 16_383;

/// How a compound file starts: an old .xls, or a workbook with a password.
const COMPOUND: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// What a cell holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Text(String),
    Number(f64),
    Bool(bool),
    /// An error, as the cell shows it: "#REF!".
    Error(String),
}

impl Value {
    /// The value as the cell reads: a number to Excel's 15 digits and
    /// without a needless ".0" ("11", "2.5", "0.3"), a boolean as Excel
    /// writes it.
    pub fn text(&self) -> String {
        match self {
            Value::Text(s) | Value::Error(s) => s.clone(),
            Value::Number(x) => {
                let shown: f64 = format!("{x:.14e}").parse().unwrap_or(*x);
                if shown == 0.0 { "0".to_string() } else { format!("{shown}") }
            }
            Value::Bool(true) => "TRUE".to_string(),
            Value::Bool(false) => "FALSE".to_string(),
        }
    }
}

/// A cell that holds something. `row` and `col` count from 0, as
/// rust_xlsxwriter's do: Excel's "C7" is row 6, column 2.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub row: u32,
    pub col: u16,
    /// What the cell shows: for a formula, the result saved with it.
    pub value: Value,
    /// The formula without its "=". A formula shared down a column has its
    /// text on its first cell only, and is empty on the others.
    pub formula: Option<String>,
}

/// A sheet that can be read.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetInfo {
    pub name: String,
    part: String,
}

/// An open workbook.
pub struct Book<'a> {
    zip: ZipArchive<Cursor<&'a [u8]>>,
    /// Each part's name in lower case and its place in the zip: Excel
    /// doesn't tell upper case from lower in part names.
    parts: HashMap<String, usize>,
    sheets: Vec<SheetInfo>,
    strings: Vec<String>,
    custom: HashMap<String, String>,
    limits: Limits,
}

/// The bytes of the file at `path`, for [`open`]: no more of it than a
/// workbook may be long, plus the byte that tells `open` it is longer. A
/// file picked by mistake can be gigabytes.
pub fn read_file(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?.take(LIMITS.file + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Open the workbook in `bytes`: its visible sheets, its strings and its
/// custom properties. Cells are read a sheet at a time ([`Book::cells`]).
pub fn open(bytes: &[u8]) -> Result<Book<'_>, ReadError> {
    open_within(bytes, LIMITS)
}

fn open_within(bytes: &[u8], limits: Limits) -> Result<Book<'_>, ReadError> {
    if bytes.len() as u64 > limits.file {
        return Err(ReadError::TooLarge);
    }
    if bytes.starts_with(&COMPOUND) {
        // A workbook with a password is its encrypted zip inside a compound
        // file, in a stream of this name.
        let name: Vec<u8> = "EncryptedPackage".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let protected = bytes.windows(name.len()).any(|w| w == name);
        return Err(if protected { ReadError::Password } else { ReadError::OldXls });
    }
    let zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| ReadError::NotAWorkbook)?;
    let parts = zip.file_names().enumerate().filter_map(|(i, name)| Some((name.ok()?.to_lowercase(), i))).collect();
    let mut book = Book { zip, parts, sheets: Vec::new(), strings: Vec::new(), custom: HashMap::new(), limits };

    const WORKBOOK: &str = "xl/workbook.xml";
    const RELS: &str = "xl/_rels/workbook.xml.rels";
    let workbook = book.part(WORKBOOK)?.ok_or(ReadError::NotAWorkbook)?;
    let rels = book.part(RELS)?.unwrap_or_default();
    // Each relationship's kind and the part it names, by id.
    let mut targets: HashMap<String, (String, String)> = HashMap::new();
    if !rels.is_empty() {
        let doc = parse(&rels, RELS, limits)?;
        for rel in children(doc.root_element(), "Relationship") {
            if let (Some(id), Some(kind), Some(target)) =
                (rel.attribute("Id"), rel.attribute("Type"), rel.attribute("Target"))
            {
                targets.insert(id.to_string(), (kind.to_string(), part_name(target)));
            }
        }
    }
    let doc = parse(&workbook, WORKBOOK, limits)?;
    for sheet in child(doc.root_element(), "sheets").into_iter().flat_map(|s| children(s, "sheet")) {
        if matches!(sheet.attribute("state"), Some("hidden" | "veryHidden")) {
            continue;
        }
        let name = sheet.attribute("name").unwrap_or_default().to_string();
        // "r:id", whatever its prefix and namespace are.
        let id = sheet.attributes().find(|a| a.name() == "id" && a.namespace().is_some()).map(|a| a.value());
        let Some((kind, part)) = id.and_then(|id| targets.get(id)) else {
            return Err(ReadError::Damaged(format!("{WORKBOOK}: sheet {name} has no part")));
        };
        // A chart sheet holds no cells.
        if kind.ends_with("/worksheet") {
            book.sheets.push(SheetInfo { name, part: part.clone() });
        }
    }

    let strings = targets
        .values()
        .find(|(kind, _)| kind.ends_with("/sharedStrings"))
        .map_or("xl/sharedStrings.xml".to_string(), |(_, part)| part.clone());
    if let Some(text) = book.part(&strings)? {
        let doc = parse(&text, &strings, limits)?;
        book.strings = children(doc.root_element(), "si").map(rich_text).collect();
    }

    const CUSTOM: &str = "docProps/custom.xml";
    if let Some(text) = book.part(CUSTOM)? {
        let doc = parse(&text, CUSTOM, limits)?;
        for property in children(doc.root_element(), "property") {
            if let (Some(name), Some(value)) = (property.attribute("name"), property.first_element_child()) {
                book.custom.insert(name.to_string(), own_text(value));
            }
        }
    }
    Ok(book)
}

impl Book<'_> {
    /// The visible sheets that hold cells, in the workbook's order.
    pub fn sheets(&self) -> &[SheetInfo] {
        &self.sheets
    }

    /// The custom document property `name`: how the app marks its own bills.
    pub fn custom_property(&self, name: &str) -> Option<&str> {
        self.custom.get(name).map(String::as_str)
    }

    /// The cells of the `sheet`th of [`Book::sheets`] that hold a value or a
    /// formula, row by row. A merged range's value is in its first cell.
    pub fn cells(&mut self, sheet: usize) -> Result<Vec<Cell>, ReadError> {
        let Some(part) = self.sheets.get(sheet).map(|s| s.part.clone()) else {
            return Err(ReadError::Damaged(format!("no sheet {}", sheet + 1)));
        };
        let text = self.sheet_part(&part)?.ok_or_else(|| ReadError::Damaged(format!("{part} is missing")))?;
        let doc = parse(&text, &part, self.limits)?;
        let damaged = |what: &str| ReadError::Damaged(format!("{part}: {what}"));
        let mut out = Vec::new();
        let (mut next_row, mut rows, mut held) = (0u32, 0usize, 0u64);
        for row in child(doc.root_element(), "sheetData").into_iter().flat_map(|d| children(d, "row")) {
            // A row or cell without its reference follows the one before.
            let r = match row.attribute("r") {
                Some(r) => {
                    r.parse::<u32>().ok().and_then(|r| r.checked_sub(1)).ok_or_else(|| damaged("a row's number"))?
                }
                None => next_row,
            };
            if r > LAST_ROW {
                return Err(damaged("a row past Excel's last"));
            }
            next_row = r + 1;
            let (mut next_col, before) = (0u16, out.len());
            for c in children(row, "c") {
                let col = match c.attribute("r") {
                    Some(reference) => column(reference).ok_or_else(|| damaged("a cell's reference"))?,
                    None => next_col,
                };
                if col > LAST_COL {
                    return Err(damaged("a column past Excel's last"));
                }
                next_col = col + 1;
                if let Some((value, formula)) = self.cell(c).map_err(|what| damaged(&what))? {
                    // One long shared string can sit in every cell: a
                    // sheet's text is held to what a part may be.
                    if let Value::Text(s) | Value::Error(s) = &value {
                        held += s.len() as u64;
                    }
                    held += formula.as_ref().map_or(0, |f| f.len() as u64);
                    if held > self.limits.part {
                        return Err(ReadError::TooLarge);
                    }
                    out.push(Cell { row: r, col, value, formula });
                }
            }
            if out.len() > before {
                rows += 1;
                if rows > self.limits.rows {
                    return Err(ReadError::TooLarge);
                }
            }
        }
        Ok(out)
    }

    /// What the cell `c` holds, `None` when it has only a style.
    fn cell(&self, c: Node) -> Result<Option<(Value, Option<String>)>, String> {
        let formula = child(c, "f").map(own_text);
        let v = child(c, "v").map(own_text);
        let value = match (c.attribute("t").unwrap_or("n"), v) {
            ("inlineStr", _) => child(c, "is").map(|is| Value::Text(rich_text(is))),
            (_, None) => None,
            ("s", Some(v)) => {
                let string = v.trim().parse::<usize>().ok().and_then(|i| self.strings.get(i));
                Some(Value::Text(string.ok_or_else(|| format!("no shared string {}", v.trim()))?.clone()))
            }
            ("str", Some(v)) => Some(Value::Text(unescape(&v))),
            ("b", Some(v)) => Some(Value::Bool(v.trim() == "1")),
            ("e", Some(v)) => Some(Value::Error(v)),
            // A "Strict" workbook writes a date as text; it is the same
            // number as in any other workbook.
            ("d", Some(v)) => Some(serial(v.trim()).map_or(Value::Text(v), Value::Number)),
            (_, Some(v)) => Some(match v.trim().parse::<f64>() {
                Ok(x) if x.is_finite() => Value::Number(x),
                // Something Excel wouldn't write.
                _ => Value::Text(v),
            }),
        };
        Ok(match (value, formula) {
            (None, None) => None,
            (value, formula) => Some((value.unwrap_or(Value::Text(String::new())), formula)),
        })
    }

    /// The text of the sheet part `name` without its empty rows, `None` when
    /// the workbook has no such part. Rows hidden or formatted down to the
    /// sheet's last are written one by one, a million `<row …/>` that hold
    /// nothing, or rows of `<c …/>` with a border and no value, and unzip
    /// to more than a part may be: they are dropped as they are read, and
    /// only what is kept counts against the part's limit. (A row or a cell
    /// without its number after a dropped one would take a wrong number;
    /// no program writes them both ways in one sheet.)
    fn sheet_part(&mut self, name: &str) -> Result<Option<String>, ReadError> {
        let Some(&index) = self.parts.get(&name.to_lowercase()) else { return Ok(None) };
        let damaged = |what: &dyn fmt::Display| ReadError::Damaged(format!("{name}: {what}"));
        let file = self.zip.by_index(index).map_err(|e| damaged(&e))?;
        if file.size() > self.limits.sheet {
            return Err(ReadError::TooLarge);
        }
        // The size is only what the zip says: no more than the limit is
        // read whatever comes out, and a part cut short isn't XML.
        let mut reader = BufReader::new(file.take(self.limits.sheet));
        let (mut kept, mut piece) = (Vec::new(), Vec::new());
        // Where the row being read starts in what is kept, and where its
        // start tag ends: nothing kept after that is a row that holds
        // nothing.
        let mut row: Option<(usize, usize)> = None;
        // A tag at a time: ">" is one byte in UTF-8 and part of no other
        // character. No piece is read past what a part may be, and a longer
        // one that is kept is more than a part may be.
        loop {
            piece.clear();
            let mut bounded = (&mut reader).take(self.limits.part + 1);
            if bounded.read_until(b'>', &mut piece).map_err(|e| damaged(&e))? == 0 {
                break;
            }
            let at = piece.iter().rposition(|b| *b == b'<').unwrap_or(piece.len());
            let (between, tag) = piece.split_at(at);
            let blank = between.iter().all(u8::is_ascii_whitespace);
            let numbered = tag.windows(4).any(|w| w == b" r=\"");
            let closed = tag.ends_with(b"/>");
            // A row or a cell that holds nothing.
            if numbered && closed && (tag.starts_with(b"<row ") || tag.starts_with(b"<c ")) {
                if !blank {
                    kept.extend_from_slice(between);
                }
                continue;
            }
            // And a row left with nothing in it.
            if tag == b"</row>"
                && blank
                && let Some((start, end)) = row.take()
                && kept.len() == end
            {
                kept.truncate(start);
                continue;
            }
            // What is before its tag is no part of the row: a comment's
            // opener stays when the row goes.
            row =
                (tag.starts_with(b"<row ") && numbered && !closed).then(|| (kept.len() + at, kept.len() + piece.len()));
            kept.extend_from_slice(&piece);
            if kept.len() as u64 > self.limits.part {
                return Err(ReadError::TooLarge);
            }
        }
        String::from_utf8(kept).map(Some).map_err(|_| damaged(&"not UTF-8 text"))
    }

    /// The text of the part `name`, `None` when the workbook has none.
    fn part(&mut self, name: &str) -> Result<Option<String>, ReadError> {
        let Some(&index) = self.parts.get(&name.to_lowercase()) else { return Ok(None) };
        let damaged = |what: &dyn fmt::Display| ReadError::Damaged(format!("{name}: {what}"));
        let file = self.zip.by_index(index).map_err(|e| damaged(&e))?;
        if file.size() > self.limits.part {
            return Err(ReadError::TooLarge);
        }
        // The size is only what the zip says: read no further than the
        // limit whatever comes out.
        let mut bytes = Vec::new();
        file.take(self.limits.part + 1).read_to_end(&mut bytes).map_err(|e| damaged(&e))?;
        if bytes.len() as u64 > self.limits.part {
            return Err(ReadError::TooLarge);
        }
        String::from_utf8(bytes).map(Some).map_err(|_| damaged(&"not UTF-8 text"))
    }
}

fn parse<'a>(text: &'a str, part: &str, limits: Limits) -> Result<Document<'a>, ReadError> {
    let options = ParsingOptions { allow_dtd: false, nodes_limit: limits.nodes, ..ParsingOptions::default() };
    Document::parse_with_options(text, options).map_err(|e| match e {
        roxmltree::Error::NodesLimitReached => ReadError::TooLarge,
        e => ReadError::Damaged(format!("{part}: {e}")),
    })
}

/// `node`'s child elements called `name`, whatever their namespace: a
/// workbook saved as "Strict Open XML" uses another one.
fn children<'a, 'input>(node: Node<'a, 'input>, name: &'static str) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children().filter(move |n| n.is_element() && n.tag_name().name() == name)
}

fn child<'a, 'input>(node: Node<'a, 'input>, name: &'static str) -> Option<Node<'a, 'input>> {
    children(node, name).next()
}

/// The text directly inside `node`.
fn own_text(node: Node) -> String {
    node.children().filter(|n| n.is_text()).filter_map(|n| n.text()).collect()
}

/// The text of a string item (`<si>` or `<is>`): its own `<t>` and those of
/// its formatted runs, without the phonetic runs (`<rPh>`) of East Asian
/// text.
fn rich_text(item: Node) -> String {
    let mut out = String::new();
    for part in item.children().filter(Node::is_element) {
        match part.tag_name().name() {
            "t" => out.push_str(&own_text(part)),
            "r" => children(part, "t").for_each(|t| out.push_str(&own_text(t))),
            _ => {}
        }
    }
    unescape(&out)
}

/// `text` with Excel's `_xHHHH_` escapes decoded: "_x000D_" is a carriage
/// return, and "_x005F_" the underscore of a text that reads like an escape.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("_x") {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let escaped = tail
            .get(2..6)
            .filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()) && tail[6..].starts_with('_'))
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .and_then(char::from_u32);
        match escaped {
            Some(c) => {
                out.push(c);
                rest = &tail[7..];
            }
            None => {
                out.push_str("_x");
                rest = &tail[2..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A relationship's target as a part's name: it is relative to "xl/", or
/// absolute when it starts with "/".
fn part_name(target: &str) -> String {
    let path = match target.strip_prefix('/') {
        Some(absolute) => absolute.to_string(),
        None => format!("xl/{target}"),
    };
    let mut pieces: Vec<&str> = Vec::new();
    for piece in path.split('/') {
        match piece {
            "" | "." => {}
            ".." => {
                pieces.pop();
            }
            piece => pieces.push(piece),
        }
    }
    pieces.join("/")
}

/// The date "2026-01-04" or date and time "2026-01-04T06:00:00Z" as Excel
/// counts it: days since 30 December 1899, the time as a part of a day.
///
/// Excel counts a 29 February 1900 that never was, so the days before
/// 1 March 1900 are one less than the calendar's: 1 January 1900 is 1.
fn serial(date: &str) -> Option<f64> {
    let (day, time) = date.split_once('T').unwrap_or((date, ""));
    let mut parts = day.split('-').map(|p| p.parse::<i64>().ok());
    let (year, month, d) = (parts.next()??, parts.next()??, parts.next()??);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    // Excel's own 29 February 1900.
    let february = if leap || year == 1900 { 29 } else { 28 };
    let month_days = [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let last = *month_days.get(usize::try_from(month - 1).ok()?)?;
    if parts.next().is_some() || !(1..=last).contains(&d) || !(1900..=9999).contains(&year) {
        return None;
    }
    // Days from the civil date, counting years from March.
    let (y, m) = if month <= 2 { (year - 1, month + 9) } else { (year, month - 3) };
    let days = 365 * y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + (153 * m + 2) / 5 + d;
    // 30 December 1899 by the same count.
    const EPOCH: i64 = 365 * 1899 + 474 - 18 + 4 + (153 * 9 + 2) / 5 + 30;
    let days = days - EPOCH - i64::from(year == 1900 && month <= 2);
    let mut clock = time.trim_end_matches('Z').split(':').map(|p| p.parse::<f64>().ok());
    let seconds = match (clock.next(), clock.next(), clock.next()) {
        (Some(Some(h)), Some(Some(min)), s) => {
            let s = s.flatten().unwrap_or(0.0);
            if !((0.0..24.0).contains(&h) && (0.0..60.0).contains(&min) && (0.0..60.0).contains(&s)) {
                return None;
            }
            h * 3600.0 + min * 60.0 + s
        }
        (Some(None), None, None) if time.is_empty() => 0.0,
        _ => return None,
    };
    Some(days as f64 + seconds / 86_400.0)
}

/// The column (from 0) of a cell reference: 2 for "C7".
fn column(reference: &str) -> Option<u16> {
    let letters = reference.bytes().take_while(u8::is_ascii_alphabetic).count();
    if letters == 0 || letters > 3 {
        return None;
    }
    let n = reference[..letters].bytes().fold(0u32, |n, b| n * 26 + u32::from(b.to_ascii_uppercase() - b'A') + 1);
    u16::try_from(n - 1).ok()
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    /// A zip of `parts`: each part's name and text.
    fn zipped(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, text) in parts {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

    /// A workbook of one sheet "Sheet1" holding `rows` (the inside of its
    /// `<sheetData>`), with the shared strings `strings` (the inside of
    /// `<sst>`).
    fn workbook(rows: &str, strings: &str) -> Vec<u8> {
        zipped(&[
            (
                "xl/workbook.xml",
                &format!(
                    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="{MAIN}" xmlns:r="{REL}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#
                ),
            ),
            (
                "xl/_rels/workbook.xml.rels",
                &format!(
                    r#"<Relationships xmlns="{PACKAGE}"><Relationship Id="rId1" Type="{REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="{REL}/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#
                ),
            ),
            (
                "xl/worksheets/sheet1.xml",
                &format!(r#"<worksheet xmlns="{MAIN}"><sheetData>{rows}</sheetData></worksheet>"#),
            ),
            ("xl/sharedStrings.xml", &format!(r#"<sst xmlns="{MAIN}">{strings}</sst>"#)),
        ])
    }

    /// The first sheet's cells as (reference-like place, value, formula).
    fn read(bytes: &[u8]) -> Vec<(u32, u16, Value, Option<String>)> {
        let mut book = open(bytes).unwrap();
        book.cells(0).unwrap().into_iter().map(|c| (c.row, c.col, c.value, c.formula)).collect()
    }

    fn text(s: &str) -> Value {
        Value::Text(s.to_string())
    }

    #[test]
    fn shared_strings_join_rich_runs_and_skip_phonetics() {
        let strings = concat!(
            "<si><t>بلاط</t></si>",
            r#"<si><r><rPr><b/></rPr><t xml:space="preserve">بلاط </t></r><r><t>تيرازو</t></r>"#,
            r#"<rPh sb="0" eb="1"><t>not read</t></rPh><phoneticPr fontId="1"/></si>"#,
            "<si><t/></si>",
        );
        let rows = concat!(
            r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s" s="4"><v>1</v></c></row>"#,
            r#"<row r="3"><c r="C3" t="s"><v>2</v></c><c r="D3" s="2"/></row>"#,
        );
        assert_eq!(
            read(&workbook(rows, strings)),
            [(0, 0, text("بلاط"), None), (0, 1, text("بلاط تيرازو"), None), (2, 2, text(""), None)]
        );
        // A string the workbook doesn't have.
        let bytes = workbook(r#"<row r="1"><c r="A1" t="s"><v>7</v></c></row>"#, strings);
        let mut book = open(&bytes).unwrap();
        assert_eq!(book.cells(0), Err(ReadError::Damaged("xl/worksheets/sheet1.xml: no shared string 7".to_string())));
    }

    #[test]
    fn inline_strings_read() {
        // Written by other programs, with no shared strings and, here, no
        // references: each row and cell follows the one before.
        let rows = concat!(
            r#"<row><c t="inlineStr"><is><t>البند</t></is></c><c t="inlineStr"><is><r><t>وصف </t></r><r><t>البند</t></r></is></c></row>"#,
            r#"<row><c><v>1</v></c></row>"#,
            r#"<row r="5"><c r="B5" t="inlineStr"><is><t>م2</t></is></c><c><v>2</v></c></row>"#,
            r#"<row><c><v>3</v></c></row>"#,
        );
        assert_eq!(
            read(&workbook(rows, "")),
            [
                (0, 0, text("البند"), None),
                (0, 1, text("وصف البند"), None),
                (1, 0, Value::Number(1.0), None),
                (4, 1, text("م2"), None),
                (4, 2, Value::Number(2.0), None),
                (5, 0, Value::Number(3.0), None),
            ]
        );
    }

    #[test]
    fn numbers_read_as_written() {
        let rows = concat!(
            r#"<row r="1"><c r="A1"><v>11</v></c><c r="B1" t="n"><v>2.5</v></c><c r="C1"><v>0.30000000000000004</v></c>"#,
            r#"<c r="D1"><v>45658</v></c><c r="E1"><v>-1307.588</v></c><c r="F1"><v>1.5E-3</v></c><c r="G1"><v>-0</v></c>"#,
            r#"<c r="H1" t="d"><v>2026-12-09T00:00:00Z</v></c><c r="XFD1"><v>1</v></c></row>"#,
        );
        let cells = read(&workbook(rows, ""));
        let shown: Vec<String> = cells.iter().map(|c| c.2.text()).collect();
        // An item numbered 11 reads "11", never "11.0", a sum reads to
        // Excel's 15 digits, and a date written out is the number any
        // other workbook stores for it.
        assert_eq!(shown, ["11", "2.5", "0.3", "45658", "-1307.588", "0.0015", "0", "46365", "1"]);
        assert_eq!(cells[0].2, Value::Number(11.0));
        assert_eq!(cells[7].2, Value::Number(46365.0));
        assert_eq!(cells[8].1, 16_383, "the last column");
        assert_eq!((Value::Bool(true).text(), Value::Error("#REF!".into()).text()), ("TRUE".into(), "#REF!".into()));
    }

    #[test]
    fn formulas_give_cached_values() {
        let rows = concat!(
            r#"<row r="1"><c r="A1"><v>2</v></c><c r="B1"><f t="shared" ref="B1:B2" si="0">A1*2</f><v>4</v></c></row>"#,
            r#"<row r="2"><c r="A2"><v>3</v></c><c r="B2"><f t="shared" si="0"/><v>6</v></c></row>"#,
            r#"<row r="3"><c r="A3" t="str"><f>A1&amp;"م"</f><v>2م</v></c><c r="B3" t="b"><f>A1&gt;1</f><v>1</v></c>"#,
            r##"<c r="C3" t="e"><f>1/0</f><v>#DIV/0!</v></c><c r="D3"><f>SUM(A1:A2)</f></c><c r="E3" t="b"><v>0</v></c></row>"##,
        );
        let formula = |s: &str| Some(s.to_string());
        assert_eq!(
            read(&workbook(rows, "")),
            [
                (0, 0, Value::Number(2.0), None),
                (0, 1, Value::Number(4.0), formula("A1*2")),
                (1, 0, Value::Number(3.0), None),
                // The shared formula's text is on its first cell.
                (1, 1, Value::Number(6.0), formula("")),
                (2, 0, text("2م"), formula("A1&\"م\"")),
                (2, 1, Value::Bool(true), formula("A1>1")),
                (2, 2, Value::Error("#DIV/0!".into()), formula("1/0")),
                // Never calculated: no result was saved with it.
                (2, 3, text(""), formula("SUM(A1:A2)")),
                (2, 4, Value::Bool(false), None),
            ]
        );
    }

    #[test]
    fn hidden_sheets_are_skipped() {
        let sheet = |v: u32| {
            format!(
                r#"<worksheet xmlns="{MAIN}"><sheetData><row r="1"><c r="A1"><v>{v}</v></c></row></sheetData></worksheet>"#
            )
        };
        let bytes = zipped(&[
            (
                "xl/workbook.xml",
                &format!(
                    concat!(
                        r#"<workbook xmlns="{}" xmlns:rel="{}"><sheets>"#,
                        r#"<sheet name="old" sheetId="1" state="hidden" rel:id="rId1"/>"#,
                        r#"<sheet name="chart" sheetId="2" rel:id="rId2"/>"#,
                        r#"<sheet name="جدول الكميات" sheetId="3" state="visible" rel:id="rId3"/>"#,
                        r#"<sheet name="secret" sheetId="4" state="veryHidden" rel:id="rId4"/>"#,
                        r#"<sheet name="last" sheetId="5" rel:id="rId5"/>"#,
                        "</sheets></workbook>"
                    ),
                    MAIN, REL
                ),
            ),
            (
                "xl/_rels/workbook.xml.rels",
                &format!(
                    concat!(
                        r#"<Relationships xmlns="{0}">"#,
                        r#"<Relationship Id="rId1" Type="{1}/worksheet" Target="worksheets/sheet1.xml"/>"#,
                        r#"<Relationship Id="rId2" Type="{1}/chartsheet" Target="chartsheets/sheet1.xml"/>"#,
                        // An absolute target, and one spelt in another case.
                        r#"<Relationship Id="rId3" Type="{1}/worksheet" Target="/xl/worksheets/sheet3.xml"/>"#,
                        r#"<Relationship Id="rId4" Type="{1}/worksheet" Target="worksheets/sheet4.xml"/>"#,
                        r#"<Relationship Id="rId5" Type="{1}/worksheet" Target="./worksheets/../worksheets/Sheet5.xml"/>"#,
                        "</Relationships>"
                    ),
                    PACKAGE, REL
                ),
            ),
            ("xl/worksheets/sheet1.xml", &sheet(1)),
            ("xl/worksheets/sheet3.xml", &sheet(3)),
            ("xl/worksheets/sheet4.xml", &sheet(4)),
            ("xl/worksheets/sheet5.xml", &sheet(5)),
        ]);
        let mut book = open(&bytes).unwrap();
        let names: Vec<&str> = book.sheets().iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["جدول الكميات", "last"]);
        assert_eq!(book.cells(0).unwrap()[0].value, Value::Number(3.0));
        assert_eq!(book.cells(1).unwrap()[0].value, Value::Number(5.0));
        assert_eq!(book.cells(2), Err(ReadError::Damaged("no sheet 3".to_string())));
        assert_eq!(book.custom_property("Etqan Toolkit bill"), None);
    }

    #[test]
    fn strict_workbooks_read_the_same() {
        // "Strict Open XML Spreadsheet" names its elements and
        // relationships in other namespaces.
        const MAIN: &str = "http://purl.oclc.org/ooxml/spreadsheetml/main";
        const REL: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
        let bytes = zipped(&[
            (
                "xl/workbook.xml",
                &format!(
                    r#"<x:workbook xmlns:x="{MAIN}" xmlns:r="{REL}"><x:sheets><x:sheet name="ورقة1" sheetId="1" r:id="rId1"/></x:sheets></x:workbook>"#
                ),
            ),
            (
                "xl/_rels/workbook.xml.rels",
                &format!(
                    r#"<Relationships xmlns="{PACKAGE}"><Relationship Id="rId1" Type="{REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="{REL}/sharedStrings" Target="strings.xml"/></Relationships>"#
                ),
            ),
            (
                "xl/worksheets/sheet1.xml",
                &format!(
                    r#"<x:worksheet xmlns:x="{MAIN}"><x:sheetData><x:row r="2"><x:c r="B2" t="s"><x:v>0</x:v></x:c></x:row></x:sheetData></x:worksheet>"#
                ),
            ),
            // The strings' part is the one the relationships name.
            ("xl/strings.xml", &format!(r#"<x:sst xmlns:x="{MAIN}"><x:si><x:t>الوحدة</x:t></x:si></x:sst>"#)),
        ]);
        assert_eq!(read(&bytes), [(1, 1, text("الوحدة"), None)]);
    }

    #[test]
    fn dates_written_as_text_are_the_same_numbers() {
        // 4 January 2026 is 46026 in every workbook; "Strict" ones write
        // the date out.
        assert_eq!(serial("2026-01-04"), Some(46026.0));
        assert_eq!(serial("2026-01-04T00:00:00Z"), Some(46026.0));
        assert_eq!(serial("2026-12-09T06:00:00"), Some(46365.25));
        assert_eq!(serial("2026-12-09T06:00:30"), Some(46365.25 + 30.0 / 86_400.0));
        assert_eq!(serial("1900-03-01"), Some(61.0));
        assert_eq!(serial("2024-02-29"), Some(45351.0));
        // A year that ends a century leaps only every fourth of them.
        assert_eq!(serial("2000-02-29"), Some(36585.0));
        assert_eq!(serial("2100-03-01"), Some(73110.0));
        assert_eq!(serial("9999-12-31"), Some(2958465.0));
        // Before March 1900 Excel is a day behind the calendar: it counts a
        // 29 February that year.
        assert_eq!(serial("1900-01-01"), Some(1.0));
        assert_eq!(serial("1900-02-28"), Some(59.0));
        assert_eq!(serial("1900-02-29"), Some(60.0));
        // Excel has no dates before 1900.
        let not_dates = [
            "",
            "2026",
            "2026-13-01",
            "2026-12-32",
            "2026-02-29",
            "2100-02-29",
            "2026-04-31",
            "2026-01-00",
            "10000-01-01",
            "1899-12-31",
            "2026-01-04T24:00",
            "2026-01-04T06:60",
            "2026-01-04T06:00:60",
            "2026-01-04Tinf:0",
            "2026-01-04Tnan:0",
            "2026-01-04-05",
            "4-1",
            "2026-01-04Tnoon",
            "abcd-ef-gh",
        ];
        for not_a_date in not_dates {
            assert_eq!(serial(not_a_date), None, "{not_a_date}");
        }
        let rows = r#"<row r="1"><c r="A1" t="d"><v>2026-01-04T00:00:00Z</v></c><c r="B1" t="d"><v>soon</v></c></row>"#;
        let values: Vec<Value> = read(&workbook(rows, "")).into_iter().map(|c| c.2).collect();
        assert_eq!(values, [Value::Number(46026.0), text("soon")]);
    }

    #[test]
    fn custom_properties_read() {
        // Written by the library the app's bills are written with.
        let mut book = rust_xlsxwriter::Workbook::new();
        let properties = rust_xlsxwriter::DocProperties::new()
            .set_custom_property("Etqan Toolkit bill", "1")
            .set_custom_property("Etqan floor", "الأرضي");
        book.set_properties(&properties);
        let sheet = book.add_worksheet().set_name("جدول الكميات").unwrap();
        sheet.write_string(2, 0, "المشروع /").unwrap();
        sheet.write_number(9, 2, 1307.59).unwrap();
        sheet
            .write_formula(9, 5, rust_xlsxwriter::Formula::new("=ROUND(N(C10)*N(E10),2)").set_result("13075.9"))
            .unwrap();
        book.add_worksheet().set_name("hidden").unwrap().set_hidden(true);
        let bytes = book.save_to_buffer().unwrap();
        let mut book = open(&bytes).unwrap();
        assert_eq!(book.custom_property("Etqan Toolkit bill"), Some("1"));
        assert_eq!(book.custom_property("Etqan floor"), Some("الأرضي"));
        assert_eq!(book.custom_property("Etqan area"), None);
        assert_eq!(book.sheets().len(), 1);
        assert_eq!(book.sheets()[0].name, "جدول الكميات");
        assert_eq!(
            book.cells(0).unwrap(),
            [
                Cell { row: 2, col: 0, value: text("المشروع /"), formula: None },
                Cell { row: 9, col: 2, value: Value::Number(1307.59), formula: None },
                Cell {
                    row: 9,
                    col: 5,
                    value: Value::Number(13075.9),
                    formula: Some("ROUND(N(C10)*N(E10),2)".to_string())
                },
            ]
        );
    }

    #[test]
    fn escapes_are_decoded() {
        assert_eq!(unescape("سطر_x000D_\nسطر"), "سطر\r\nسطر");
        assert_eq!(unescape("_x005F_x000D_"), "_x000D_", "an escaped underscore keeps the text as typed");
        assert_eq!(unescape("a_x0041__x0042_"), "aAB");
        // Not escapes: too short, not hex, no closing underscore, a lone
        // half of a pair.
        for plain in ["_x00", "a_xyz_", "_x000D", "_x12G4_", "_xD83D_", "plan_x", "م_x"] {
            assert_eq!(unescape(plain), plain);
        }
        let strings = "<si><t>بلاط_x000D_\nتيرازو</t></si>";
        let rows = concat!(
            r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="str"><f>A1</f><v>a_x0009_b</v></c>"#,
            r#"<c r="C1" t="inlineStr"><is><t>c_x000A_d</t></is></c></row>"#,
        );
        let values: Vec<Value> = read(&workbook(rows, strings)).into_iter().map(|c| c.2).collect();
        assert_eq!(values, [text("بلاط\r\nتيرازو"), text("a\tb"), text("c\nd")]);
    }

    #[test]
    fn compound_files_are_told_apart() {
        let error = |bytes: &[u8]| open(bytes).err();
        let mut xls = COMPOUND.to_vec();
        xls.extend([0u8; 600]);
        xls.extend("Workbook".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(error(&xls), Some(ReadError::OldXls));
        let mut protected = xls.clone();
        protected.extend("EncryptedPackage".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(error(&protected), Some(ReadError::Password));
        // Not a zip at all, and a zip of something else.
        assert_eq!(error(b""), Some(ReadError::NotAWorkbook));
        assert_eq!(error(b"item,description,unit\n4-1,tiles,m2\n"), Some(ReadError::NotAWorkbook));
        assert_eq!(error(&zipped(&[("word/document.xml", "<document/>")])), Some(ReadError::NotAWorkbook));
        assert_eq!(ReadError::OldXls.to_string(), "it is in the old Excel format (.xls)");
    }

    #[test]
    fn oversized_parts_are_refused() {
        let rows: String =
            (1..=40).map(|r| format!(r#"<row r="{r}"><c r="A{r}"><v>{r}</v></c><c r="B{r}" s="1"/></row>"#)).collect();
        let bytes = workbook(&rows, "");
        let within =
            |limits: Limits| open_within(&bytes, limits).and_then(|mut book| book.cells(0)).map(|cells| cells.len());
        assert_eq!(within(LIMITS), Ok(40));
        // The whole file, one part unzipped, one part's XML, and the rows.
        assert_eq!(within(Limits { file: bytes.len() as u64 - 1, ..LIMITS }), Err(ReadError::TooLarge));
        assert_eq!(within(Limits { file: bytes.len() as u64, ..LIMITS }), Ok(40));
        assert_eq!(within(Limits { part: 1500, ..LIMITS }), Err(ReadError::TooLarge));
        assert_eq!(within(Limits { nodes: 100, ..LIMITS }), Err(ReadError::TooLarge));
        assert_eq!(within(Limits { rows: 39, ..LIMITS }), Err(ReadError::TooLarge));
        assert_eq!(within(Limits { rows: 40, ..LIMITS }), Ok(40));
        // One string in many cells is as much text as the cells show.
        let long = format!("<si><t>{}</t></si>", "x".repeat(600));
        let cells = |n: usize| -> String {
            (1..=n).map(|r| format!(r#"<row r="{r}"><c r="A{r}" t="s"><v>0</v></c></row>"#)).collect()
        };
        let held = |n: usize| {
            let bytes = workbook(&cells(n), &long);
            open_within(&bytes, Limits { part: 1500, ..LIMITS })
                .and_then(|mut book| book.cells(0))
                .map(|cells| cells.len())
        };
        assert_eq!((held(2), held(3)), (Ok(2), Err(ReadError::TooLarge)));
        // Rows with only styles don't count: a styled sheet has a million.
        let styled: String = (1..=60).map(|r| format!(r#"<row r="{r}"><c r="A{r}" s="1"/></row>"#)).collect();
        let bytes = workbook(&format!("{styled}{}", r#"<row r="1048576"><c r="A1048576"><v>1</v></c></row>"#), "");
        let mut book = open_within(&bytes, Limits { rows: 1, ..LIMITS }).unwrap();
        assert_eq!(book.cells(0).unwrap(), [Cell { row: 1_048_575, col: 0, value: Value::Number(1.0), formula: None }]);
    }

    #[test]
    fn rows_that_hold_nothing_are_not_counted() {
        // Rows hidden or formatted to the bottom of the sheet: each is
        // written out, and together they are larger than a part may be.
        let empty: String = (3..=400)
            .map(|r| format!(r#"<row r="{r}" spans="1:6" s="1" customFormat="1" hidden="1" x14ac:dyDescent="0.25"/>"#))
            .collect();
        let rows = format!(
            r#"<row r="1"><c r="A1"><v>1</v></c></row><row r="2" hidden="1"><c r="B2"><v>2</v></c></row>{empty}<row r="401"><c r="A401"><v>3</v></c></row>"#
        );
        let bytes = zipped(&[
            (
                "xl/workbook.xml",
                &format!(
                    r#"<workbook xmlns="{MAIN}" xmlns:r="{REL}"><sheets><sheet name="A" r:id="rId1"/></sheets></workbook>"#
                ),
            ),
            (
                "xl/_rels/workbook.xml.rels",
                &format!(
                    r#"<Relationships xmlns="{PACKAGE}"><Relationship Id="rId1" Type="{REL}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#
                ),
            ),
            (
                "xl/worksheets/sheet1.xml",
                &format!(
                    r#"<worksheet xmlns="{MAIN}" xmlns:x14ac="http://schemas.microsoft.com/office/spreadsheetml/2009/9/ac"><sheetData>{rows}</sheetData></worksheet>"#
                ),
            ),
        ]);
        assert!(rows.len() > 30_000);
        let within = |limits: Limits| {
            open_within(&bytes, limits)
                .and_then(|mut book| book.cells(0))
                .map(|cells| cells.iter().map(|c| (c.row, c.col)).collect::<Vec<_>>())
        };
        // What is kept fits a part of 1,000 bytes; the rows of a sheet twice
        // as long as a sheet may be are not waded through.
        assert_eq!(within(Limits { part: 1000, ..LIMITS }), Ok(vec![(0, 0), (1, 1), (400, 0)]));
        assert_eq!(within(Limits { part: 1000, sheet: 15_000, ..LIMITS }), Err(ReadError::TooLarge));
        // A row that holds a cell is kept whatever else it says, and so is
        // a row without its number: the rows after it are counted from it.
        let numbered = r#"<row hidden="1"/><row><c><v>2</v></c></row>"#;
        assert_eq!(read(&workbook(numbered, "")), [(1, 0, Value::Number(2.0), None)]);
    }

    #[test]
    fn cells_that_hold_nothing_are_not_counted() {
        // A border drawn down to the sheet's last row: each row is written
        // with its cells, and none of them has a value. So is a row opened
        // and closed around nothing.
        let bordered: String = (3..=400)
            .map(|r| {
                let cells: String = "ABCDEF".chars().map(|c| format!(r#"<c r="{c}{r}" s="3"/>"#)).collect();
                format!("<row r=\"{r}\" spans=\"1:6\">\n  {cells}\n</row>\n")
            })
            .collect();
        let rows = format!(
            r#"<row r="1"><c r="A1" s="3"/><c r="B1"><v>1</v></c><c r="C1" s="3"/></row><row r="2" hidden="1"></row>{bordered}<row r="401"><c r="A401"><v>3</v></c></row>"#
        );
        assert!(rows.len() > 30_000);
        let within = |rows: &str, limits: Limits| {
            open_within(&workbook(rows, ""), limits)
                .and_then(|mut book| book.cells(0))
                .map(|cells| cells.iter().map(|c| (c.row, c.col)).collect::<Vec<_>>())
        };
        // What is kept fits a part of 1,000 bytes.
        assert_eq!(within(&rows, Limits { part: 1000, ..LIMITS }), Ok(vec![(0, 1), (400, 0)]));
        // A cell without its place is kept: the cells after it are counted
        // from it. And so is a row with words between its cells.
        assert_eq!(within(r#"<row r="1"><c s="3"/><c><v>2</v></c></row>"#, LIMITS), Ok(vec![(0, 1)]));
        let worded = r#"<row r="1"><c r="A1" s="3"/>x</row><row><c><v>2</v></c></row>"#;
        assert!(matches!(within(worded, LIMITS), Ok(cells) if cells == [(1, 0)]));
        // So is one with words before an empty cell.
        let worded = r#"<row r="1">x<c r="A1" s="3"/></row><row><c><v>2</v></c></row>"#;
        assert!(matches!(within(worded, LIMITS), Ok(cells) if cells == [(1, 0)]));
        // A row without its number that holds nothing is kept too.
        assert_eq!(within(r#"<row hidden="1"></row><row><c><v>2</v></c></row>"#, LIMITS), Ok(vec![(1, 0)]));
        // What is typed before an empty row's tag stays: a comment's
        // opener, and the row commented out after it stays out.
        for empty in [r#"<row r="2"></row>"#, r#"<row r="2" hidden="1"/>"#] {
            let commented = format!(
                r#"<row r="1"><c r="A1"><v>1</v></c></row><!-- {empty}<row r="2"><c r="A2"><v>9</v></c></row> --><row r="3"><c r="A3"><v>3</v></c></row>"#
            );
            assert_eq!(within(&commented, LIMITS), Ok(vec![(0, 0), (2, 0)]), "{empty}");
        }
        // A part that never closes a tag is not read past what a part may be.
        let endless = format!(r#"<row r="1"><c r="A1"><v>1</v></c></row>{}"#, "a".repeat(5000));
        assert_eq!(within(&endless, Limits { part: 1000, ..LIMITS }), Err(ReadError::TooLarge));
        assert_eq!(within(&endless, LIMITS), Ok(vec![(0, 0)]));
    }

    #[test]
    fn damaged_workbooks_say_where() {
        let cells = |rows: &str| open(&workbook(rows, "")).and_then(|mut book| book.cells(0));
        let damaged = |what: &str| Err(ReadError::Damaged(format!("xl/worksheets/sheet1.xml: {what}")));
        assert_eq!(cells(r#"<row r="0"><c r="A1"><v>1</v></c></row>"#), damaged("a row's number"));
        assert_eq!(cells(r#"<row r="1048577"><c><v>1</v></c></row>"#), damaged("a row past Excel's last"));
        assert_eq!(cells(r#"<row r="1"><c r="1A"><v>1</v></c></row>"#), damaged("a cell's reference"));
        assert_eq!(cells(r#"<row r="1"><c r="XFE1"><v>1</v></c></row>"#), damaged("a column past Excel's last"));
        assert_eq!(cells(r#"<row r="1"><c r="ABCD1"><v>1</v></c></row>"#), damaged("a cell's reference"));
        assert!(
            matches!(cells("<row"), Err(ReadError::Damaged(what)) if what.starts_with("xl/worksheets/sheet1.xml: "))
        );
        // A document type is never followed.
        let with_dtd = zipped(&[("xl/workbook.xml", r#"<!DOCTYPE workbook [<!ENTITY a "aaaa">]><workbook/>"#)]);
        assert!(
            matches!(open(&with_dtd).err(), Some(ReadError::Damaged(what)) if what.starts_with("xl/workbook.xml: "))
        );
        // A sheet whose part isn't named, and one whose part isn't there.
        let part = |rels: &str, sheets: &[(&str, &str)]| {
            let mut parts = vec![
                (
                    "xl/workbook.xml",
                    format!(
                        r#"<workbook xmlns="{MAIN}" xmlns:r="{REL}"><sheets><sheet name="A" r:id="rId1"/></sheets></workbook>"#
                    ),
                ),
                ("xl/_rels/workbook.xml.rels", format!(r#"<Relationships xmlns="{PACKAGE}">{rels}</Relationships>"#)),
            ];
            parts.extend(sheets.iter().map(|(name, text)| (*name, text.to_string())));
            let parts: Vec<(&str, &str)> = parts.iter().map(|(name, text)| (*name, text.as_str())).collect();
            zipped(&parts)
        };
        assert_eq!(
            open(&part("", &[])).err(),
            Some(ReadError::Damaged("xl/workbook.xml: sheet A has no part".to_string()))
        );
        let rel = format!(r#"<Relationship Id="rId1" Type="{REL}/worksheet" Target="worksheets/sheet1.xml"/>"#);
        let bytes = part(&rel, &[]);
        let mut book = open(&bytes).unwrap();
        assert_eq!(book.cells(0), Err(ReadError::Damaged("xl/worksheets/sheet1.xml is missing".to_string())));
        // Not text.
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("xl/workbook.xml", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(&[0xFF, 0xFE, 0x00]).unwrap();
        let bytes = zip.finish().unwrap().into_inner();
        assert_eq!(open(&bytes).err(), Some(ReadError::Damaged("xl/workbook.xml: not UTF-8 text".to_string())));
    }
}
