//! The item picker (docs/DESIGN.md §5.2f): the office's item list, offered
//! under a finish's item field while the engineer types. The field still
//! takes any text. Picking an item writes its number and the start of its
//! description, and sets how the finish is measured, as one undo step.

use etk_rooms::items::BillRow;
use gpui_kit::component::{
    ActiveTheme as _, IndexPath, h_flex,
    list::{ListDelegate, ListItem, ListState},
    v_flex,
};
use gpui_kit::{App, Context, Entity, IntoElement, ParentElement as _, SharedString, Styled as _, Task, Window, div};

use crate::format::ltr;
use crate::rooms::{Rooms, tnum};

/// The items offered for one finish: the list's items the app can measure
/// that match what is typed, under their sections.
pub(crate) struct ItemPicks {
    rooms: Entity<Rooms>,
    /// The room type and the finish whose field this is.
    finish: (usize, usize),
    /// The matching items' rows in the list, in runs of one section: the
    /// section's row, if they are in one, and theirs.
    groups: Vec<(Option<usize>, Vec<usize>)>,
    selected: Option<IndexPath>,
}

impl ItemPicks {
    pub fn new(rooms: Entity<Rooms>, finish: (usize, usize)) -> Self {
        Self { rooms, finish, groups: Vec::new(), selected: None }
    }

    /// The list row of the item at `ix`.
    fn row(&self, ix: IndexPath) -> Option<usize> {
        self.groups.get(ix.section)?.1.get(ix.row).copied()
    }
}

impl ListDelegate for ItemPicks {
    type Item = ListItem;

    fn perform_search(&mut self, query: &str, _: &mut Window, cx: &mut Context<ListState<Self>>) -> Task<()> {
        self.groups.clear();
        if let Some(list) = self.rooms.read(cx).setup().item_list.as_deref() {
            for row in list.picks(query) {
                let section = list.section_row(row);
                match self.groups.last_mut() {
                    Some((last, rows)) if *last == section => rows.push(row),
                    _ => self.groups.push((section, vec![row])),
                }
            }
        }
        Task::ready(())
    }

    fn sections_count(&self, _: &App) -> usize {
        self.groups.len()
    }

    fn items_count(&self, section: usize, _: &App) -> usize {
        self.groups.get(section).map_or(0, |(_, rows)| rows.len())
    }

    fn render_section_header(
        &mut self,
        section: usize,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<impl IntoElement> {
        let row = self.groups.get(section)?.0?;
        let list = self.rooms.read(cx).setup().item_list.as_deref()?;
        let BillRow::Section { number, title } = list.rows.get(row)? else { return None };
        let muted = cx.theme().muted_foreground;
        Some(div().px_2().pt_1().text_sm().text_color(muted).truncate().child(ltr(&format!("{number} · {title}"))))
    }

    fn render_item(&mut self, ix: IndexPath, _: &mut Window, cx: &mut Context<ListState<Self>>) -> Option<ListItem> {
        let row = self.row(ix)?;
        let list = self.rooms.read(cx).setup().item_list.as_deref()?;
        let BillRow::Item { number, text, unit, .. } = list.rows.get(row)? else { return None };
        let muted = cx.theme().muted_foreground;
        let first = text.lines().next().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
        let label: SharedString = format!("{number} {first}, {unit}").into();
        // The number in its own element, so Arabic beside it can't move it.
        Some(
            ListItem::new(("item-pick", row)).accessibility_label(label).px_2().py_1().child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().font_features(tnum()).child(number.clone()))
                            .child(div().text_sm().text_color(muted).child(ltr(unit))),
                    )
                    .child(div().text_sm().truncate().child(ltr(&first))),
            ),
        )
    }

    fn set_selected_index(&mut self, ix: Option<IndexPath>, _: &mut Window, _: &mut Context<ListState<Self>>) {
        self.selected = ix;
    }

    /// The item is picked: the setup takes its text and measure, and the
    /// editor shows them in the field.
    fn confirm(&mut self, _: bool, _: &mut Window, cx: &mut Context<ListState<Self>>) {
        let Some(row) = self.selected.and_then(|ix| self.row(ix)) else { return };
        let (t, f) = self.finish;
        self.rooms.update(cx, |r, cx| r.pick_item(t, f, row, cx));
    }

    fn render_empty(&mut self, _: &mut Window, _: &mut Context<ListState<Self>>) -> impl IntoElement {
        // The popup shows only while there are rows.
        div()
    }
}
