//! Configurable columns for the expanded folder view.
use super::*;
use gpui_component::{
    button::{Button, ButtonVariants},
    menu::{DropdownMenu, PopupMenuItem},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Metadata {
    folder: Option<PathBuf>,
    index: std::sync::Weak<Index>,
    rows: BTreeMap<PathBuf, BTreeMap<String, String>>,
    keys: BTreeSet<String>,
    task: Option<Task<()>>,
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
    fn load(
        folder: PathBuf,
        files: &[PathBuf],
        index: Arc<Index>,
        vault: Vault,
        cx: &mut Context<Workspace>,
    ) -> Self {
        let mut state = Self {
            folder: Some(folder),
            index: Arc::downgrade(&index),
            ..Default::default()
        };
        let files = files.to_vec();
        let task = cx.background_executor().spawn(async move {
            let mut rows = BTreeMap::new();
            let mut keys = BTreeSet::new();
            for path in files {
                let attachment;
                let source = if let Some(note) = index.notes.get(&path) {
                    Some(note.text.as_str())
                } else if let Ok(full) = vault.file_path(&path) {
                    attachment = attachment_properties::AttachmentProperties::open(&full);
                    attachment.text()
                } else {
                    None
                };
                let mut row = BTreeMap::new();
                for prop in inkstone_core::properties::parse(source.unwrap_or_default()) {
                    if prop.name.is_empty() {
                        continue;
                    }
                    keys.insert(prop.name.clone());
                    row.insert(
                        prop.name,
                        serde_json::from_str(&prop.value)
                            .map(display_value)
                            .unwrap_or(prop.value),
                    );
                }
                if !row.is_empty() {
                    rows.insert(path, row);
                }
            }
            (rows, keys)
        });
        // Dropping the previous state cancels its foreground completion.
        state.task = Some(cx.spawn(async move |this, cx| {
            let (rows, keys) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.folder_metadata.rows = rows;
                this.folder_metadata.keys = keys;
                cx.notify();
            });
        }));
        state
    }
}

fn label(key: &str) -> &str {
    match key {
        "" => "文件名",
        "title" => "论文标题",
        "authors" => "作者",
        "year" => "发表年份",
        "publication" => "期刊名",
        custom => custom,
    }
}

fn width(key: &str) -> f32 {
    match key {
        "year" => 88.,
        "title" | "" => 220.,
        _ => 160.,
    }
}

#[derive(Clone)]
struct DraggedColumn(String);

impl Render for DraggedColumn {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .bg(gpui_component::Theme::global(cx).popover)
            .child(label(&self.0).to_owned())
    }
}

impl Workspace {
    pub(super) fn folder_file_list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let folder = self.ui.tree_active.clone().unwrap_or_default();
        let files = self
            .ui
            .folder_files
            .as_ref()
            .and_then(|folders| folders.get(&folder))
            .map(Vec::as_slice)
            .unwrap_or_default();
        let count = files.len();
        if (self.folder_metadata.folder.as_ref() != Some(&folder)
            || !self
                .folder_metadata
                .index
                .ptr_eq(&Arc::downgrade(&self.index)))
            && let Some(vault) = self.vault.clone()
        {
            self.folder_metadata =
                Metadata::load(folder.clone(), files, self.index.clone(), vault, cx);
        }
        let columns = &self.ui.prefs.folder_columns;
        let title = if folder.as_os_str().is_empty() {
            "笔记库根目录".to_owned()
        } else {
            folder.display().to_string()
        };
        let colors = crate::theme::palette(self.ui.prefs.light);
        let chooser = Button::new("folder-columns")
            .ghost()
            .label("显示列")
            .debug_selector(|| "folder-columns".into())
            .dropdown_menu({
                let weak = cx.weak_entity();
                move |mut menu, _, cx| {
                    let Some(workspace) = weak.upgrade() else {
                        return menu;
                    };
                    let this = workspace.read(cx);
                    let columns = &this.ui.prefs.folder_columns;
                    let mut keys = BTreeSet::from(["", "title", "authors", "year", "publication"]);
                    keys.extend(this.folder_metadata.keys.iter().map(String::as_str));
                    keys.extend(this.ui.prefs.property_types.keys().map(String::as_str));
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
                                        if let Some(i) = columns.iter().position(|c| c == &key) {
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
                }
            });
        let header = div()
            .flex()
            .flex_shrink_0()
            .border_b_1()
            .border_color(colors.border)
            .children(columns.iter().enumerate().map(|(i, key)| {
                let target = key.clone();
                div()
                    .id(("folder-column", i))
                    .debug_selector(move || format!("folder-column-{i}").into())
                    .w(px(width(key)))
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .truncate()
                    .cursor_grab()
                    .child(label(key).to_owned())
                    .on_drag(DraggedColumn(key.clone()), |drag, _, _, cx| {
                        cx.new(|_| drag.clone())
                    })
                    .drag_over::<DraggedColumn>(move |s, _, _, _| s.bg(colors.hover))
                    .on_drop(cx.listener(move |this, drag: &DraggedColumn, _, cx| {
                        let columns = &mut this.ui.prefs.folder_columns;
                        if let (Some(from), Some(to)) = (
                            columns.iter().position(|k| k == &drag.0),
                            columns.iter().position(|k| k == &target),
                        ) && from != to
                        {
                            let key = columns.remove(from);
                            columns.insert(to, key);
                            this.persist_workspace(cx);
                            cx.notify();
                        }
                    }))
            }));
        let table_width: f32 = columns.iter().map(|k| width(k)).sum();
        let rows = uniform_list(
            SharedString::from(format!("folder-files-{}", folder.display())),
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let files = this
                    .ui
                    .folder_files
                    .as_ref()
                    .and_then(|folders| folders.get(&folder));
                range
                    .filter_map(|i| {
                        let path = files?.get(i)?.clone();
                        let properties = this.folder_metadata.rows.get(&path);
                        let cells = this.ui.prefs.folder_columns.iter().map(|key| {
                            let value = if key.is_empty() {
                                path.file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .into_owned()
                            } else {
                                properties
                                    .and_then(|row| row.get(key))
                                    .cloned()
                                    .unwrap_or_default()
                            };
                            div()
                                .w(px(width(key)))
                                .flex_shrink_0()
                                .px_2()
                                .truncate()
                                .child(value)
                        });
                        Some(
                            div()
                                .id(("folder-file", i))
                                .debug_selector(move || format!("folder-file-{i}").into())
                                .flex()
                                .items_center()
                                .h(px(32.))
                                .rounded_md()
                                .cursor_pointer()
                                .hover(move |s| s.bg(colors.hover))
                                .children(cells)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_tree_file(path.clone(), window, cx)
                                })),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        );
        let table = div()
            .id("folder-table-scroll")
            .flex_1()
            .min_h_0()
            .overflow_x_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .h_full()
                    .w_full()
                    .min_w(px(table_width))
                    .child(header)
                    .child(rows.flex_1().min_h_0()),
            );
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .p_4()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(title),
                    )
                    .child(chooser),
            )
            .child(if count == 0 {
                div()
                    .text_color(colors.muted)
                    .child("此文件夹中没有文件")
                    .into_any_element()
            } else {
                table.into_any_element()
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use std::{fs, path::Path};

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
                assert_eq!(rows[Path::new("note.md")]["title"], "笔记标题");
                assert_eq!(rows[Path::new("paper.pdf")]["authors"], "Alice、Bob");
                assert_eq!(rows[Path::new("paper.pdf")]["year"], "2025");
                assert_eq!(rows[Path::new("paper.pdf")]["publication"], "期刊");
                assert!(w.folder_metadata.keys.contains("status"));
            })
            .unwrap();

        visual.update(|window, cx| window.draw(cx).clear(cx));
        let from = visual.debug_bounds("folder-column-1").unwrap().center();
        let to = visual.debug_bounds("folder-column-0").unwrap().center();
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
        click("folder-columns", &mut visual);
        click("popup-menu-item-Integer(5)", &mut visual); // Show status.
        click("folder-columns", &mut visual);
        click("popup-menu-item-Integer(1)", &mut visual); // Hide filename.
        visual.run_until_parked();
        let saved = inkstone_core::preferences::Preferences::load(
            &root.path().join(".inkstone-workspace.json"),
        );
        assert_eq!(
            saved.folder_columns,
            ["title", "authors", "year", "publication", "status"]
        );
    }
}
