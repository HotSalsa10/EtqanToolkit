//! Bills of quantities from rooms (ADR-0006). The engineer gives each room a
//! type and each type its finishes; a finish is a BOQ item measured on the
//! room: its floor or ceiling area, its walls to a height, or their length.
//!
//! Open spaces that take several finishes (carpet and walkways in one hall,
//! a double-height part beside a ceiling) are divided by boundaries the
//! engineer draws. A line drawn across a space divides it as a wall would,
//! but is never a wall itself ([`crate::Room::wall_m`]). A closed outline
//! makes one space of everything inside it (a WC block with its cubicles,
//! as the engineer hatches it), and where it runs along drawn lines, those
//! are its walls.

use std::collections::BTreeMap;
use std::sync::Arc;

use etk_drawing::Rect;
use serde::{Deserialize, Serialize};

use crate::items::{
    BillRow, ItemKey, ItemList, UnitKind, item_key, item_label, label_agrees, search_text, short_text, unit_kind,
};
use crate::{Found, Label, Plan, Room};

/// What the engineer adds to a drawing's rooms. Saved with the drawing's
/// state, never in the DWG.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Setup {
    /// Boundary lines, each a run of points in drawing units; closed when
    /// the last point is the first.
    pub boundaries: Vec<Vec<[f64; 2]>>,
    /// Tags placed by the engineer, for spaces the drawing doesn't name.
    pub tags: Vec<Tag>,
    pub types: Vec<RoomType>,
    /// Room number → type name.
    pub assign: BTreeMap<String, String>,
    /// Room name ([`name_key`]) → type name, for rooms without a number:
    /// every room of that name takes the type. Left out of files when empty.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub assign_by_name: BTreeMap<String, String>,
    /// The layer room tags are read from, when the engineer chose one;
    /// `None` finds it ([`crate::plan_named`]). Left out of files when not
    /// chosen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub names_layer: Option<String>,
    /// The office's item list (ADR-0007), shared by every undo step. Left
    /// out of files when there is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_list: Option<Arc<ItemList>>,
}

/// What a room's type is kept under: its number, or its name when it has
/// none. Rooms named the same without a number share a type, so "Bath" is
/// typed once for every bath. A number can't shift to another room when a
/// boundary splits a space or the drawing is revised, as made-up numbers
/// would; a name survives both.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RoomKey {
    Number(String),
    /// As [`name_key`] gives it.
    Name(String),
}

impl RoomKey {
    /// `None` for a room with neither number nor name.
    pub fn of(room: &Room) -> Option<RoomKey> {
        if !room.number.trim().is_empty() {
            Some(RoomKey::Number(room.number.clone()))
        } else {
            let name = name_key(&room.name);
            (!name.is_empty()).then_some(RoomKey::Name(name))
        }
    }
}

/// A room name as types are kept under it: spaces trimmed and joined, Latin
/// letters in capitals, so "Bed  room" is "BED ROOM"; "Bedroom" stays apart.
pub fn name_key(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ").to_uppercase()
}

/// A room tag placed by the engineer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tag {
    pub number: String,
    #[serde(default)]
    pub name: String,
    /// Where it is, in drawing units.
    pub at: [f64; 2],
}

/// A kind of room and what it is finished with.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RoomType {
    pub name: String,
    /// None means the room is typed but counts towards no item (a shaft, the outside).
    #[serde(default)]
    pub finishes: Vec<Finish>,
}

/// One BOQ item and how it is measured on a room.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finish {
    /// The item as the BOQ names it, its number first ("3-1 Gypsum ceilings").
    pub item: String,
    pub measure: Measure,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Measure {
    /// The room's area.
    Floor,
    /// The room's area, as a ceiling.
    Ceiling,
    /// The room's wall length times a height, in metres.
    Walls { height_m: f64 },
    /// The room's wall length (skirting, cornices).
    WallLength,
}

impl Measure {
    pub fn unit(self) -> &'static str {
        match self {
            Measure::Floor | Measure::Ceiling | Measure::Walls { .. } => "m²",
            Measure::WallLength => "m",
        }
    }

    /// The kind of unit it gives: an area, or a length along the walls.
    pub fn kind(self) -> UnitKind {
        match self {
            Measure::Floor | Measure::Ceiling | Measure::Walls { .. } => UnitKind::Area,
            Measure::WallLength => UnitKind::Length,
        }
    }
}

impl Setup {
    /// `plan`, found in `area`, with the boundaries and tags drawn on it,
    /// so what was drawn on one floor of a sheet stays there. A boundary
    /// counts where it reaches the area or the walls taken with it (a wall
    /// that reaches into the area is taken whole, and so is the room it
    /// closes); a tag counts inside the area, as the drawing's own do.
    ///
    /// An open line is lengthened by 1 cm at each end, so one that stops at
    /// a wall's face, as a click on it can, still crosses the room's
    /// outline. Tags are written 0.3 m tall, a name line under its number.
    pub fn apply(&self, plan: &Plan, unit_m: f64, area: Rect) -> Plan {
        let mut out = plan.clone();
        // A boundary counts where it reaches the area or the walls taken.
        let mut near = area;
        for p in plan.lines.iter().flatten() {
            near.include(*p);
        }
        let reaches = |b: &[[f64; 2]]| {
            let mut r = Rect::EMPTY;
            b.iter().for_each(|&p| r.include(p));
            r.intersects(&near)
        };
        let inside =
            |p: [f64; 2]| (area.min[0]..=area.max[0]).contains(&p[0]) && (area.min[1]..=area.max[1]).contains(&p[1]);
        let reach = 0.01 / unit_m;
        let beyond = |from: [f64; 2], to: [f64; 2]| {
            let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
            let len = dx.hypot(dy);
            if len > 0.0 { [to[0] + dx / len * reach, to[1] + dy / len * reach] } else { to }
        };
        for b in self.boundaries.iter().filter(|b| reaches(b)) {
            if b.len() >= 4 && b.first() == b.last() {
                out.zones.push(b.clone());
            } else if b.len() >= 2 {
                let mut b = b.clone();
                let n = b.len();
                b[0] = beyond(b[1], b[0]);
                b[n - 1] = beyond(b[n - 2], b[n - 1]);
                out.splits.extend(b.windows(2).map(|w| [w[0], w[1]]));
            }
        }
        let height = 0.3 / unit_m;
        for t in self.tags.iter().filter(|t| inside(t.at)) {
            out.labels.push(Label { text: t.number.clone(), at: t.at, height });
            if !t.name.trim().is_empty() {
                out.labels.push(Label { text: t.name.clone(), at: [t.at[0], t.at[1] - 1.5 * height], height });
            }
        }
        out
    }

    /// The type given to `room`: by its number, or by its name when it has
    /// none ([`RoomKey`]).
    pub fn type_of(&self, room: &Room) -> Option<&RoomType> {
        self.type_for(&RoomKey::of(room)?)
    }

    /// The type kept under `key`.
    pub fn type_for(&self, key: &RoomKey) -> Option<&RoomType> {
        let name = self.assigned(key)?;
        self.types.iter().find(|t| &t.name == name)
    }

    /// The name of the type kept under `key`, whether or not that type
    /// still exists.
    pub fn assigned(&self, key: &RoomKey) -> Option<&String> {
        match key {
            RoomKey::Number(n) => self.assign.get(n),
            RoomKey::Name(n) => self.assign_by_name.get(n),
        }
    }

    /// Keep the type named `name` under `key`, or none.
    pub fn set_type(&mut self, key: &RoomKey, name: Option<&str>) {
        let (map, k) = match key {
            RoomKey::Number(n) => (&mut self.assign, n),
            RoomKey::Name(n) => (&mut self.assign_by_name, n),
        };
        match name {
            Some(name) => {
                map.insert(k.clone(), name.to_string());
            }
            None => {
                map.remove(k);
            }
        }
    }

    /// Every assignment, by number then by name: for renaming or deleting a
    /// type everywhere.
    pub fn assignments_mut(&mut self) -> impl Iterator<Item = &mut String> {
        self.assign.values_mut().chain(self.assign_by_name.values_mut())
    }

    /// Drop every assignment to the type named `name`.
    pub fn unassign(&mut self, name: &str) {
        self.assign.retain(|_, t| t != name);
        self.assign_by_name.retain(|_, t| t != name);
    }

    /// The setup in a room setup file, whatever drawing it was made on.
    pub fn read(path: &std::path::Path) -> anyhow::Result<Setup> {
        Ok(Saved::read(path)?.setup)
    }

    pub fn write(&self, path: &std::path::Path) -> anyhow::Result<()> {
        Saved { setup: self.clone(), drawing: None }.write(path)
    }

    /// Add `types` to this setup's. One with a name already here gives that
    /// type its finishes, so the rooms that have it keep it; the others are
    /// added after the types here, which keep their colours. Their item
    /// `list` comes too when this setup has none; one here stays, and the
    /// finishes bind to it.
    pub fn take_types(&mut self, types: &[RoomType], list: Option<&Arc<ItemList>>) {
        for t in types {
            match self.types.iter_mut().find(|mine| mine.name == t.name) {
                Some(mine) => mine.finishes = t.finishes.clone(),
                None => self.types.push(t.clone()),
            }
        }
        if self.item_list.is_none() {
            self.item_list = list.cloned();
        }
    }

    /// Whether there is anything to add to a plan.
    pub fn changes_plan(&self) -> bool {
        !self.boundaries.is_empty() || !self.tags.is_empty()
    }
}

/// A room setup file (DESIGN §5.2c): the setup, and the drawing it was
/// made on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Saved {
    pub setup: Setup,
    /// The drawing's file name ("D01.dwg"). Files made outside the app may
    /// not say.
    pub drawing: Option<String>,
}

/// How a [`Saved`] setup is written: the setup's own fields, with the
/// drawing's name first.
#[derive(Serialize, Deserialize)]
struct SavedFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    drawing: Option<String>,
    #[serde(flatten)]
    setup: Setup,
}

impl Saved {
    pub fn read(path: &std::path::Path) -> anyhow::Result<Saved> {
        Saved::from_json(&std::fs::read_to_string(path)?)
    }

    /// A room setup from its JSON. Anything else, even other JSON that
    /// would read as an empty setup, isn't one.
    pub fn from_json(json: &str) -> anyhow::Result<Saved> {
        let not_one = || anyhow::anyhow!("it isn't a room setup");
        let value: serde_json::Value = serde_json::from_str(json).map_err(|_| not_one())?;
        if !value.get("types").is_some_and(serde_json::Value::is_array) {
            return Err(not_one());
        }
        let file: SavedFile = serde_json::from_value(value).map_err(|_| not_one())?;
        Ok(Saved { setup: file.setup, drawing: file.drawing })
    }

    pub fn to_json(&self) -> anyhow::Result<String> {
        Ok(serde_json::to_string_pretty(&SavedFile { drawing: self.drawing.clone(), setup: self.setup.clone() })?)
    }

    /// Write the whole file or nothing: a temporary file beside it, then a
    /// rename over it.
    pub fn write(&self, path: &std::path::Path) -> anyhow::Result<()> {
        let json = self.to_json()?;
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let temp = path.with_file_name(format!(".{name}.tmp"));
        let written = std::fs::write(&temp, json).and_then(|()| std::fs::rename(&temp, path));
        if written.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        Ok(written?)
    }
}

/// The quantities of a set of rooms.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TakeOff {
    /// One per item and unit: in the item list's order, then the rest in
    /// their numbers' order.
    pub lines: Vec<Line>,
    /// Rooms without a type: counted in no item, listed so none is missed.
    pub untyped: Vec<usize>,
}

impl TakeOff {
    /// The rooms without a type as the engineer gives them one: by number,
    /// or by name for rooms without one, each name once ("Bath" for every
    /// untyped Bath). A room with neither shows its area.
    pub fn untyped_rooms(&self, found: &Found) -> Vec<String> {
        self.untyped_named(found, usize::MAX).0
    }

    /// The first `most` of [`Self::untyped_rooms`], and how many rooms the
    /// names left out stand for. Numbers come first, in their order, then
    /// names, then rooms with neither.
    pub fn untyped_named(&self, found: &Found, most: usize) -> (Vec<String>, usize) {
        let mut names: Vec<(Option<RoomKey>, String, usize)> = Vec::new();
        for &i in &self.untyped {
            let room = &found.rooms[i];
            let key = RoomKey::of(room);
            if let Some(known) = names.iter_mut().find(|(k, ..)| key.is_some() && *k == key) {
                known.2 += 1;
                continue;
            }
            let name = match &key {
                Some(RoomKey::Number(n)) => n.clone(),
                Some(RoomKey::Name(_)) => room.name.split_whitespace().collect::<Vec<_>>().join(" "),
                None => format!("{:.2} m²", room.area_m2),
            };
            names.push((key, name, 1));
        }
        names.sort_by_cached_key(|(key, name, _)| {
            let rank = match key {
                Some(RoomKey::Number(_)) => 0,
                Some(RoomKey::Name(_)) => 1,
                None => 2,
            };
            (rank, natural(name))
        });
        let named: usize = names.iter().take(most).map(|(.., rooms)| rooms).sum();
        (names.into_iter().take(most).map(|(_, name, _)| name).collect(), self.untyped.len() - named)
    }

    /// What the engineer should look at before handing in the bill, line by
    /// line. `list` is the one the lines were bound to.
    pub fn checks(&self, list: Option<&ItemList>) -> Vec<Check> {
        let mut out = Vec::new();
        for (i, l) in self.lines.iter().enumerate() {
            if l.texts.len() > 1 {
                out.push(Check::WrittenTwoWays { line: i });
            }
            match (l.binding, list) {
                (Binding::NotInList, _) => out.push(Check::NotInList { line: i }),
                (Binding::NotAnItem { .. }, _) => out.push(Check::NotAnItem { line: i }),
                (Binding::UnitDiffers { .. }, _) => out.push(Check::UnitDiffers { line: i }),
                (Binding::Unnumbered, _) => out.push(Check::Unnumbered { line: i }),
                (Binding::Bound { row }, Some(list)) => {
                    let Some(item) = list.rows.get(row) else { continue };
                    let section = list.section_title(row);
                    if let Some(t) = l.texts.iter().position(|t| !label_agrees(item.text(), section, item_label(t))) {
                        out.push(Check::LabelDiffers { line: i, text: t });
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// The line `finish` counts towards.
    pub fn line_of(&self, finish: &Finish) -> Option<usize> {
        let key = item_key(&finish.item)?;
        self.lines.iter().position(|l| l.key == key && l.unit == finish.measure.unit())
    }

    /// What to look at about `finish`, as the engineer reads it: its line's
    /// checks, and a label's only under the finish that wrote it.
    pub fn finish_notes(&self, finish: &Finish, list: Option<&ItemList>) -> Vec<String> {
        let Some(line) = self.line_of(finish) else { return Vec::new() };
        let written = finish.item.split_whitespace().collect::<Vec<_>>().join(" ");
        let own = |check: &Check| match *check {
            Check::LabelDiffers { text, .. } => self.lines[line].texts.get(text) == Some(&written),
            _ => true,
        };
        let checks = self.checks(list);
        checks.iter().filter(|c| c.line() == line && own(c)).map(|c| c.text(self, list)).collect()
    }
}

/// One BOQ item.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// The item as the first finish wrote it.
    pub item: String,
    pub unit: &'static str,
    pub quantity: f64,
    /// Each room's share, in room order.
    pub parts: Vec<Part>,
    /// What the line is matched by: its number, else its words.
    pub key: ItemKey,
    /// Every way the finishes wrote it, the first first, spaces joined.
    pub texts: Vec<String>,
    /// How it stands against the item list.
    pub binding: Binding,
}

/// How a line stands against the office's item list. Rows index
/// [`ItemList::rows`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binding {
    /// There is no list: the measure decides the unit.
    NoList,
    /// The list's item at `row`.
    Bound { row: usize },
    /// Numbered, but the list has no such number.
    NotInList,
    /// The number is the list's section, sub-heading or clause at `row`.
    NotAnItem { row: usize },
    /// The list's item at `row` is in a unit measured another way (an area
    /// item measured along the walls), or one the app can't measure.
    UnitDiffers { row: usize },
    /// No number to bind by.
    Unnumbered,
}

/// How an item `key`, measured in `kind`, stands against `list`. A number
/// the list has twice binds to its first item.
pub fn bind(list: Option<&ItemList>, key: &ItemKey, kind: UnitKind) -> Binding {
    let Some(list) = list else { return Binding::NoList };
    if !matches!(key, ItemKey::Number(_)) {
        return Binding::Unnumbered;
    }
    let mut other = None;
    for (row, r) in list.rows.iter().enumerate() {
        if item_key(r.number()).as_ref() != Some(key) {
            continue;
        }
        match r {
            BillRow::Item { unit, .. } if unit_kind(unit) == kind => return Binding::Bound { row },
            BillRow::Item { .. } => return Binding::UnitDiffers { row },
            _ => {
                other.get_or_insert(row);
            }
        }
    }
    other.map_or(Binding::NotInList, |row| Binding::NotAnItem { row })
}

/// Something about a line ([`TakeOff::lines`]) to look at before handing in
/// the bill.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Check {
    /// Finishes write the item more than one way; they count as one.
    WrittenTwoWays { line: usize },
    /// The list has no such number.
    NotInList { line: usize },
    /// The number is a section, sub-heading or clause.
    NotAnItem { line: usize },
    /// The list's item is in a unit measured another way, or not measured.
    UnitDiffers { line: usize },
    /// The words of the line's `text`-th way of writing it match neither
    /// the item nor its section: perhaps the list was renumbered.
    LabelDiffers { line: usize, text: usize },
    /// No number, with a list to bind to.
    Unnumbered { line: usize },
}

impl Check {
    /// What the engineer reads, for `take` bound to `list`.
    pub fn text(&self, take: &TakeOff, list: Option<&ItemList>) -> String {
        let Some(l) = take.lines.get(self.line()) else { return String::new() };
        let list_row = |row: usize| list.and_then(|list| list.rows.get(row));
        let quoted = |t: &str| format!("«{t}»");
        let extras = "It goes under the extra items at the end of the bill.";
        match *self {
            Check::WrittenTwoWays { .. } => {
                let ways: Vec<String> = l.texts.iter().map(|t| quoted(t)).collect();
                let (rest, last) = match ways.split_last() {
                    Some((last, rest)) => (rest.join(", "), last.as_str()),
                    None => (String::new(), ""),
                };
                let n = if ways.len() == 2 { "two".to_string() } else { ways.len().to_string() };
                format!("{} is written {n} ways, {rest} and {last}; they count as one item.", l.key.as_str())
            }
            Check::NotInList { .. } => {
                let number = l.key.as_str();
                match list.and_then(|list| list.section_for(number)) {
                    Some(_) => format!(
                        "{number} is not in the item list. It goes at the end of section {}.",
                        number.split('-').next().unwrap_or(number)
                    ),
                    None => format!("{number} is not in the item list. {extras}"),
                }
            }
            Check::NotAnItem { .. } => {
                let row = match l.binding {
                    Binding::NotAnItem { row: r } => list_row(r),
                    _ => None,
                };
                match row {
                    Some(BillRow::Section { .. }) => format!(
                        "{} is a section in the item list, not an item. Choose one of its items. {extras}",
                        l.key.as_str()
                    ),
                    Some(BillRow::Clause { .. }) => {
                        format!(
                            "{} is a clause in the item list, not an item. Check the number. {extras}",
                            l.key.as_str()
                        )
                    }
                    _ => format!(
                        "{} is a sub-heading in the item list, not an item. Choose one of its items. {extras}",
                        l.key.as_str()
                    ),
                }
            }
            Check::UnitDiffers { .. } => {
                let unit = match l.binding {
                    Binding::UnitDiffers { row: r } => match list_row(r) {
                        Some(BillRow::Item { unit, .. }) => unit.trim().to_string(),
                        _ => String::new(),
                    },
                    _ => String::new(),
                };
                let number = l.key.as_str();
                let typed = "the app can't measure it. Type its quantity in the Excel bill and remove this finish.";
                match unit_kind(&unit) {
                    UnitKind::Area => format!(
                        "Item {number} is in {unit}: measure it as Floor area, Ceiling area or Walls × height. {extras}"
                    ),
                    UnitKind::Length => format!("Item {number} is in {unit}: measure it as Wall length. {extras}"),
                    UnitKind::Count => format!("Item {number} is counted ({unit}): {typed}"),
                    UnitKind::Lump => format!("Item {number} is a lump sum ({unit}): {typed}"),
                    UnitKind::Volume | UnitKind::Other => format!("Item {number} is in {}: {typed}", quoted(&unit)),
                }
            }
            Check::LabelDiffers { text, .. } => {
                let listed = match l.binding {
                    Binding::Bound { row: r } => list_row(r).map_or("", |r| r.text()),
                    _ => "",
                };
                let short = short_text(listed, 40);
                let cut = if short.chars().count()
                    < listed.split_whitespace().collect::<Vec<_>>().join(" ").chars().count()
                {
                    " …"
                } else {
                    ""
                };
                format!(
                    "The item list calls {} {}, not {}. Check the number.",
                    l.key.as_str(),
                    quoted(&format!("{short}{cut}")),
                    quoted(l.texts.get(text).map_or("", |t| item_label(t)))
                )
            }
            Check::Unnumbered { .. } => format!("{} has no item number. {extras}", quoted(l.key.as_str())),
        }
    }

    /// The line it is about.
    pub fn line(&self) -> usize {
        match *self {
            Check::WrittenTwoWays { line }
            | Check::NotInList { line }
            | Check::NotAnItem { line }
            | Check::UnitDiffers { line }
            | Check::LabelDiffers { line, .. }
            | Check::Unnumbered { line } => line,
        }
    }
}

/// A room's share of an item, and how it was measured.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// Index into [`Found::rooms`].
    pub room: usize,
    pub measure: Measure,
    pub quantity: f64,
}

/// The line a finish counts towards, added when it is the first to: by its
/// item number, or its words, and its unit.
fn line_of<'a>(lines: &'a mut Vec<Line>, list: Option<&ItemList>, f: &Finish, key: ItemKey) -> &'a mut Line {
    let unit = f.measure.unit();
    let text = f.item.split_whitespace().collect::<Vec<_>>().join(" ");
    let i = match lines.iter().position(|l| l.key == key && l.unit == unit) {
        Some(i) => i,
        None => {
            let binding = bind(list, &key, f.measure.kind());
            lines.push(Line {
                item: f.item.clone(),
                unit,
                quantity: 0.0,
                parts: Vec::new(),
                key,
                texts: Vec::new(),
                binding,
            });
            lines.len() - 1
        }
    };
    let line = &mut lines[i];
    if !line.texts.contains(&text) {
        line.texts.push(text);
    }
    line
}

/// Measure every typed room's finishes. A finish counts towards the line of
/// its item number ("4-1 بلاط" and "٤-١ بلاط تيرازو" are one line), or of its
/// words when it has none, in its unit; lines bind to the setup's item list.
pub fn take_off(found: &Found, setup: &Setup) -> TakeOff {
    let list = setup.item_list.as_deref();
    let mut lines: Vec<Line> = Vec::new();
    let mut untyped = Vec::new();
    for (ri, room) in found.rooms.iter().enumerate() {
        let Some(t) = setup.type_of(room) else {
            untyped.push(ri);
            continue;
        };
        // A finish still being written (no item yet) counts towards nothing.
        for f in &t.finishes {
            let Some(key) = item_key(&f.item) else { continue };
            let quantity = match f.measure {
                Measure::Floor | Measure::Ceiling => room.area_m2,
                Measure::Walls { height_m } => room.wall_m * height_m,
                Measure::WallLength => room.wall_m,
            };
            let line = line_of(&mut lines, list, f, key);
            line.quantity += quantity;
            line.parts.push(Part { room: ri, measure: f.measure, quantity });
        }
    }
    // The list's items in its order, the rest by number after them.
    let bound = |l: &Line| match l.binding {
        Binding::Bound { row } => Some(row),
        _ => None,
    };
    lines.sort_by(|a, b| match (bound(a), bound(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => natural(a.key.as_str()).cmp(&natural(b.key.as_str())),
    });
    TakeOff { lines, untyped }
}

/// The lines the setup's finishes make before any room is measured: every
/// type's finishes in order, without quantities. Their checks are what the
/// room types show under each finish.
pub fn finish_lines(setup: &Setup) -> TakeOff {
    let list = setup.item_list.as_deref();
    let mut lines = Vec::new();
    for f in setup.types.iter().flat_map(|t| &t.finishes) {
        if let Some(key) = item_key(&f.item) {
            line_of(&mut lines, list, f, key);
        }
    }
    TakeOff { lines, untyped: Vec::new() }
}

/// A surface of a room a finish covers.
#[derive(Clone, Copy)]
enum Surface {
    Floor,
    Ceiling,
    Walls,
}

/// The surface the first of the office's words for one in `text` names.
fn surface(text: &str) -> Option<Surface> {
    const WORDS: [(&[&str], Surface); 3] = [
        (&["سقف", "اسقف", "سقوف"], Surface::Ceiling),
        (&["جدار", "جدران", "حائط", "حوائط", "لياسه", "دهان"], Surface::Walls),
        (&["ارضيات", "ارضيه", "بلاط", "تبليط", "سجاد", "لباد"], Surface::Floor),
    ];
    let text = search_text(text);
    let found =
        WORDS.iter().flat_map(|(words, surface)| words.iter().filter_map(|w| text.find(w)).map(|at| (at, *surface)));
    found.min_by_key(|(at, _)| *at).map(|(_, surface)| surface)
}

/// How a finish starts out measured when it takes the list's item at `row`:
/// a length item along the walls; an area item on the ceiling, the walls or
/// the floor, by the first such word in its description, else in its
/// section's title, else the floor. `own` is the height the finish has, if
/// it is a wall finish already. `None` for a row the app can't measure.
pub fn measure_for(setup: &Setup, row: usize, own: Option<f64>) -> Option<Measure> {
    let list = setup.item_list.as_deref()?;
    let BillRow::Item { number, text, unit, .. } = list.rows.get(row)? else { return None };
    match unit_kind(unit) {
        UnitKind::Length => Some(Measure::WallLength),
        UnitKind::Area => {
            let surface = surface(text).or_else(|| surface(list.section_title(row))).unwrap_or(Surface::Floor);
            Some(match surface {
                Surface::Floor => Measure::Floor,
                Surface::Ceiling => Measure::Ceiling,
                Surface::Walls => Measure::Walls { height_m: default_height(setup, item_key(number).as_ref(), own) },
            })
        }
        _ => None,
    }
}

/// The height a wall finish of item `key` starts with: the item's height
/// elsewhere in the setup (a dado stays a dado), else `own`, the height the
/// finish already has, else the height most wall finishes have (the later
/// of equals), else 3 m.
pub fn default_height(setup: &Setup, key: Option<&ItemKey>, own: Option<f64>) -> f64 {
    let walls = || {
        setup.types.iter().flat_map(|t| &t.finishes).filter_map(|f| match f.measure {
            Measure::Walls { height_m } => Some((f, height_m)),
            _ => None,
        })
    };
    let same = key.and_then(|key| walls().find(|(f, _)| item_key(&f.item).as_ref() == Some(key)));
    if let Some((_, height)) = same {
        return height;
    }
    if let Some(height) = own {
        return height;
    }
    let mut used: Vec<(f64, usize)> = Vec::new();
    for (_, height) in walls() {
        match used.iter_mut().find(|(h, _)| *h == height) {
            Some((_, n)) => *n += 1,
            None => used.push((height, 1)),
        }
    }
    // Of equals, `max_by_key` gives the last.
    used.iter().max_by_key(|(_, n)| *n).map_or(3.0, |(height, _)| *height)
}

/// Item numbers sort as numbers: "3-2" before "3-10".
pub(crate) fn natural(s: &str) -> Vec<(u64, String)> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    while chars.peek().is_some() {
        let digits: String = std::iter::from_fn(|| chars.next_if(|c| c.is_ascii_digit())).collect();
        let text: String = std::iter::from_fn(|| chars.next_if(|c| !c.is_ascii_digit())).collect();
        out.push((digits.parse().unwrap_or(0), text));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Settings, find};

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<[[f64; 2]; 2]> {
        vec![[[x0, y0], [x1, y0]], [[x1, y0], [x1, y1]], [[x1, y1], [x0, y1]], [[x0, y1], [x0, y0]]]
    }

    /// No view: a setup applies everywhere.
    const EVERYWHERE: Rect = Rect { min: [f64::NEG_INFINITY; 2], max: [f64::INFINITY; 2] };

    fn label(text: &str, x: f64, y: f64) -> Label {
        Label { text: text.into(), at: [x, y], height: 0.3 }
    }

    fn finish(item: &str, measure: Measure) -> Finish {
        Finish { item: item.into(), measure }
    }

    /// A 20 × 10 m hall and a 4 × 10 m WC beside it, in metres.
    fn hall_and_wc() -> Plan {
        let mut lines = rect(0.0, 0.0, 24.0, 10.0);
        lines.push([[20.0, 0.0], [20.0, 10.0]]);
        Plan {
            lines,
            labels: vec![label("G-1", 10.0, 5.0), label("G-2", 22.0, 5.0)],
            splits: Vec::new(),
            zones: Vec::new(),
        }
    }

    fn types() -> Vec<RoomType> {
        vec![
            RoomType {
                name: "Hall".into(),
                finishes: vec![
                    finish("4-1 Carpet", Measure::Floor),
                    finish("3-1 Gypsum ceiling", Measure::Ceiling),
                    finish("1-1 Plaster", Measure::Walls { height_m: 4.0 }),
                    finish("10-1 Skirting", Measure::WallLength),
                ],
            },
            RoomType {
                name: "WC".into(),
                finishes: vec![
                    finish("4-2 Porcelain", Measure::Floor),
                    finish("3-2 Wet ceiling", Measure::Ceiling),
                    finish("1-1 Plaster", Measure::Walls { height_m: 4.0 }),
                ],
            },
        ]
    }

    fn quantities(t: &TakeOff) -> Vec<(&str, &str, f64)> {
        t.lines.iter().map(|l| (l.item.as_str(), l.unit, (l.quantity * 100.0).round() / 100.0)).collect()
    }

    #[test]
    fn each_room_adds_its_finishes_to_their_items() {
        let found = find(&hall_and_wc(), &Settings::new(1.0));
        let mut setup = Setup { types: types(), ..Setup::default() };
        setup.assign.insert("G-1".into(), "Hall".into());
        setup.assign.insert("G-2".into(), "WC".into());
        let t = take_off(&found, &setup);
        assert_eq!(
            quantities(&t),
            [
                ("1-1 Plaster", "m²", 4.0 * 60.0 + 4.0 * 28.0),
                ("3-1 Gypsum ceiling", "m²", 200.0),
                ("3-2 Wet ceiling", "m²", 40.0),
                ("4-1 Carpet", "m²", 200.0),
                ("4-2 Porcelain", "m²", 40.0),
                ("10-1 Skirting", "m", 60.0),
            ]
        );
        assert!(t.untyped.is_empty());
        // Every quantity says where it came from.
        let plaster = &t.lines[0];
        assert_eq!(plaster.parts.len(), 2);
        assert_eq!(plaster.parts[1].measure, Measure::Walls { height_m: 4.0 });
    }

    #[test]
    fn lengths_and_areas_of_one_item_stay_apart() {
        // Skirting priced by the metre in one room and, by mistake, by the
        // square metre in another: two lines, never added together.
        let found = find(&hall_and_wc(), &Settings::new(1.0));
        let mut setup = Setup {
            types: vec![
                RoomType { name: "A".into(), finishes: vec![finish("10-1 Skirting", Measure::WallLength)] },
                RoomType {
                    name: "B".into(),
                    finishes: vec![finish("10-1 Skirting", Measure::Walls { height_m: 0.1 })],
                },
            ],
            ..Setup::default()
        };
        setup.assign.insert("G-1".into(), "A".into());
        setup.assign.insert("G-2".into(), "B".into());
        let t = take_off(&found, &setup);
        assert_eq!(quantities(&t), [("10-1 Skirting", "m", 60.0), ("10-1 Skirting", "m²", 2.8)]);
    }

    #[test]
    fn rooms_without_a_type_are_counted_nowhere_and_listed() {
        let found = find(&hall_and_wc(), &Settings::new(1.0));
        let mut setup = Setup { types: types(), ..Setup::default() };
        setup.assign.insert("G-1".into(), "Hall".into());
        let t = take_off(&found, &setup);
        assert_eq!(t.untyped.len(), 1);
        assert_eq!(found.rooms[t.untyped[0]].number, "G-2");
        assert!(t.lines.iter().all(|l| l.parts.iter().all(|p| found.rooms[p.room].number == "G-1")));
        assert_eq!(t.untyped_rooms(&found), ["G-2"]);
    }

    #[test]
    fn rooms_without_a_type_are_listed_by_number_or_name() {
        let room = |number: &str, name: &str| Room {
            number: number.into(),
            name: name.into(),
            area_m2: 4.0,
            ..Room::default()
        };
        let found = Found {
            rooms: vec![room("G-1", "Bath"), room("", "Bath"), room("", "bath "), room("", "Store"), room(" ", "")],
            ..Found::default()
        };
        let t = take_off(&found, &Setup::default());
        assert_eq!(t.untyped.len(), 5);
        // Each name once: one type given to "Bath" reaches them all.
        assert_eq!(t.untyped_rooms(&found), ["G-1", "Bath", "Store", "4.00 m²"]);
    }

    #[test]
    fn a_boundary_divides_a_hall_but_isnt_plastered() {
        // The hall's left 8 m is double height, with no gypsum ceiling: the
        // engineer draws a line across it and tags the part.
        let mut setup = Setup {
            boundaries: vec![vec![[8.0, 0.0], [8.0, 10.0]]],
            tags: vec![Tag { number: "G-1a".into(), name: "Double height".into(), at: [4.0, 5.0] }],
            types: vec![
                RoomType {
                    name: "Hall".into(),
                    finishes: vec![
                        finish("3-1 Gypsum ceiling", Measure::Ceiling),
                        finish("1-1 Plaster", Measure::Walls { height_m: 4.0 }),
                    ],
                },
                RoomType {
                    name: "Open".into(),
                    finishes: vec![finish("1-1 Plaster", Measure::Walls { height_m: 4.0 })],
                },
            ],
            assign: [("G-1".to_string(), "Hall".to_string()), ("G-1a".to_string(), "Open".to_string())].into(),
            ..Setup::default()
        };
        let plan = setup.apply(&hall_and_wc(), 1.0, EVERYWHERE);
        let found = find(&plan, &Settings::new(1.0));
        let room = |n: &str| found.rooms.iter().find(|r| r.number == n).unwrap();
        assert!((room("G-1").area_m2 - 120.0).abs() < 0.01, "{}", room("G-1").area_m2);
        assert!((room("G-1a").area_m2 - 80.0).abs() < 0.01);
        assert_eq!(room("G-1a").name, "Double height");
        // Walls: 12 + 10 + 12 m for G-1 and 8 + 10 + 8 m for G-1a; the 10 m line between isn't a wall.
        assert!((room("G-1").wall_m - 34.0).abs() < 0.01, "{}", room("G-1").wall_m);
        assert!((room("G-1").perimeter_m - 44.0).abs() < 0.01);
        assert!((room("G-1a").wall_m - 26.0).abs() < 0.01, "{}", room("G-1a").wall_m);
        let t = take_off(&found, &setup);
        assert_eq!(quantities(&t), [("1-1 Plaster", "m²", 4.0 * 60.0), ("3-1 Gypsum ceiling", "m²", 120.0)]);
        // Lengths are of walls too, not of the line across.
        setup.types[0].finishes.push(finish("10-1 Skirting", Measure::WallLength));
        assert_eq!(quantities(&take_off(&found, &setup))[2], ("10-1 Skirting", "m", 34.0));
    }

    #[test]
    fn a_setup_counts_on_the_floor_it_was_drawn_on() {
        // A carpet outline and its tag, drawn in the hall; the hall and WC
        // drawn again 100 m to the right, as a take-off sheet repeats a floor.
        let setup = Setup {
            boundaries: vec![vec![[7.0, 3.0], [13.0, 3.0], [13.0, 7.0], [7.0, 7.0], [7.0, 3.0]]],
            tags: vec![Tag { number: "C-1".into(), name: String::new(), at: [10.0, 4.0] }],
            ..Setup::default()
        };
        let mut copy = hall_and_wc();
        copy.lines.iter_mut().flatten().for_each(|p| p[0] += 100.0);
        copy.labels.iter_mut().for_each(|l| l.at[0] += 100.0);
        let found = find(&setup.apply(&copy, 1.0, Rect::new([95.0, -5.0], [130.0, 15.0])), &Settings::new(1.0));
        let numbers: Vec<&str> = found.rooms.iter().map(|r| r.number.as_str()).collect();
        assert_eq!(numbers, ["G-1", "G-2"], "nothing of the other copy's setup");
        assert!(found.untagged.is_empty(), "not even its outline: {:?}", found.untagged);
        assert!((found.rooms[0].area_m2 - 200.0).abs() < 0.01, "{}", found.rooms[0].area_m2);

        // On its own floor, the outline counts past the view's edge, as far
        // as the walls taken with the view; its tag only in view, as the
        // drawing's own.
        let plan = setup.apply(&hall_and_wc(), 1.0, Rect::new([-5.0, -5.0], [9.0, 15.0]));
        assert_eq!(plan.zones.len(), 1, "the outline crosses the view's edge");
        assert!(plan.labels.iter().all(|l| l.text != "C-1"), "its tag is out of view");
        let plan = setup.apply(&hall_and_wc(), 1.0, Rect::new([-5.0, -5.0], [5.0, 15.0]));
        assert_eq!(plan.zones.len(), 1, "wholly past the view, inside the hall's walls");
        let plan = setup.apply(&hall_and_wc(), 1.0, Rect::new([-5.0, -5.0], [11.0, 15.0]));
        assert!(plan.labels.iter().any(|l| l.text == "C-1"), "in view, the tag counts");
    }

    #[test]
    fn an_island_drawn_in_a_hall_is_taken_out_of_it() {
        // A 6 × 4 m carpet area in the middle of the hall, drawn closed.
        let setup = Setup {
            boundaries: vec![vec![[7.0, 3.0], [13.0, 3.0], [13.0, 7.0], [7.0, 7.0], [7.0, 3.0]]],
            tags: vec![Tag { number: "C-1".into(), name: String::new(), at: [10.0, 4.0] }],
            ..Setup::default()
        };
        let mut plan = setup.apply(&hall_and_wc(), 1.0, EVERYWHERE);
        plan.labels[0].at = [3.0, 5.0];
        let found = find(&plan, &Settings::new(1.0));
        let room = |n: &str| found.rooms.iter().find(|r| r.number == n).unwrap();
        assert!((room("C-1").area_m2 - 24.0).abs() < 0.01, "{}", room("C-1").area_m2);
        assert!((room("G-1").area_m2 - 176.0).abs() < 0.01, "{}", room("G-1").area_m2);
        // Untagged, the hall around it is listed at what is left of it.
        let mut bare = setup.apply(&hall_and_wc(), 1.0, EVERYWHERE);
        bare.labels.retain(|l| l.text != "G-1");
        let found = find(&bare, &Settings::new(1.0));
        assert_eq!(found.untagged.len(), 1);
        assert!((found.untagged[0].area_m2 - 176.0).abs() < 0.01, "{}", found.untagged[0].area_m2);
        assert!(room("C-1").wall_m.abs() < 0.01);
        assert!((room("G-1").wall_m - 60.0).abs() < 0.01, "{}", room("G-1").wall_m);
    }

    #[test]
    fn an_outline_drawn_along_walls_leaves_them_walls() {
        // The engineer outlined the hall's right part along its walls: those
        // sides are still plastered, the side across the hall is not.
        let setup = Setup {
            boundaries: vec![vec![[8.0, 0.0], [20.0, 0.0], [20.0, 10.0], [8.0, 10.0], [8.0, 0.0]]],
            ..Setup::default()
        };
        let mut plan = setup.apply(&hall_and_wc(), 1.0, EVERYWHERE);
        plan.labels[0].at = [14.0, 5.0];
        let found = find(&plan, &Settings::new(1.0));
        let g1 = found.rooms.iter().find(|r| r.number == "G-1").unwrap();
        assert!((g1.area_m2 - 120.0).abs() < 0.01, "{}", g1.area_m2);
        assert!((g1.wall_m - 34.0).abs() < 0.01, "{}", g1.wall_m);
    }

    #[test]
    fn untagged_spaces_lose_what_an_outline_takes() {
        // The hall has no tag. An outline over the WC reaches 4 m into it; a
        // second one, untagged, stands in the hall.
        let mut plan = hall_and_wc();
        plan.labels.retain(|l| l.text != "G-1");
        let setup = Setup {
            boundaries: vec![
                vec![[16.0, 0.0], [24.0, 0.0], [24.0, 10.0], [16.0, 10.0], [16.0, 0.0]],
                vec![[4.0, 4.0], [6.0, 4.0], [6.0, 6.0], [4.0, 6.0], [4.0, 4.0]],
            ],
            ..Setup::default()
        };
        let found = find(&setup.apply(&plan, 1.0, EVERYWHERE), &Settings::new(1.0));
        let wc = found.rooms.iter().find(|r| r.number == "G-2").unwrap();
        assert!((wc.area_m2 - 80.0).abs() < 0.01, "{}", wc.area_m2);
        let areas: Vec<f64> = found.untagged.iter().map(|u| (u.area_m2 * 100.0).round() / 100.0).collect();
        assert_eq!(areas, [156.0, 4.0]);
    }

    #[test]
    fn a_line_drawn_over_one_that_is_no_wall_is_no_wall() {
        // A dashed slab edge across the hall, stopping short of its walls;
        // the engineer draws over it from wall to wall.
        let mut plan = hall_and_wc();
        plan.lines.extend((0..10).map(|i| [[0.05 + 2.0 * f64::from(i), 5.0], [1.95 + 2.0 * f64::from(i), 5.0]]));
        // A column standing in the hall is no wall of it either.
        plan.lines.extend(rect(9.8, 7.8, 10.2, 8.2));
        plan.labels[0].at = [10.0, 7.5];
        plan.labels.push(label("G-1a", 10.0, 2.5));
        assert!(
            find(&plan, &Settings::new(1.0)).rooms.iter().any(|r| r.number == "G-1 + G-1a"),
            "the dashes alone don't divide it"
        );
        let setup = Setup { boundaries: vec![vec![[0.0, 5.0], [20.0, 5.0]]], ..Setup::default() };
        let found = find(&setup.apply(&plan, 1.0, EVERYWHERE), &Settings::new(1.0));
        for n in ["G-1", "G-1a"] {
            let r = found.rooms.iter().find(|r| r.number == n).unwrap();
            assert!((r.area_m2 - 100.0).abs() < 0.01, "{n} {}", r.area_m2);
            assert!((r.wall_m - 30.0).abs() < 0.01, "{n} {}", r.wall_m);
        }
    }

    #[test]
    fn a_line_closes_a_space_open_to_the_outside() {
        // An arcade: a 30 × 3 m corridor whose outer side is open but for its
        // two ends; the engineer draws a line along it and tags it.
        // A closed store beside it has no tag.
        let mut lines = vec![[[0.0, 0.0], [30.0, 0.0]], [[0.0, 0.0], [0.0, 3.0]], [[30.0, 0.0], [30.0, 3.0]]];
        lines.extend(rect(40.0, 0.0, 44.0, 3.0));
        let plan = Plan { lines, labels: vec![label("R-1", 15.0, 1.5)], ..Plan::default() };
        assert_eq!(find(&plan, &Settings::new(1.0)).open_tags, [0]);
        let setup = Setup { boundaries: vec![vec![[0.0, 3.0], [30.0, 3.0]]], ..Setup::default() };
        let found = find(&setup.apply(&plan, 1.0, EVERYWHERE), &Settings::new(1.0));
        assert_eq!(found.rooms.len(), 1);
        assert!(found.open_tags.is_empty());
        assert_eq!(found.untagged.len(), 1, "the store, once: {:?}", found.untagged);
        assert!((found.untagged[0].area_m2 - 12.0).abs() < 0.01);
        let r = &found.rooms[0];
        assert!((r.area_m2 - 90.0).abs() < 0.01, "{}", r.area_m2);
        assert!((r.wall_m - 36.0).abs() < 0.01, "{}", r.wall_m);
        // Without its tag it is listed, not lost.
        let untagged = find(&setup.apply(&Plan { labels: Vec::new(), ..plan }, 1.0, EVERYWHERE), &Settings::new(1.0));
        let areas: Vec<f64> = untagged.untagged.iter().map(|u| (u.area_m2 * 100.0).round() / 100.0).collect();
        assert_eq!(areas, [90.0, 12.0]);
    }

    #[test]
    fn a_door_in_a_partition_inside_an_outline_is_no_wall() {
        // A 0.1 m partition across the WC with a 1 m door in it, and a door
        // out through the WC's 0.2 m outer wall, which the outline runs along.
        let mut plan = hall_and_wc();
        plan.lines.retain(|l| *l != [[24.0, 0.0], [24.0, 10.0]]);
        plan.lines.extend([
            [[24.0, 0.0], [24.0, 4.0]],
            [[24.0, 5.0], [24.0, 10.0]],
            [[24.2, -0.2], [24.2, 4.0]],
            [[24.2, 5.0], [24.2, 10.2]],
            [[24.0, 4.0], [24.2, 4.0]],
            [[24.0, 5.0], [24.2, 5.0]],
        ]);
        plan.lines.extend([
            [[20.0, 3.0], [21.0, 3.0]],
            [[22.0, 3.0], [24.0, 3.0]],
            [[20.0, 3.1], [21.0, 3.1]],
            [[22.0, 3.1], [24.0, 3.1]],
            [[21.0, 3.0], [21.0, 3.1]],
            [[22.0, 3.0], [22.0, 3.1]],
        ]);
        let before = find(&plan, &Settings::new(1.0));
        assert!(before.closures.iter().any(|c| c[0][1] == 3.0 || c[0][1] == 3.1), "the door is found");
        let setup = Setup {
            boundaries: vec![vec![[20.0, 0.0], [24.0, 0.0], [24.0, 10.0], [20.0, 10.0], [20.0, 0.0]]],
            ..Setup::default()
        };
        let found = find(&setup.apply(&plan, 1.0, EVERYWHERE), &Settings::new(1.0));
        let wc = found.rooms.iter().find(|r| r.number == "G-2").unwrap();
        // 28 m round it, the outer door with them, as the office measures; the
        // partition's two faces (3 + 3 m) and its ends at the door, not the door.
        assert!(before.closures.iter().any(|c| c[0][0] == 24.0), "the outer door is found");
        assert!((wc.wall_m - 34.2).abs() < 0.01, "{}", wc.wall_m);
    }

    #[test]
    fn a_line_close_to_a_wall_leaves_no_sliver_listed() {
        let mut plan = hall_and_wc();
        plan.labels[0].at = [10.0, 5.0];
        let setup = Setup { boundaries: vec![vec![[0.3, 0.0], [0.3, 10.0]]], ..Setup::default() };
        let found = find(&setup.apply(&plan, 1.0, EVERYWHERE), &Settings::new(1.0));
        assert!(found.untagged.is_empty(), "{:?}", found.untagged);
        let g1 = found.rooms.iter().find(|r| r.number == "G-1").unwrap();
        assert!((g1.area_m2 - 197.0).abs() < 0.01, "{}", g1.area_m2);
    }

    #[test]
    fn a_line_that_stops_at_the_walls_faces_still_divides() {
        // Snapped to the walls on screen, a click can land a hair inside them.
        for short in [1e-9, 0.004] {
            let setup = Setup { boundaries: vec![vec![[8.0, short], [8.0, 10.0 - short]]], ..Setup::default() };
            let found = find(&setup.apply(&hall_and_wc(), 1.0, EVERYWHERE), &Settings::new(1.0));
            let g1 = found.rooms.iter().find(|r| r.number == "G-1").unwrap();
            assert!((g1.area_m2 - 120.0).abs() < 0.01, "{short}: {}", g1.area_m2);
            assert_eq!(found.untagged.iter().map(|s| s.area_m2.round()).collect::<Vec<_>>(), [80.0], "{short}");
        }
        // Lengthened a little, a line ending on a wall doesn't cut the room
        // behind it.
        let setup = Setup { boundaries: vec![vec![[8.0, 3.0], [20.0, 3.0]]], ..Setup::default() };
        let found = find(&setup.apply(&hall_and_wc(), 1.0, EVERYWHERE), &Settings::new(1.0));
        let area = |n: &str| found.rooms.iter().find(|r| r.number == n).unwrap().area_m2;
        assert!((area("G-1") - 200.0).abs() < 0.01 && (area("G-2") - 40.0).abs() < 0.01);
    }

    #[test]
    fn a_boundary_that_closes_nothing_changes_nothing() {
        let setup = Setup { boundaries: vec![vec![[5.0, 2.0], [5.0, 8.0]]], ..Setup::default() };
        let found = find(&setup.apply(&hall_and_wc(), 1.0, EVERYWHERE), &Settings::new(1.0));
        let g1 = found.rooms.iter().find(|r| r.number == "G-1").unwrap();
        assert!((g1.area_m2 - 200.0).abs() < 0.01, "{}", g1.area_m2);
        assert!((g1.wall_m - 60.0).abs() < 0.01, "{}", g1.wall_m);
    }

    #[test]
    fn a_closed_boundary_makes_one_space_of_the_cubicles_inside_it() {
        // The WC is split into two 2 × 3 m cubicles and a 4 × 7 m passage by
        // partitions; the engineer outlines the whole WC along its walls.
        let mut plan = hall_and_wc();
        plan.lines.push([[20.0, 3.0], [24.0, 3.0]]);
        plan.lines.push([[22.0, 0.0], [22.0, 3.0]]);
        plan.labels.push(label("G-3", 21.0, 1.5));
        let before = find(&plan, &Settings::new(1.0));
        assert!(before.rooms.iter().any(|r| r.number == "G-3"));
        let setup = Setup {
            boundaries: vec![vec![[20.0, 0.0], [24.0, 0.0], [24.0, 10.0], [20.0, 10.0], [20.0, 0.0]]],
            ..Setup::default()
        };
        let found = find(&setup.apply(&plan, 1.0, EVERYWHERE), &Settings::new(1.0));
        let wc: Vec<_> = found.rooms.iter().filter(|r| r.number.contains("G-2")).collect();
        assert_eq!(wc.len(), 1);
        assert_eq!(wc[0].number, "G-2 + G-3");
        assert!((wc[0].area_m2 - 40.0).abs() < 0.01, "{}", wc[0].area_m2);
        // Its outline runs on the walls, so it is all wall, and so are both
        // partitions (4 + 3 m); the hall keeps its own.
        assert!((wc[0].wall_m - 35.0).abs() < 0.01, "{}", wc[0].wall_m);
        assert!(found.untagged.is_empty(), "the cubicles are part of it: {:?}", found.untagged);
        let hall = found.rooms.iter().find(|r| r.number == "G-1").unwrap();
        assert!((hall.wall_m - 60.0).abs() < 0.01, "{}", hall.wall_m);
    }

    #[test]
    fn setups_read_back_as_written() {
        let mut setup = Setup { types: types(), ..Setup::default() };
        setup.boundaries.push(vec![[1.0, 2.0], [3.0, 4.0]]);
        setup.tags.push(Tag { number: "C-1".into(), name: "سجاد".into(), at: [5.0, 6.0] });
        setup.assign.insert("G-1".into(), "Hall".into());
        let json = serde_json::to_string(&setup).unwrap();
        assert!(json.contains(r#""measure":{"walls":{"height_m":4.0}}"#), "{json}");
        assert_eq!(serde_json::from_str::<Setup>(&json).unwrap(), setup);
        assert_eq!(serde_json::from_str::<Setup>("{}").unwrap(), Setup::default());
    }

    #[test]
    fn setup_files_keep_their_drawing() {
        let mut setup = Setup { types: types(), ..Setup::default() };
        setup.assign.insert("G-1".into(), "Hall".into());
        let saved = Saved { setup, drawing: Some("D01.dwg".into()) };
        let json = saved.to_json().unwrap();
        assert!(json.starts_with("{\n  \"drawing\": \"D01.dwg\","), "{json}");
        assert_eq!(Saved::from_json(&json).unwrap(), saved);
        // The CLI reads the same file, and files without a drawing open too.
        let bare = serde_json::to_string(&saved.setup).unwrap();
        assert_eq!(Saved::from_json(&bare).unwrap(), Saved { setup: saved.setup.clone(), drawing: None });

        let dir = std::env::temp_dir().join(format!("etk-setup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("D01 room setup.json");
        std::fs::write(&path, "old").unwrap();
        saved.write(&path).unwrap();
        assert_eq!(Setup::read(&path).unwrap(), saved.setup);
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["D01 room setup.json"], "no temporary file is left");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn other_files_are_not_room_setups() {
        // Any JSON object would read as an empty setup and wipe the
        // drawing's; only a file with room types is one.
        for json in ["", "not json", "{}", "[]", r#"{"name":"x"}"#, r#"{"types":3}"#, r#"{"types":[{"x":1}]}"#] {
            let e = Saved::from_json(json).unwrap_err();
            assert_eq!(e.to_string(), "it isn't a room setup", "{json}");
        }
        assert_eq!(Saved::from_json(r#"{"types":[]}"#).unwrap(), Saved::default());
    }

    #[test]
    fn room_types_are_taken_by_name() {
        let finish = |item: &str| Finish { item: item.into(), measure: Measure::Floor };
        let kind = |name: &str, item: &str| RoomType { name: name.into(), finishes: vec![finish(item)] };
        let mut setup =
            Setup { types: vec![kind("Hall", "4-1 Carpet"), kind("Store", "4-2 Tiles")], ..Setup::default() };
        setup.assign.insert("G-1".into(), "Hall".into());
        setup.take_types(&[kind("WC", "3-2 Wet ceilings"), kind("Hall", "4-1 Terrazzo")], None);
        let names: Vec<_> = setup.types.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Hall", "Store", "WC"], "types here keep their places, and so their colours");
        assert_eq!(setup.types[0].finishes, [finish("4-1 Terrazzo")]);
        assert_eq!(setup.types[1].finishes, [finish("4-2 Tiles")]);
        assert_eq!(setup.type_for(&RoomKey::Number("G-1".into())).map(|t| t.name.as_str()), Some("Hall"));
    }

    #[test]
    fn rooms_without_a_number_take_their_type_by_name() {
        let room = |number: &str, name: &str| Room { number: number.into(), name: name.into(), ..Room::default() };
        let mut setup = Setup::default();
        for t in ["WC", "Bedroom", "Store"] {
            setup.types.push(RoomType { name: t.into(), finishes: Vec::new() });
        }
        // A number never counts as a name, nor a blank number as a number.
        setup.assign.insert("".into(), "Store".into());
        setup.set_type(&RoomKey::of(&room("", "Bath")).unwrap(), Some("WC"));
        setup.set_type(&RoomKey::of(&room("G-1", "Bath")).unwrap(), Some("Bedroom"));
        let ty = |r: &Room| setup.type_of(r).map(|t| t.name.as_str());
        // Every unnumbered Bath, however it is spaced or cased.
        assert_eq!(ty(&room("", "Bath")), Some("WC"));
        assert_eq!(ty(&room(" ", "  BATH ")), Some("WC"));
        assert_eq!(ty(&room("", "Bath\nRoom")), None);
        // A numbered room goes by its number, whatever its name.
        assert_eq!(ty(&room("G-1", "Bath")), Some("Bedroom"));
        assert_eq!(ty(&room("G-2", "Bath")), None);
        // Neither number nor name: no key, no type.
        assert_eq!(RoomKey::of(&room(" ", " ")), None);
        assert_eq!(name_key("Bed  room"), "BED ROOM");
        assert_eq!(name_key("غرفة  نوم "), "غرفة نوم");
        // Taken off, renamed and deleted alike under names and numbers.
        setup.assignments_mut().filter(|t| *t == "WC").for_each(|t| *t = "Toilet".into());
        assert_eq!(setup.assign_by_name.get("BATH").map(String::as_str), Some("Toilet"));
        setup.unassign("Toilet");
        assert!(setup.assign_by_name.is_empty());
        setup.set_type(&RoomKey::of(&room("G-1", "")).unwrap(), None);
        assert_eq!(setup.assign.len(), 1);
    }

    #[test]
    fn setups_without_names_save_and_load_as_before() {
        let old = r#"{"boundaries":[],"tags":[],"types":[],"assign":{"G-1":"Hall"}}"#;
        let setup: Setup = serde_json::from_str(old).unwrap();
        assert!(setup.assign_by_name.is_empty());
        assert_eq!(serde_json::to_string(&setup).unwrap(), old);
        assert_eq!(setup.names_layer, None);
        let mut named = setup.clone();
        named.assign_by_name.insert("BATH".into(), "WC".into());
        named.names_layer = Some("A-ANNO-IDEN".into());
        let back: Setup = serde_json::from_str(&serde_json::to_string(&named).unwrap()).unwrap();
        assert_eq!(back, named);
    }

    #[test]
    fn a_finish_without_an_item_counts_nowhere() {
        let mut setup = Setup { types: types(), ..Setup::default() };
        setup.types[0].finishes.push(finish("  ", Measure::Floor));
        setup.assign.insert("G-1".into(), "Hall".into());
        let found = find(&hall_and_wc(), &Settings::new(1.0));
        let t = take_off(&found, &setup);
        assert!(t.lines.iter().all(|l| !l.item.trim().is_empty()));
        assert_eq!(t.lines.len(), 4);
    }

    #[test]
    fn item_numbers_sort_as_numbers() {
        let mut items = vec!["10-1 a", "3-10 b", "3-2 c", "1-1 d"];
        items.sort_by_key(|s| natural(s));
        assert_eq!(items, ["1-1 d", "3-2 c", "3-10 b", "10-1 a"]);
    }

    fn item(number: &str, text: &str, unit: &str) -> BillRow {
        BillRow::Item { number: number.into(), text: text.into(), unit: unit.into(), price: None }
    }

    fn section(number: &str, title: &str) -> BillRow {
        BillRow::Section { number: number.into(), title: title.into() }
    }

    /// Sections 4, 7 and 10 of a list like the office's.
    fn list() -> ItemList {
        ItemList {
            rows: vec![
                section("4", "Floors"),
                item("4-1", "Carpet, wool, laid on felt", "م2"),
                item("4-2", "Porcelain tiles", "م2"),
                section("7", "Doors"),
                BillRow::Heading { number: "7-1".into(), title: "Steel doors".into() },
                item("7-1-1", "Steel door 90 cm", "عدد"),
                section("10", "Skirtings"),
                item("10-1", "Marble skirting", "م2"),
                item("10-2", "Tile skirting", "م.ط"),
            ],
            ..ItemList::default()
        }
    }

    #[test]
    fn one_number_written_two_ways_is_one_line() {
        let found = find(&hall_and_wc(), &Settings::new(1.0));
        let mut setup = Setup {
            types: vec![
                RoomType { name: "A".into(), finishes: vec![finish("4-1 Carpet", Measure::Floor)] },
                RoomType { name: "B".into(), finishes: vec![finish("٤-١  Carpet tiles", Measure::Floor)] },
            ],
            ..Setup::default()
        };
        setup.assign.insert("G-1".into(), "A".into());
        setup.assign.insert("G-2".into(), "B".into());
        let t = take_off(&found, &setup);
        assert_eq!(quantities(&t), [("4-1 Carpet", "m²", 240.0)]);
        assert_eq!(t.lines[0].texts, ["4-1 Carpet", "٤-١ Carpet tiles"]);
        assert_eq!(t.lines[0].binding, Binding::NoList);
        let checks = t.checks(None);
        assert_eq!(checks, [Check::WrittenTwoWays { line: 0 }]);
        assert_eq!(
            checks[0].text(&t, None),
            "4-1 is written two ways, «4-1 Carpet» and «٤-١ Carpet tiles»; they count as one item."
        );
        // Tiles of two sizes are two items: a size is not a number.
        setup.types[0].finishes = vec![finish("60x60 Tiles", Measure::Floor)];
        setup.types[1].finishes = vec![finish("60x120 Tiles", Measure::Floor)];
        let t = take_off(&found, &setup);
        assert_eq!(t.lines.iter().map(|l| l.item.as_str()).collect::<Vec<_>>(), ["60x60 Tiles", "60x120 Tiles"]);
        assert!(t.checks(None).is_empty());
        // Typed with spaces too.
        setup.types[0].finishes = vec![finish("60 x 60 Tiles", Measure::Floor)];
        setup.types[1].finishes = vec![finish("60 x 120 Tiles", Measure::Floor)];
        let t = take_off(&found, &setup);
        assert_eq!(t.lines.len(), 2);
        assert!(t.checks(None).is_empty());
    }

    #[test]
    fn bindings_name_what_is_wrong() {
        let found = find(&hall_and_wc(), &Settings::new(1.0));
        let finishes = vec![
            finish("10-2 Skirting", Measure::WallLength),
            finish("4-1 Carpet", Measure::Floor),
            finish("4-9 Rubber", Measure::Floor),
            finish("7-1 Door", Measure::Floor),
            finish("10-1 Skirting", Measure::WallLength),
            finish("7-1-1 Door", Measure::Floor),
            finish("Cornice", Measure::WallLength),
            finish("4-2 Paint", Measure::Walls { height_m: 3.0 }),
        ];
        let mut setup = Setup { types: vec![RoomType { name: "A".into(), finishes }], ..Setup::default() };
        setup.assign.insert("G-1".into(), "A".into());
        setup.item_list = Some(Arc::new(list()));
        let t = take_off(&found, &setup);
        let got: Vec<(&str, Binding)> = t.lines.iter().map(|l| (l.key.as_str(), l.binding)).collect();
        assert_eq!(
            got,
            [
                // The list's items in its order, then the rest by number.
                ("4-1", Binding::Bound { row: 1 }),
                ("4-2", Binding::Bound { row: 2 }),
                ("10-2", Binding::Bound { row: 8 }),
                ("Cornice", Binding::Unnumbered),
                ("4-9", Binding::NotInList),
                ("7-1", Binding::NotAnItem { row: 4 }),
                ("7-1-1", Binding::UnitDiffers { row: 5 }),
                ("10-1", Binding::UnitDiffers { row: 7 }),
            ]
        );
        let list = setup.item_list.as_deref();
        let texts: Vec<String> = t.checks(list).iter().map(|c| c.text(&t, list)).collect();
        assert_eq!(
            texts,
            [
                "The item list calls 4-2 «Porcelain tiles», not «Paint». Check the number.",
                "«Cornice» has no item number. It goes under the extra items at the end of the bill.",
                "4-9 is not in the item list. It goes at the end of section 4.",
                "7-1 is a sub-heading in the item list, not an item. Choose one of its items. It goes under the extra items at the end of the bill.",
                "Item 7-1-1 is counted (عدد): the app can't measure it. Type its quantity in the Excel bill and remove this finish.",
                "Item 10-1 is in م2: measure it as Floor area, Ceiling area or Walls × height. It goes under the extra items at the end of the bill.",
            ]
        );
        // Without a list, nothing is bound, and nothing is wrong.
        setup.item_list = None;
        let t = take_off(&found, &setup);
        assert!(t.lines.iter().all(|l| l.binding == Binding::NoList));
        assert!(t.checks(None).is_empty());
    }

    #[test]
    fn a_picked_item_starts_measured_as_its_words_say() {
        let item = |number: &str, text: &str, unit: &str| BillRow::Item {
            number: number.into(),
            text: text.into(),
            unit: unit.into(),
            price: None,
        };
        let section = |number: &str, title: &str| BillRow::Section { number: number.into(), title: title.into() };
        let rows = vec![
            section("1", "أعمال اللياسة"),
            item("1-1", "لياسة داخلية", "م2"),
            section("3", "أعمال الجبس"),
            item("3-1", "توريد وتركيب أسقف من ألواح الجبس", "م2"),
            section("4", "أعمال تبليط الأرضيات"),
            item("4-1", "تكسية من الجرانيت", "م2"),
            item("4-4", "تكسية القوائم للسلالم", "م.ط"),
            section("6", "أعمال الدهانات"),
            item("6-1", "للجدران الداخلية دهانات بلاستيك", "م2"),
            item("6-2", "للأسقف الجبسية دهانات بلاستيك", "م2"),
            item("6-3", "دهان للأسقف", "م2"),
            section("7", "أعمال الأبواب"),
            item("7-1", "باب خشب", "عدد"),
            item("7-2", "فاصل متحرك", "م2"),
        ];
        let list = Arc::new(ItemList { rows, ..ItemList::default() });
        let setup = Setup { item_list: Some(list), ..Setup::default() };
        let walls = Some(Measure::Walls { height_m: 3.0 });
        for (row, measure) in [
            (1, walls),
            (3, Some(Measure::Ceiling)),
            // The section's title, where the description has none of the words.
            (5, Some(Measure::Floor)),
            (6, Some(Measure::WallLength)),
            (8, walls),
            (9, Some(Measure::Ceiling)),
            // The first word decides.
            (10, walls),
            (12, None),
            // No word anywhere: the floor.
            (13, Some(Measure::Floor)),
            // Not an item.
            (0, None),
            (99, None),
        ] {
            assert_eq!(measure_for(&setup, row, None), measure, "row {row}");
        }
        assert_eq!(measure_for(&Setup::default(), 1, None), None, "no list");
    }

    #[test]
    fn wall_height_follows_the_same_item_then_the_most_used() {
        let walls = |item: &str, height_m| finish(item, Measure::Walls { height_m });
        let mut setup = Setup::default();
        let key = |number: &str| item_key(number);
        assert_eq!(default_height(&setup, key("5-1").as_ref(), None), 3.0);
        assert_eq!(default_height(&setup, key("5-1").as_ref(), Some(2.4)), 2.4, "the finish's own");
        setup.types = vec![
            RoomType { name: "A".into(), finishes: vec![walls("1-1 لياسة", 4.1), walls("5-1 رخام", 1.3)] },
            RoomType {
                name: "B".into(), finishes: vec![walls("1-1 لياسة", 4.1), finish("4-1 بلاط", Measure::Floor)]
            },
            RoomType { name: "C".into(), finishes: vec![walls("6-1", 2.8), walls("6-3", 2.8)] },
        ];
        // The same item elsewhere, however it is written, before the finish's own.
        assert_eq!(default_height(&setup, key("٥-١").as_ref(), Some(3.0)), 1.3);
        // Else the finish's own, else the height most wall finishes have: the later of equals.
        assert_eq!(default_height(&setup, key("9-9").as_ref(), Some(2.0)), 2.0);
        assert_eq!(default_height(&setup, key("9-9").as_ref(), None), 2.8);
        assert_eq!(default_height(&setup, None, None), 2.8);
        setup.types[2].finishes.pop();
        assert_eq!(default_height(&setup, key("9-9").as_ref(), None), 4.1);
    }

    #[test]
    fn finishes_are_checked_before_any_room_is_measured() {
        let mut setup = Setup {
            types: vec![
                RoomType {
                    name: "A".into(),
                    finishes: vec![
                        finish("4-1 Carpet", Measure::Floor),
                        finish("4-9 Marble", Measure::Floor),
                        finish("", Measure::Floor),
                    ],
                },
                RoomType {
                    name: "B".into(),
                    finishes: vec![finish("4-1  Carpet,  wool", Measure::Floor), finish("4-2 Paint", Measure::Floor)],
                },
            ],
            ..Setup::default()
        };
        setup.item_list = Some(Arc::new(list()));
        let list = setup.item_list.as_deref();
        let lines = finish_lines(&setup);
        assert_eq!(lines.lines.len(), 3);
        assert!(lines.lines.iter().all(|l| l.quantity == 0.0 && l.parts.is_empty()));
        let notes = |t: usize, f: usize| lines.finish_notes(&setup.types[t].finishes[f], list);
        assert_eq!(
            notes(0, 0),
            ["4-1 is written two ways, «4-1 Carpet» and «4-1 Carpet, wool»; they count as one item."]
        );
        assert_eq!(notes(1, 0), notes(0, 0));
        assert_eq!(notes(0, 1), ["4-9 is not in the item list. It goes at the end of section 4."]);
        assert_eq!(notes(0, 2), Vec::<String>::new(), "a finish still being written");
        // A label's check shows under the finish that wrote it.
        assert_eq!(notes(1, 1), ["The item list calls 4-2 «Porcelain tiles», not «Paint». Check the number."]);
        // Without a list there is nothing to bind to.
        setup.item_list = None;
        let lines = finish_lines(&setup);
        assert_eq!(lines.finish_notes(&setup.types[0].finishes[1], None), Vec::<String>::new());
    }

    #[test]
    fn a_number_the_list_has_twice_binds_to_its_first_item() {
        let mut twice = list();
        twice.rows.push(item("4-1", "Carpet again", "م2"));
        let key = item_key("4-1 Carpet").unwrap();
        assert_eq!(bind(Some(&twice), &key, UnitKind::Area), Binding::Bound { row: 1 });
        assert_eq!(bind(Some(&twice), &key, UnitKind::Length), Binding::UnitDiffers { row: 1 });
        assert_eq!(bind(None, &key, UnitKind::Area), Binding::NoList);
    }

    #[test]
    fn item_lists_save_and_load_with_the_setup() {
        let mut setup = Setup { types: types(), ..Setup::default() };
        setup.item_list = Some(Arc::new(list()));
        let json = serde_json::to_string(&setup).unwrap();
        assert!(
            json.contains(r#"{"kind":"item","number":"4-1","text":"Carpet, wool, laid on felt","unit":"م2"}"#),
            "{json}"
        );
        assert_eq!(serde_json::from_str::<Setup>(&json).unwrap(), setup);
        // Undo keeps a whole setup a step: the list is shared, not copied.
        let step = setup.clone();
        assert!(Arc::ptr_eq(step.item_list.as_ref().unwrap(), setup.item_list.as_ref().unwrap()));
    }

    #[test]
    fn room_types_only_take_the_list_when_there_is_none() {
        let theirs = Arc::new(list());
        let mut setup = Setup::default();
        setup.take_types(&types(), Some(&theirs));
        assert!(Arc::ptr_eq(setup.item_list.as_ref().unwrap(), &theirs));
        let mine = Arc::new(ItemList { source: "mine.xlsx".into(), ..list() });
        let mut setup = Setup { item_list: Some(mine.clone()), ..Setup::default() };
        setup.take_types(&types(), Some(&theirs));
        assert!(Arc::ptr_eq(setup.item_list.as_ref().unwrap(), &mine));
    }
}
