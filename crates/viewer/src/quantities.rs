//! The Quantities tab (docs/DESIGN.md §5.2b, ADR-0006): each BOQ item with
//! its unit and quantity, in item-number order. Selecting one shows all its
//! rooms on the plan; Enter or a double-click frames them.

use std::time::Instant;

use etk_drawing::Rect;
use gpui_kit::component::{
    IndexPath, h_flex,
    list::{ListDelegate, ListItem, ListState},
};
use gpui_kit::{
    App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Rems, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, WeakEntity, Window, div,
};

use crate::canvas::DrawingCanvas;
use crate::format::number;
use crate::rooms::{Rooms, tnum};

pub(crate) const UNIT_W: Rems = Rems(4.0);
pub(crate) const QUANTITY_W: Rems = Rems(8.0);

/// Two clicks on one row this close together are a double-click (Windows' default).
const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(500);

pub(crate) struct ItemList {
    rooms: Entity<Rooms>,
    canvas: WeakEntity<DrawingCanvas>,
    last_click: Option<(usize, Instant)>,
}

impl ItemList {
    pub fn new(rooms: Entity<Rooms>, canvas: &Entity<DrawingCanvas>) -> Self {
        Self { rooms, canvas: canvas.downgrade(), last_click: None }
    }

    /// What the selected item's rooms cover.
    fn bounds(&self, cx: &App) -> Option<Rect> {
        let rooms = self.rooms.read(cx);
        let b = rooms.measured()?.bounds_of(rooms.item_rooms());
        (!b.is_empty()).then_some(b)
    }
}

impl ListDelegate for ItemList {
    type Item = ListItem;

    fn items_count(&self, _: usize, cx: &App) -> usize {
        self.rooms.read(cx).takeoff().lines.len()
    }

    fn render_item(&mut self, ix: IndexPath, _: &mut Window, cx: &mut Context<ListState<Self>>) -> Option<ListItem> {
        let rooms = self.rooms.read(cx);
        let line = rooms.takeoff().lines.get(ix.row)?;
        let selected = rooms.item() == Some(ix.row);
        let quantity = number(line.quantity, 2);
        let label: SharedString = format!("{}: {quantity} {}", line.item, line.unit).into();
        Some(
            ListItem::new(("item", ix.row)).selected(selected).h_7().py_0().px_3().child(
                h_flex()
                    .id(("item-row", ix.row))
                    .test_support()
                    .aria_label(label)
                    .w_full()
                    .gap_2()
                    .child(div().flex_1().min_w_0().truncate().child(crate::format::ltr(&line.item)))
                    .child(div().w(UNIT_W).flex_none().child(line.unit))
                    .child(div().w(QUANTITY_W).flex_none().text_right().font_features(tnum()).child(quantity)),
            ),
        )
    }

    fn set_selected_index(&mut self, ix: Option<IndexPath>, _: &mut Window, cx: &mut Context<ListState<Self>>) {
        self.rooms.update(cx, |r, cx| r.select_item(ix.map(|ix| ix.row), cx));
        // The plan follows: the item's rooms come into view.
        if let (Some(b), Some(canvas)) = (self.bounds(cx), self.canvas.upgrade()) {
            canvas.update(cx, |c, cx| c.reveal(b, cx));
        }
        cx.notify();
    }

    /// Enter or double-click: frame the item's rooms.
    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let item = self.rooms.read(cx).item();
        if !window.last_input_was_keyboard() {
            let now = Instant::now();
            let double = matches!((self.last_click, item), (Some((r, t)), Some(i)) if r == i && now - t < DOUBLE_CLICK);
            self.last_click = if double { None } else { item.map(|i| (i, now)) };
            if !double {
                return;
            }
        }
        if let (Some(b), Some(canvas)) = (self.bounds(cx), self.canvas.upgrade()) {
            let pad = b.width().max(b.height()) * 0.15;
            let framed = Rect::new([b.min[0] - pad, b.min[1] - pad], [b.max[0] + pad, b.max[1] + pad]);
            canvas.update(cx, |c, cx| c.zoom_to(framed, cx));
        }
    }

    fn render_empty(&mut self, _: &mut Window, _: &mut Context<ListState<Self>>) -> impl IntoElement {
        // The tab explains an empty list above it.
        div()
    }
}
