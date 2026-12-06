//! Recent drawings (docs/DESIGN.md §6.5, §10): in the empty state with
//! name, folder and when last opened; arrows and Enter open one. Files that
//! are gone say "Not found" and can be removed from the list.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui_kit::component::{
    ActiveTheme as _, IndexPath, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    list::{ListDelegate, ListItem, ListState},
    tooltip::Tooltip,
};
use gpui_kit::{
    App, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, WeakEntity, Window, div, prelude::FluentBuilder as _,
};

use crate::document::file_name;
use crate::format::when;
use crate::persist::{self, RecentDrawing};
use crate::workspace::Workspace;

struct Row {
    path: PathBuf,
    name: SharedString,
    folder: SharedString,
    when: SharedString,
    /// Unknown until checked off the UI thread (a network folder can be slow).
    exists: Option<bool>,
}

pub(crate) struct RecentList {
    rows: Vec<Row>,
    selected: Option<usize>,
    workspace: WeakEntity<Workspace>,
}

impl RecentList {
    pub fn new(workspace: WeakEntity<Workspace>) -> Self {
        Self { rows: Vec::new(), selected: None, workspace }
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Rebuild the rows from the remembered list, keeping what is known
    /// about which files exist.
    pub fn set_recent(&mut self, recent: &[RecentDrawing]) {
        let known: HashMap<PathBuf, bool> =
            self.rows.iter().filter_map(|r| Some((r.path.clone(), r.exists?))).collect();
        let now = chrono::Utc::now().timestamp();
        let offset = *chrono::Local::now().offset();
        self.rows = recent
            .iter()
            .map(|r| Row {
                name: file_name(&r.path),
                folder: r.path.parent().map(|p| p.display().to_string()).unwrap_or_default().into(),
                when: when(r.opened, now, offset).into(),
                exists: known.get(&r.path).copied(),
                path: r.path.clone(),
            })
            .collect();
        self.selected = self.selected.filter(|&i| i < self.rows.len());
    }

    pub fn set_exists(&mut self, found: &[(PathBuf, bool)]) {
        for row in &mut self.rows {
            if let Some((_, exists)) = found.iter().find(|(p, _)| p == &row.path) {
                row.exists = Some(*exists);
            }
        }
    }
}

/// Which of `paths` exist; run off the UI thread.
pub(crate) fn check_exist(paths: Vec<PathBuf>) -> Vec<(PathBuf, bool)> {
    paths.into_iter().map(|p| (p.clone(), Path::new(&p).is_file())).collect()
}

/// Menu labels for the recent list: the file name, plus the folder name when
/// two recent drawings share a name.
pub fn menu_labels(recent: &[RecentDrawing]) -> Vec<(String, PathBuf)> {
    recent
        .iter()
        .map(|r| {
            let name = file_name(&r.path).to_string();
            let twins = recent.iter().filter(|o| file_name(&o.path).eq_ignore_ascii_case(&name)).count();
            let folder = r.path.parent().and_then(|p| p.file_name()).map(|f| f.to_string_lossy().to_string());
            let label = match folder {
                Some(folder) if twins > 1 => format!("{name} ({folder})"),
                _ => name,
            };
            (label, r.path.clone())
        })
        .collect()
}

impl ListDelegate for RecentList {
    type Item = ListItem;

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.rows.len()
    }

    fn render_item(&mut self, ix: IndexPath, _: &mut Window, cx: &mut Context<ListState<Self>>) -> Option<ListItem> {
        let row = self.rows.get(ix.row)?;
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let missing = row.exists == Some(false);
        let full_path: SharedString = row.path.display().to_string().into();
        let remove = row.path.clone();
        Some(
            ListItem::new(("recent", ix.row)).selected(self.selected == Some(ix.row)).h_8().py_0().child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .child(
                        div()
                            .flex_none()
                            .max_w_1_2()
                            .truncate()
                            .when(missing, |d| d.text_color(muted))
                            .child(row.name.clone()),
                    )
                    .child(
                        div()
                            .id(("recent-folder", ix.row))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .text_color(muted)
                            .child(row.folder.clone())
                            .tooltip(move |window, cx| Tooltip::new(full_path.clone()).build(window, cx)),
                    )
                    .child(if missing {
                        h_flex()
                            .flex_none()
                            .gap_2()
                            .text_sm()
                            .text_color(muted)
                            .child("Not found")
                            .child(
                                Button::new(("recent-remove", ix.row))
                                    .xsmall()
                                    .ghost()
                                    .label("Remove from list")
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        let path = remove.clone();
                                        persist::update(cx, |s| s.remove_recent(&path));
                                    }),
                            )
                            .into_any_element()
                    } else {
                        div().flex_none().text_sm().text_color(muted).child(row.when.clone()).into_any_element()
                    }),
            ),
        )
    }

    fn set_selected_index(&mut self, ix: Option<IndexPath>, _: &mut Window, cx: &mut Context<ListState<Self>>) {
        self.selected = ix.map(|ix| ix.row);
        cx.notify();
    }

    /// Click or Enter: open it. A missing file opens to "Can't open …", which
    /// offers to remove it from the list.
    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let Some(path) = self.selected.and_then(|i| self.rows.get(i)).map(|r| r.path.clone()) else { return };
        if let Some(ws) = self.workspace.upgrade() {
            ws.update(cx, |ws, cx| ws.open_path(path, window, cx));
        }
    }

    fn perform_search(&mut self, _: &str, _: &mut Window, _: &mut Context<ListState<Self>>) -> Task<()> {
        Task::ready(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_labels_add_the_folder_only_when_names_clash() {
        let r = |p: &str| RecentDrawing { path: p.into(), opened: 0 };
        let labels = menu_labels(&[r("/jobs/a/plan.dwg"), r("/jobs/b/PLAN.dwg"), r("/jobs/b/site.dwg")]);
        let labels: Vec<&str> = labels.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(labels, ["plan.dwg (a)", "PLAN.dwg (b)", "site.dwg"]);
    }
}
