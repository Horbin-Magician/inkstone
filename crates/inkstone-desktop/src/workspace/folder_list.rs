//! Configurable columns for the expanded folder view.
use super::*;
use gpui_component::{
    menu::{ContextMenuExt, PopupMenuItem},
    table::{Column, DataTable, TableDelegate, TableEvent, TableState},
};
use inkstone_core::properties::{RATING, rating_units};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct FileMetadata {
    cells: BTreeMap<String, String>,
    properties: Vec<inkstone_core::properties::Property>,
    error: Option<String>,
}

#[derive(Default)]
pub(super) struct Metadata {
    index: std::sync::Weak<Index>,
    rows: BTreeMap<PathBuf, FileMetadata>,
    keys: BTreeSet<String>,
    task: Option<Task<()>>,
    table: Option<Entity<TableState<FolderTable>>>,
}

fn display_value(value: serde_json::Value) -> String {
    use serde_json::Value;
    match value {
        Value::Null => String::new(),
        Value::String(s) => s,
        Value::Array(items) => items
            .into_iter()
            .map(display_value)
            .collect::<Vec<_>>()
            .join("、"),
        other => other.to_string(),
    }
}

impl Metadata {
    pub(super) fn invalidate_properties(&mut self) {
        self.index = Default::default();
    }

    pub(super) fn clear_table(&mut self) {
        self.table = None;
    }

    fn load(
        files: &[PathBuf],
        index: Arc<Index>,
        vault: Vault,
        cx: &mut Context<Workspace>,
    ) -> Self {
        let mut state = Self {
            index: Arc::downgrade(&index),
            ..Default::default()
        };
        let files = files.to_vec();
        let task = cx.background_executor().spawn(async move {
            let mut rows = BTreeMap::new();
            let mut keys = BTreeSet::new();
            let mut complete = index.errors.is_empty();
            for path in files {
                let attachment;
                let mut row = FileMetadata::default();
                let source = if let Some(note) = index.notes.get(&path) {
                    Some(note.text.as_str())
                } else if let Ok(full) = vault.file_path(&path) {
                    attachment = attachment_properties::AttachmentProperties::open(&full);
                    row.error = attachment.source.as_ref().err().cloned();
                    complete &= row.error.is_none();
                    attachment.text()
                } else {
                    complete = false;
                    None
                };
                row.properties = inkstone_core::properties::parse(source.unwrap_or_default());
                for prop in &row.properties {
                    if prop.name.is_empty() {
                        continue;
                    }
                    keys.insert(prop.name.clone());
                    row.cells.insert(
                        prop.name.clone(),
                        serde_json::from_str(&prop.value)
                            .map(display_value)
                            .unwrap_or_else(|_| prop.value.clone()),
                    );
                }
                if !row.properties.is_empty() || row.error.is_some() {
                    rows.insert(path, row);
                }
            }
            (rows, keys, complete)
        });
        // Dropping the previous state cancels its foreground completion.
        state.task = Some(cx.spawn(async move |this, cx| {
            let (rows, keys, complete) = task.await;
            let _ = this.update(cx, |this, cx| {
                if !this
                    .folder_metadata
                    .index
                    .ptr_eq(&Arc::downgrade(&this.index))
                {
                    return;
                }
                if complete {
                    let columns = &mut this.ui.prefs.folder_columns;
                    let previous_count = columns.len();
                    columns.retain(|key| {
                        BUILTIN_COLUMNS.contains(&key.as_str()) || keys.contains(key)
                    });
                    if columns.len() != previous_count {
                        if columns.is_empty() {
                            columns.push(String::new());
                        }
                        this.persist_workspace(cx);
                    }
                }
                this.folder_metadata.rows = rows;
                this.folder_metadata.keys = keys;
                cx.notify();
            });
        }));
        state
    }
}

const BUILTIN_COLUMNS: [&str; 6] = ["", "title", "authors", "year", "publication", RATING];

fn label(key: &str) -> &str {
    match key {
        "" => "文件名",
        RATING => "评级",
        "title" => "论文标题",
        "authors" => "作者",
        "year" => "发表年份",
        "publication" => "期刊名",
        custom => custom,
    }
}

fn column_sizes(key: &str) -> (f32, f32) {
    match key {
        "year" => (80., 88.),
        RATING => (120., 128.),
        "title" | "" => (128., 220.),
        _ => (96., 160.),
    }
}

const FILE_LIST_INSET: f32 = 6.;

const FILE_TYPE_WIDTH: f32 = 44.;

fn file_type_cell() -> Div {
    div()
        .absolute()
        .left_0()
        .top_0()
        .bottom_0()
        .w(px(FILE_TYPE_WIDTH))
        .flex()
        .items_center()
        .justify_center()
}

struct FolderTable {
    workspace: WeakEntity<Workspace>,
    folder: PathBuf,
    columns: Vec<String>,
    weights: BTreeMap<String, f32>,
}

impl FolderTable {
    fn rating_cell(&self, row: usize, cx: &mut App) -> AnyElement {
        let Some(workspace) = self.workspace.upgrade() else {
            return gpui::Empty.into_any_element();
        };
        let state = workspace.read(cx);
        let Some(path) = self.files(state).get(row).cloned() else {
            return gpui::Empty.into_any_element();
        };
        let rating = if let Some(pane) = state
            .tabs
            .iter()
            .find(|tab| tab.path == path && tab.preview.is_none())
            .map(|tab| tab.pane.clone())
        {
            pane.update(cx, |pane, cx| {
                pane.properties(cx)
                    .iter()
                    .find(|p| p.name == RATING)
                    .and_then(|p| rating_units(&p.value))
            })
        } else {
            state
                .folder_metadata
                .rows
                .get(&path)
                .and_then(|row| row.cells.get(RATING))
                .and_then(|value| rating_units(value))
        }
        .unwrap_or(0);
        let weak = self.workspace.clone();
        let picker = star_picker::StarPicker::new(
            format!("file-rating:{}", path.display()),
            rating,
            20.,
            move |units, window, cx| {
                let _ = weak.update(cx, |workspace, cx| {
                    if let Err(error) = workspace.set_file_rating(&path, units, window, cx) {
                        workspace.notifications.publish(error.to_string());
                    } else {
                        // A second click can arrive before the metadata reload finishes.
                        workspace
                            .folder_metadata
                            .rows
                            .entry(path.clone())
                            .or_default()
                            .cells
                            .insert(RATING.into(), (f32::from(units) / 2.).to_string());
                    }
                    cx.notify();
                });
            },
        );
        div()
            .id(("rating-cell", row))
            .debug_selector(move || format!("rating-cell-{row}"))
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(picker)
            .into_any_element()
    }

    fn files<'a>(&self, workspace: &'a Workspace) -> &'a [PathBuf] {
        workspace
            .ui
            .folder_files
            .as_ref()
            .and_then(|folders| folders.get(&self.folder))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
}

impl TableDelegate for FolderTable {
    fn rows_count(&self, cx: &App) -> usize {
        self.workspace
            .upgrade()
            .map_or(0, |w| self.files(w.read(cx)).len())
    }

    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn column(&self, col: usize, _: &App) -> Column {
        let key = &self.columns[col];
        let (minimum, preferred) = column_sizes(key);
        Column::new(key.clone(), label(key).to_owned())
            .width(px(preferred))
            .min_width(px(minimum))
    }

    fn fill_column_widths(&self) -> bool {
        true
    }

    fn reserved_column_space(&self) -> Pixels {
        px(FILE_TYPE_WIDTH)
    }

    fn column_fill_weight(&self, col: usize) -> Option<f32> {
        self.weights.get(&self.columns[col]).copied()
    }

    fn column_fill_weights_changed(
        &mut self,
        weights: impl Iterator<Item = f32>,
        cx: &mut Context<TableState<Self>>,
    ) {
        self.weights
            .extend(self.columns.iter().cloned().zip(weights));
        let _ = self.workspace.update(cx, |workspace, cx| {
            workspace
                .ui
                .prefs
                .folder_column_weights
                .clone_from(&self.weights);
            workspace.persist_workspace(cx);
        });
    }

    fn render_last_empty_col(
        &mut self,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        gpui::Empty
    }

    fn render_header(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> Stateful<Div> {
        let weak = self.workspace.clone();
        let theme = gpui_component::Theme::global(cx);
        div()
            .id("header")
            .relative()
            .pl(px(FILE_TYPE_WIDTH))
            .child(
                file_type_cell()
                    .bg(theme.tokens.table_head)
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .absolute()
                            .right_0()
                            .top_0()
                            .bottom_0()
                            .w(px(1.))
                            .bg(theme.table_row_border),
                    )
                    .child("类型"),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .context_menu(move |mut menu, _, cx| {
                        let Some(workspace) = weak.upgrade() else {
                            return menu;
                        };
                        let this = workspace.read(cx);
                        let columns = &this.ui.prefs.folder_columns;
                        let mut keys = BTreeSet::from(BUILTIN_COLUMNS);
                        keys.extend(this.folder_metadata.keys.iter().map(String::as_str));
                        let choices = columns
                            .iter()
                            .map(String::as_str)
                            .chain(keys.into_iter().filter(|k| !columns.iter().any(|c| c == k)));
                        menu = menu.scrollable(true);
                        for key in choices {
                            let checked = columns.iter().any(|c| c == key);
                            let weak = weak.clone();
                            let key = key.to_owned();
                            menu = menu.item(
                                PopupMenuItem::new(label(&key).to_owned())
                                    .checked(checked)
                                    .disabled(checked && columns.len() == 1)
                                    .on_click(move |_, _, cx| {
                                        let _ = weak.update(cx, |this, cx| {
                                            let columns = &mut this.ui.prefs.folder_columns;
                                            if let Some(i) = columns.iter().position(|c| c == &key)
                                            {
                                                if columns.len() == 1 {
                                                    return;
                                                }
                                                columns.remove(i);
                                            } else {
                                                columns.push(key.clone());
                                            }
                                            this.persist_workspace(cx);
                                            cx.notify();
                                        });
                                    }),
                            );
                        }
                        menu
                    }),
            )
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        div()
            .text_color(gpui_component::Theme::global(cx).muted_foreground)
            .child("此文件夹中没有文件")
    }

    fn render_td(
        &mut self,
        row: usize,
        col: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let key = &self.columns[col];
        if key == RATING {
            return self.rating_cell(row, cx);
        }
        let value = self.workspace.upgrade().and_then(|w| {
            let w = w.read(cx);
            let path = self.files(w).get(row)?;
            let metadata = w.folder_metadata.rows.get(path).map(|row| &row.cells);
            let has_visible_field = |key: &String| {
                key.is_empty()
                    || metadata
                        .and_then(|fields| fields.get(key))
                        .is_some_and(|value| !value.trim().is_empty())
            };
            if key.is_empty() || (col == 0 && !self.columns.iter().any(has_visible_field)) {
                Some(path.file_name()?.to_string_lossy().into_owned())
            } else {
                metadata?.get(key).cloned()
            }
        });
        div()
            .truncate()
            .child(value.unwrap_or_default())
            .into_any_element()
    }

    fn render_tr(
        &mut self,
        row: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> Stateful<Div> {
        let indicator = self.workspace.upgrade().and_then(|w| {
            self.files(w.read(cx))
                .get(row)
                .map(|path| w.read(cx).file_type_indicator(path))
        });
        div()
            .relative()
            .pl(px(FILE_TYPE_WIDTH))
            .children(indicator.map(|icon| {
                file_type_cell()
                    .debug_selector(move || format!("folder-type-{row}"))
                    .child(icon)
            }))
            .id(("folder-file", row))
            .debug_selector(move || format!("folder-file-{row}"))
            .cursor_pointer()
            .rounded(px(5.))
            .border_b_0()
            .when(row % 2 == 1, |row| {
                row.bg(gpui_component::Theme::global(cx).tokens.table_even)
            })
    }

    fn move_column(
        &mut self,
        from: usize,
        to: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        let key = self.columns.remove(from);
        self.columns.insert(to, key);
        let _ = self.workspace.update(cx, |w, cx| {
            w.ui.prefs.folder_columns.clone_from(&self.columns);
            w.persist_workspace(cx);
            cx.notify();
        });
    }
}

impl Workspace {
    pub(super) fn selected_folder_file(&self, cx: &App) -> Option<&std::path::Path> {
        if !self.showing_folder_list() {
            return None;
        }
        let table = self.folder_metadata.table.as_ref()?.read(cx);
        let delegate = table.delegate();
        if self.ui.tree_active.as_ref().cloned().unwrap_or_default() != delegate.folder {
            return None;
        }
        delegate
            .files(self)
            .get(table.selected_row()?)
            .map(PathBuf::as_path)
    }

    pub(super) fn folder_properties(
        &self,
        path: &std::path::Path,
    ) -> Result<&[inkstone_core::properties::Property], &str> {
        match self.folder_metadata.rows.get(path) {
            Some(row) => match &row.error {
                Some(error) => Err(error),
                None => Ok(&row.properties),
            },
            None => Ok(&[]),
        }
    }

    pub(super) fn folder_file_list(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let folder = self.ui.tree_active.clone().unwrap_or_default();
        if !self
            .folder_metadata
            .index
            .ptr_eq(&Arc::downgrade(&self.index))
            && let Some(vault) = self.vault.clone()
        {
            let mut next = Metadata::load(&self.tree_files, self.index.clone(), vault, cx);
            next.table = self.folder_metadata.table.take();
            next.rows = std::mem::take(&mut self.folder_metadata.rows);
            next.keys = std::mem::take(&mut self.folder_metadata.keys);
            self.folder_metadata = next;
        }
        if self
            .folder_metadata
            .table
            .as_ref()
            .is_some_and(|table| table.read(cx).delegate().folder != folder)
        {
            self.folder_metadata.table = None;
        }
        let columns = &self.ui.prefs.folder_columns;
        let workspace = cx.weak_entity();
        let state = self.folder_metadata.table.get_or_insert_with(|| {
            let delegate = FolderTable {
                workspace,
                folder,
                columns: columns.clone(),
                weights: self.ui.prefs.folder_column_weights.clone(),
            };
            let table = cx.new(|cx| TableState::new(delegate, window, cx).col_selectable(false));
            cx.subscribe_in(
                &table,
                window,
                |this, table, event, window, cx| match event {
                    TableEvent::SelectRow(_) => {
                        this.ui.right_mode = 4;
                        this.ui.prefs.right_open = true;
                        cx.notify();
                    }
                    TableEvent::DoubleClickedRow(row) => {
                        if let Some(path) = table.read(cx).delegate().files(this).get(*row).cloned()
                        {
                            this.open_tree_file(path, window, cx);
                        }
                    }
                    TableEvent::ClearSelection => cx.notify(),
                    _ => {}
                },
            )
            .detach();
            table
        });
        if state.read(cx).delegate().columns != *columns {
            state.update(cx, |state, cx| {
                state.delegate_mut().columns.clone_from(columns);
                state.refresh(cx);
            });
        }
        div()
            .debug_selector(|| "folder-table".into())
            .size_full()
            .min_w_0()
            .px(px(FILE_LIST_INSET))
            .bg(gpui_component::Theme::global(cx).tokens.table)
            .child(DataTable::new(state).bordered(false))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use std::{fs, path::Path};

    #[gpui::test]
    fn folder_ratings_persist_half_stars_and_clear_independently(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(star_picker::init);
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("a.md"), "正文").unwrap();
        fs::write(root.path().join("b.pdf"), "").unwrap();
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, _, cx| {
                let vault = Vault::open(root.path(), app_dir().join("recovery")).unwrap();
                w.index = Arc::new(Index::build(&vault).unwrap());
                w.vault = Some(vault);
                assert!(w.ui.prefs.folder_columns.iter().any(|key| key == RATING));
                w.ui.prefs.folder_columns = vec![String::new(), RATING.into()];
                w.ui.folder_files = Some(Default::default());
                w.sync_index_ui(cx);
            })
            .unwrap();
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.simulate_resize(size(px(1400.), px(800.)));
        for (cell, offset, pdf_rating) in [
            ("rating-cell-0", 65., None),
            ("rating-cell-1", 95., Some("5")),
            ("rating-cell-1", 95., Some("0")),
            ("rating-cell-1", 85., Some("4.5")),
            ("rating-cell-1", 85., Some("0")),
        ] {
            visual.run_until_parked();
            visual.update(|window, cx| window.draw(cx).clear(cx));
            let bounds = visual.debug_bounds(cell).unwrap();
            visual.simulate_click(
                point(bounds.left() + px(offset), bounds.center().y),
                Modifiers::default(),
            );
            visual.run_until_parked();
            assert_eq!(
                fs::read_to_string(root.path().join("a.md")).unwrap(),
                "---\nrating: 3.5\n---\n正文"
            );
            let attachment =
                attachment_properties::AttachmentProperties::open(&root.path().join("b.pdf"));
            let properties = inkstone_core::properties::parse(attachment.text().unwrap());
            assert_eq!(
                properties
                    .iter()
                    .find(|p| p.name == RATING)
                    .map(|p| p.value.as_str()),
                pdf_rating
            );
        }
        for (key, expected) in [("right", "0.5"), ("right", "1")] {
            visual.simulate_keystrokes(key);
            visual.run_until_parked();
            let attachment =
                attachment_properties::AttachmentProperties::open(&root.path().join("b.pdf"));
            assert_eq!(
                attachment.text().unwrap(),
                format!("---\nrating: {expected}\n---\n")
            );
        }
    }

    #[gpui::test]
    fn expanded_folder_list_configures_note_and_attachment_columns(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("note.md"),
            "---\ntitle: 笔记标题\nstatus: 已读\n---\n正文",
        )
        .unwrap();
        let pdf = root.path().join("paper.pdf");
        fs::write(&pdf, "").unwrap();
        fs::write(
            inkstone_core::properties::sidecar(&pdf),
            "---\nauthors: [Alice, Bob]\nyear: 2025\npublication: 期刊\n---\n",
        )
        .unwrap();
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, _, cx| {
                let vault = Vault::open(root.path(), app_dir().join("recovery")).unwrap();
                w.index = Arc::new(Index::build(&vault).unwrap());
                w.vault = Some(vault);
                w.ui.folder_files = Some(Default::default());
                w.ui.prefs.folder_columns.retain(|key| key != RATING);
                w.ui.prefs.folder_columns.push("123".into());
                w.sync_index_ui(cx);
            })
            .unwrap();
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.simulate_resize(size(px(1400.), px(800.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        visual.run_until_parked();
        handle
            .update(&mut visual, |w, _, _| {
                let rows = &w.folder_metadata.rows;
                assert_eq!(rows[Path::new("note.md")].cells["title"], "笔记标题");
                assert_eq!(rows[Path::new("paper.pdf")].cells["authors"], "Alice、Bob");
                assert_eq!(rows[Path::new("paper.pdf")].cells["year"], "2025");
                assert_eq!(rows[Path::new("paper.pdf")].cells["publication"], "期刊");
                assert!(w.folder_metadata.keys.contains("status"));
                assert!(!w.ui.prefs.folder_columns.iter().any(|key| key == "123"));
            })
            .unwrap();

        visual.update(|window, cx| window.draw(cx).clear(cx));
        let headers = |visual: &mut VisualTestContext| {
            visual.update(|window, _| {
                let nodes = gpui_base::test_support::snapshots(window);
                [0usize, 1, 2, 3, 4].map(|col| {
                    let id = ElementId::from(("col-header", col));
                    nodes
                        .iter()
                        .find(|n| n.path().last() == Some(&id))
                        .unwrap()
                        .bounds()
                })
            })
        };
        let [first, original_second, _, _, last] = headers(&mut visual);
        assert!(visual.debug_bounds("folder-columns").is_none());
        let table = visual.debug_bounds("folder-table").unwrap();
        let pane = visual.debug_bounds("file-open-drop").unwrap();
        assert!(visual.debug_bounds("folder-file-1").is_some());
        assert!(visual.debug_bounds("folder-file-2").is_none());
        let indicator = visual.debug_bounds("folder-type-0").unwrap();
        assert!((indicator.right() - first.left()).abs() <= px(1.));
        assert_eq!(first.top(), table.top());
        assert_eq!(table.left(), pane.left());
        assert_eq!(table.right(), pane.right());
        assert_eq!(table.bottom(), pane.bottom());
        assert!((last.right() + px(FILE_LIST_INSET) - table.right()).abs() <= px(1.));
        let divider = point(first.right() - px(1.), first.center().y);
        visual.simulate_mouse_down(divider, MouseButton::Left, Modifiers::default());
        for dx in [8., 32.] {
            visual.simulate_mouse_move(
                divider + point(px(dx), px(0.)),
                MouseButton::Left,
                Modifiers::default(),
            );
        }
        visual.simulate_mouse_up(
            divider + point(px(32.), px(0.)),
            MouseButton::Left,
            Modifiers::default(),
        );
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let [resized, second, _, _, last] = headers(&mut visual);
        assert!(resized.right() > first.right());
        assert!((second.right() - original_second.right()).abs() <= px(1.));
        assert!((last.right() + px(FILE_LIST_INSET) - table.right()).abs() <= px(1.));
        let saved = inkstone_core::preferences::Preferences::load(
            &root.path().join(".inkstone-workspace.json"),
        );
        assert!(saved.folder_column_weights[""] > saved.folder_column_weights["title"]);
        let check_widths = |visual: &mut VisualTestContext| {
            visual.run_until_parked();
            visual.update(|window, cx| window.draw(cx).clear(cx));
            let [filename, title, ..] = headers(visual);
            assert!((filename.size.width - resized.size.width).abs() <= px(1.));
            assert!((title.size.width - second.size.width).abs() <= px(1.));
        };
        handle
            .update(&mut visual, |w, _, cx| {
                w.ui.prefs.folder_columns.remove(0);
                cx.notify();
            })
            .unwrap();
        visual.run_until_parked();
        handle
            .update(&mut visual, |w, _, cx| {
                w.ui.prefs.folder_columns.insert(0, String::new());
                cx.notify();
            })
            .unwrap();
        check_widths(&mut visual);

        handle
            .update(&mut visual, |w, _, cx| {
                w.ui.tree_active = Some("subfolder".into());
                cx.notify();
            })
            .unwrap();
        check_widths(&mut visual);
        handle
            .update(&mut visual, |w, _, cx| {
                assert_eq!(
                    w.folder_metadata
                        .table
                        .as_ref()
                        .unwrap()
                        .read(cx)
                        .delegate()
                        .folder,
                    Path::new("subfolder")
                );
                w.folder_metadata = Metadata::default();
                w.ui.prefs = saved;
                w.ui.tree_active = None;
                cx.notify();
            })
            .unwrap();
        check_widths(&mut visual);

        let from = second.center();
        let to = point(first.left() + px(12.), first.center().y);
        visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_move(
            from + point(px(8.), px(0.)),
            MouseButton::Left,
            Modifiers::default(),
        );
        visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        let click = |selector: &'static str, visual: &mut VisualTestContext| {
            visual.run_until_parked();
            visual.update(|window, cx| window.draw(cx).clear(cx));
            let bounds = visual.debug_bounds(selector).unwrap();
            visual.simulate_click(bounds.center(), Modifiers::default());
        };
        let open_menu = |visual: &mut VisualTestContext| {
            visual.run_until_parked();
            visual.update(|window, cx| window.draw(cx).clear(cx));
            visual.simulate_mouse_down(first.center(), MouseButton::Right, Modifiers::default());
            visual.simulate_mouse_up(first.center(), MouseButton::Right, Modifiers::default());
        };
        open_menu(&mut visual);
        click("popup-menu-item-Integer(6)", &mut visual); // Show status.
        open_menu(&mut visual);
        click("popup-menu-item-Integer(1)", &mut visual); // Hide filename.
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        handle
            .update(&mut visual, |w, _, cx| {
                let table = w.folder_metadata.table.as_ref().unwrap().read(cx);
                assert_eq!(
                    table.headers(cx),
                    ["论文标题", "作者", "发表年份", "期刊名", "status"]
                );
            })
            .unwrap();
        let current = headers(&mut visual);
        assert!((current[4].right() + px(FILE_LIST_INSET) - table.right()).abs() <= px(1.));
        visual.simulate_resize(size(px(1600.), px(800.)));
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let wider = visual.debug_bounds("folder-table").unwrap();
        assert!(wider.size.width > table.size.width);
        assert!(
            (headers(&mut visual)[4].right() + px(FILE_LIST_INSET) - wider.right()).abs() <= px(1.)
        );

        handle
            .update(&mut visual, |w, _, cx| {
                w.ui.prefs
                    .folder_columns
                    .extend((0..20).map(|i| format!("extra-{i}")));
                cx.notify();
            })
            .unwrap();
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let indicator = visual.debug_bounds("folder-type-0").unwrap();
        assert!((indicator.left() - px(FILE_LIST_INSET) - wider.left()).abs() <= px(1.));
        assert_eq!(
            headers(&mut visual).map(|h| h.size.width),
            [128., 96., 80., 96., 96.].map(px)
        );
        let saved = inkstone_core::preferences::Preferences::load(
            &root.path().join(".inkstone-workspace.json"),
        );
        assert_eq!(
            saved.folder_columns,
            ["title", "authors", "year", "publication", "status"]
        );

        // The selected folder has no rows, but the PDF elsewhere still uses status.
        fs::write(root.path().join("note.md"), "正文").unwrap();
        let sidecar = inkstone_core::properties::sidecar(&pdf);
        fs::write(&sidecar, "---\nstatus: 待读\n---\n").unwrap();
        let refresh = |visual: &mut VisualTestContext| {
            handle
                .update(visual, |w, _, cx| {
                    w.index = Arc::new(Index::build(w.vault.as_ref().unwrap()).unwrap());
                    w.sync_index_ui(cx);
                    cx.notify();
                })
                .unwrap();
            visual.update(|window, cx| window.draw(cx).clear(cx));
            visual.run_until_parked();
            visual.update(|window, cx| window.draw(cx).clear(cx));
        };
        handle
            .update(&mut visual, |w, _, _| {
                w.ui.tree_active = Some("subfolder".into());
                w.ui.prefs.folder_columns = vec!["status".into()];
            })
            .unwrap();
        refresh(&mut visual);
        handle
            .update(&mut visual, |w, _, _| {
                assert_eq!(w.ui.prefs.folder_columns, ["status"]);
            })
            .unwrap();

        fs::remove_file(sidecar).unwrap();
        refresh(&mut visual);
        handle
            .update(&mut visual, |w, _, cx| {
                assert_eq!(
                    w.folder_metadata
                        .table
                        .as_ref()
                        .unwrap()
                        .read(cx)
                        .headers(cx),
                    ["文件名"]
                );
            })
            .unwrap();
        let saved = inkstone_core::preferences::Preferences::load(
            &root.path().join(".inkstone-workspace.json"),
        );
        assert_eq!(saved.folder_columns, [""]);
    }
}
