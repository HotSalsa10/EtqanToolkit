//! The Sheets list (docs/DESIGN.md §6.3): the separate drawings in model
//! space, top to bottom then left to right, with stray objects last.

use etk_drawing::{Drawing, Rect};
use gpui_kit::component::{
    ActiveTheme as _, IndexPath, h_flex,
    list::{ListDelegate, ListItem, ListState},
};
use gpui_kit::{App, Context, Entity, ParentElement as _, SharedString, Styled as _, Task, WeakEntity, Window, div};

use crate::canvas::DrawingCanvas;
use crate::format::count;

#[derive(Clone, Debug)]
pub(crate) struct Sheet {
    pub name: SharedString,
    pub items: usize,
    pub bounds: Rect,
}

/// Sheets are the islands that hold at least 0.5% of the objects (the same
/// rule as "main content"); the rest are stray objects, listed as one row.
pub(crate) fn sheets(d: &Drawing) -> Vec<Sheet> {
    let total = d.item_count();
    let min_items = ((total as f64 * 0.005).ceil() as usize).max(1);
    let (mut main, strays): (Vec<_>, Vec<_>) = d.clusters.iter().partition(|c| c.items >= min_items);
    // Reading order: rows of sheets from the top, each row left to right. A
    // row is a band as tall as the median sheet.
    let mut heights: Vec<f64> = main.iter().map(|c| c.bounds.height()).collect();
    heights.sort_by(f64::total_cmp);
    let band = heights.get(heights.len() / 2).copied().unwrap_or(1.0).max(f64::MIN_POSITIVE);
    main.sort_by(|a, b| {
        let ra = (-a.bounds.max[1] / band).floor();
        let rb = (-b.bounds.max[1] / band).floor();
        ra.total_cmp(&rb).then(a.bounds.min[0].total_cmp(&b.bounds.min[0]))
    });
    let mut out: Vec<Sheet> = main
        .iter()
        .enumerate()
        .map(|(i, c)| Sheet { name: format!("Sheet {}", i + 1).into(), items: c.items, bounds: c.bounds })
        .collect();
    if !strays.is_empty() {
        let items = strays.iter().map(|c| c.items).sum();
        let bounds = strays.iter().fold(Rect::EMPTY, |r, c| r.union(&c.bounds));
        out.push(Sheet { name: "Stray objects".into(), items, bounds });
    }
    out
}

pub(crate) struct SheetList {
    sheets: Vec<Sheet>,
    rows: Vec<usize>,
    selected: Option<usize>,
    canvas: WeakEntity<DrawingCanvas>,
}

impl SheetList {
    pub fn new(d: &Drawing, canvas: &Entity<DrawingCanvas>) -> Self {
        let sheets = sheets(d);
        Self { rows: (0..sheets.len()).collect(), sheets, selected: None, canvas: canvas.downgrade() }
    }
}

impl ListDelegate for SheetList {
    type Item = ListItem;

    fn perform_search(&mut self, query: &str, _: &mut Window, cx: &mut Context<ListState<Self>>) -> Task<()> {
        let q = query.trim().to_lowercase();
        self.rows = (0..self.sheets.len())
            .filter(|&i| q.is_empty() || self.sheets[i].name.to_lowercase().contains(&q))
            .collect();
        self.selected = None;
        cx.notify();
        Task::ready(())
    }

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.rows.len()
    }

    fn render_item(&mut self, ix: IndexPath, _: &mut Window, cx: &mut Context<ListState<Self>>) -> Option<ListItem> {
        let sheet = &self.sheets[*self.rows.get(ix.row)?];
        let muted = cx.theme().muted_foreground;
        Some(
            ListItem::new(("sheet", ix.row)).selected(self.selected == Some(ix.row)).h_8().py_0().child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(div().flex_1().min_w_0().truncate().child(sheet.name.clone()))
                    .child(div().text_color(muted).child(format!("{} objects", count(sheet.items)))),
            ),
        )
    }

    fn set_selected_index(&mut self, ix: Option<IndexPath>, _: &mut Window, cx: &mut Context<ListState<Self>>) {
        self.selected = ix.map(|ix| ix.row);
        cx.notify();
    }

    /// Click or Enter: zoom to the sheet.
    fn confirm(&mut self, _: bool, _: &mut Window, cx: &mut Context<ListState<Self>>) {
        let Some(sheet) = self.selected.and_then(|row| self.rows.get(row)).map(|&i| self.sheets[i].bounds) else {
            return;
        };
        if let Some(canvas) = self.canvas.upgrade() {
            canvas.update(cx, |c, cx| c.zoom_to(sheet, cx));
        }
    }
}
