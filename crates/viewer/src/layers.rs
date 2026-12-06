//! The Layers list (docs/DESIGN.md §6.3): AutoCAD's On and Off, in a
//! filterable list. Changes never write the DWG and can be undone.

use std::cmp::Ordering;

use etk_viewport::CanvasStyle;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IndexPath, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    list::{ListDelegate, ListItem, ListState},
};
use gpui_kit::{
    App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Rgba, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div, prelude::FluentBuilder as _,
};

use crate::document::DrawingDoc;

pub(crate) struct LayerList {
    doc: Entity<DrawingDoc>,
    /// Layer indices in natural name order.
    order: Vec<usize>,
    /// The rows shown: `order` filtered by the query.
    rows: Vec<usize>,
    selected: Option<usize>,
    style: CanvasStyle,
}

impl LayerList {
    pub fn new(doc: Entity<DrawingDoc>, style: CanvasStyle, cx: &App) -> Self {
        let layers = &doc.read(cx).drawing().layers;
        let mut order: Vec<usize> = (0..layers.len()).collect();
        order.sort_by(|&a, &b| natural_cmp(&layers[a].name, &layers[b].name));
        Self { doc, rows: order.clone(), order, selected: None, style }
    }

    pub fn set_style(&mut self, style: CanvasStyle) {
        self.style = style;
    }

    /// The layer of the selected row.
    pub fn selected_layer(&self) -> Option<usize> {
        self.selected.and_then(|row| self.rows.get(row).copied())
    }
}

impl ListDelegate for LayerList {
    type Item = ListItem;

    fn perform_search(&mut self, query: &str, _: &mut Window, cx: &mut Context<ListState<Self>>) -> Task<()> {
        let q = query.trim().to_lowercase();
        let layers = &self.doc.read(cx).drawing().layers;
        self.rows = self
            .order
            .iter()
            .copied()
            .filter(|&i| q.is_empty() || layers[i].name.to_lowercase().contains(&q))
            .collect();
        self.selected = None;
        cx.notify();
        Task::ready(())
    }

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.rows.len()
    }

    fn render_item(&mut self, ix: IndexPath, _: &mut Window, cx: &mut Context<ListState<Self>>) -> Option<ListItem> {
        let layer_ix = *self.rows.get(ix.row)?;
        let doc = self.doc.read(cx);
        let layer = &doc.drawing().layers[layer_ix];
        let on = doc.visible().get(layer_ix).copied().unwrap_or(true);
        let name: SharedString = layer.name.clone().into();
        // The swatch shows the layer's colour as data; ACI 7 follows the canvas.
        let [r, g, b] = if layer.aci7 { self.style.aci7 } else { layer.rgb };
        let swatch = Rgba { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a: 1.0 };
        let theme = cx.theme();
        let (muted, secondary, border) = (theme.muted_foreground, theme.foreground, theme.border);
        let doc_entity = self.doc.clone();
        let toggle = Button::new(("layer-on", layer_ix))
            .ghost()
            .small()
            .icon(Icon::new(if on { Lucide::Lightbulb } else { Lucide::LightbulbOff }))
            .tooltip(if on { "On. Click to turn off" } else { "Off. Click to turn on" })
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                doc_entity.update(cx, |d, cx| d.toggle_layer(layer_ix, cx));
            });
        let frozen = layer.frozen;
        let locked = layer.locked;
        Some(
            ListItem::new(("layer", layer_ix)).selected(self.selected == Some(ix.row)).h_8().py_0().px_1().child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(toggle)
                    .child(div().size_3().flex_none().bg(swatch).border_1().border_color(border))
                    .child(
                        div().flex_1().min_w_0().truncate().text_color(if on { secondary } else { muted }).child(name),
                    )
                    .when(frozen, |row| {
                        row.child(
                            div()
                                .id(("frozen", layer_ix))
                                .child(Icon::new(Lucide::Snowflake).small().text_color(muted))
                                .tooltip(|window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new("Frozen in the drawing")
                                        .build(window, cx)
                                }),
                        )
                    })
                    .when(locked, |row| {
                        row.child(
                            div()
                                .id(("locked", layer_ix))
                                .pr_1()
                                .child(Icon::new(Lucide::Lock).small().text_color(muted))
                                .tooltip(|window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new("Locked in the drawing")
                                        .build(window, cx)
                                }),
                        )
                    }),
            ),
        )
    }

    fn set_selected_index(&mut self, ix: Option<IndexPath>, _: &mut Window, cx: &mut Context<ListState<Self>>) {
        self.selected = ix.map(|ix| ix.row);
        cx.notify();
    }

    /// A right-click selects the row, so its menu acts on that layer (as in
    /// Explorer). Deferred: the list itself is busy until this returns; the
    /// menu is built after it.
    fn set_right_clicked_index(
        &mut self,
        ix: Option<IndexPath>,
        window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) {
        if let Some(ix) = ix {
            cx.defer_in(window, move |list, window, cx| list.set_selected_index(Some(ix), window, cx));
        }
    }

    fn render_empty(&mut self, _: &mut Window, cx: &mut Context<ListState<Self>>) -> impl IntoElement {
        div().p_3().text_sm().text_color(cx.theme().muted_foreground).child("No layers match the filter")
    }
}

/// Name order that reads numbers as numbers: "A-2" before "A-10".
pub(crate) fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut n = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        n.push(c);
                        it.next();
                    }
                    n
                };
                let (na, nb) = (take(&mut a), take(&mut b));
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb)).then_with(|| na.len().cmp(&nb.len()));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                let ord = x.to_lowercase().cmp(y.to_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
                a.next();
                b.next();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::natural_cmp;
    use std::cmp::Ordering;

    #[test]
    fn natural_order_reads_numbers_as_numbers() {
        let mut v = vec!["A-10", "a-2", "A-1", "0", "B"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, ["0", "A-1", "a-2", "A-10", "B"]);
        assert_eq!(natural_cmp("x", "x"), Ordering::Equal);
    }
}
