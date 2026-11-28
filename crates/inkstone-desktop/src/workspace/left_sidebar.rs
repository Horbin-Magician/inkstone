//! File tree, filename/full-text search results and sidebar controls.
use super::commands::command;
use super::ui::{NameMode, icon, tool};
use super::*;

const DEFAULT_QUICK_RESULTS: usize = 100;
use crate::theme::MIN_UI_FONT_SIZE;
use gpui_component::menu::{ContextMenuExt, DropdownMenu, PopupMenuItem};
use gpui_component::{
    Disableable, Icon, Selectable, Sizable, button::*, list::ListItem, tree::Tree,
};
use inkstone_core::file_order::SortBy;

#[derive(Clone)]
pub(super) struct DraggedFile {
    pub path: PathBuf,
    pub folder: bool,
    pub generation: u64,
}

impl Render for DraggedFile {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = gpui_component::Theme::global(cx);
        div()
            .px_3()
            .py_1p5()
            .border_1()
            .border_color(theme.border)
            .rounded(px(8.))
            .bg(theme.popover)
            .shadow_md()
            .text_size(px(MIN_UI_FONT_SIZE))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.popover_foreground)
            .child(
                self.path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string(),
            )
    }
}

impl DraggedFile {
    fn destination(&self, folder: &std::path::Path) -> Option<PathBuf> {
        let destination = folder.join(self.path.file_name()?);
        if destination == self.path || (self.folder && folder.starts_with(&self.path)) {
            return None;
        }
        Some(destination)
    }
}

impl Workspace {
    pub(super) fn leave_folder_list(&mut self, cx: &mut Context<Self>) {
        if self.ui.folder_files.take().is_some() {
            self.ui.tree_active = None;
            self.ui.last_revealed_file = None;
            self.rebuild_sorted_tree(cx);
        }
    }

    pub(super) fn showing_folder_list(&self) -> bool {
        self.ui.folder_files.is_some() && self.active.is_none()
    }

    fn toggle_folder_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ui.folder_files.is_some() {
            self.leave_folder_list(cx);
            if self.active.is_none()
                && let Some(index) = self
                    .views
                    .main
                    .and_then(|id| self.tabs.iter().position(|t| t.id == id))
                    .or_else(|| (!self.tabs.is_empty()).then_some(0))
            {
                self.focus_primary(index, window, cx);
            }
            return;
        }
        let selected = self
            .ui
            .tree_active
            .clone()
            .or_else(|| self.active.map(|i| self.tabs[i].path.clone()))
            .unwrap_or_default();
        let folder = if self.ui.folders.contains(&selected) {
            selected
        } else {
            selected
                .parent()
                .unwrap_or(std::path::Path::new(""))
                .to_path_buf()
        };
        self.ui.folder_files = Some(Default::default());
        self.select_tree_folder(folder, window, cx);
        self.rebuild_sorted_tree(cx);
    }

    fn select_tree_folder(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.ui.tree_active = Some(folder);
        if self.ui.folder_files.is_some() {
            self.navigation_generation += 1;
            self.pending_navigation = None;
            self.pending_jump = None;
            self.views.secondary_focused = false;
            self.active = None;
            window.focus(&self.ui.workspace_focus, cx);
            self.run_search(cx);
        }
        cx.notify();
    }

    pub(super) fn folder_file_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let folder = self.ui.tree_active.clone().unwrap_or_default();
        let title = if folder.as_os_str().is_empty() {
            "笔记库根目录".to_owned()
        } else {
            folder.display().to_string()
        };
        let count = self
            .ui
            .folder_files
            .as_ref()
            .and_then(|folders| folders.get(&folder))
            .map_or(0, Vec::len);
        let colors = crate::theme::palette(self.ui.prefs.light);
        div()
            .flex()
            .flex_col()
            .size_full()
            .p_4()
            .gap_2()
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(title),
            )
            .when(count == 0, |s| {
                s.child(div().text_color(colors.muted).child("此文件夹中没有文件"))
            })
            .when(count > 0, |s| {
                s.child(
                    uniform_list(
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
                                    let name = path.file_name()?.to_string_lossy().into_owned();
                                    Some(
                                        div()
                                            .id(("folder-file", i))
                                            .debug_selector(move || {
                                                format!("folder-file-{i}").into()
                                            })
                                            .flex()
                                            .items_center()
                                            .px_2()
                                            .h(px(32.))
                                            .rounded_md()
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(colors.hover))
                                            .child(div().truncate().child(name))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.open_tree_file(path.clone(), window, cx)
                                            })),
                                    )
                                })
                                .collect::<Vec<_>>()
                        }),
                    )
                    .flex_1(),
                )
            })
            .into_any_element()
    }

    fn activate_tree_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // An explicit empty path distinguishes the root from no tree selection.
        self.select_tree_folder(PathBuf::new(), window, cx);
        self.tree
            .update(cx, |tree, cx| tree.set_selected_index(None, cx));
    }

    pub(super) fn open_tree_file(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        {
            self.open_note(path, window, cx);
        } else if let Some(vault) = &self.vault {
            match vault.file_path(&path) {
                Ok(path) => self.open_attachment(path, window, cx),
                Err(error) => {
                    self.notifications.publish(error.to_string());
                    cx.notify();
                }
            }
        }
    }

    pub(super) fn open_dropped_file(
        &mut self,
        drag: &DraggedFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if drag.folder
            || drag.generation != self.generation
            || self.ui.tree_name.is_some()
            || self.modal_is_open()
        {
            return;
        }
        if drag
            .path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        {
            self.open_note_target(drag.path.clone(), None, true, window, cx);
        } else {
            self.open_tree_file(drag.path.clone(), window, cx);
        }
    }

    pub(super) fn drop_tree_file(
        &mut self,
        drag: &DraggedFile,
        folder: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if drag.generation != self.generation || self.ui.tree_name.is_some() {
            return;
        }
        let Some(destination) = drag.destination(folder) else {
            return;
        };
        if !drag.folder
            && let Some(id) = self
                .tabs
                .iter()
                .find(|tab| tab.path == drag.path)
                .map(|tab| tab.id)
        {
            self.manage_named_note(
                id,
                false,
                destination.to_string_lossy().to_string(),
                window,
                cx,
            );
        } else {
            self.manage_tree_path(
                drag.path.clone(),
                Some(destination),
                drag.folder,
                window,
                cx,
            );
        }
    }

    fn left_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = crate::theme::palette(self.ui.prefs.light);
        let header = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .h(px(40.))
            .when(cfg!(target_os = "windows"), |bar| {
                bar.window_control_area(gpui::WindowControlArea::Drag)
            })
            .px_2()
            .gap_1()
            // On macOS the enclosing TitleBar already draws this divider.
            .when(!cfg!(target_os = "macos"), |bar| {
                bar.border_b_1().border_color(self.border())
            })
            .child(
                tool("files", "folder-closed", "文件列表")
                    .occlude()
                    .rounded(px(7.))
                    .selected(self.ui.left_mode == 0)
                    .toggled(self.ui.left_mode == 0)
                    .when(self.ui.left_mode == 0, |b| {
                        b.bg(colors.selected).text_color(colors.accent)
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.ui.left_mode = 0;
                        cx.notify();
                    })),
            )
            .child(
                tool("search", "search", "搜索")
                    .occlude()
                    .rounded(px(7.))
                    .selected(self.ui.left_mode == 1)
                    .toggled(self.ui.left_mode == 1)
                    .when(self.ui.left_mode == 1, |b| {
                        b.bg(colors.selected).text_color(colors.accent)
                    })
                    .on_click(cx.listener(|this, _, w, cx| this.focus_search(true, w, cx))),
            )
            .child(
                tool("bookmarks", "bookmark", "书签")
                    .occlude()
                    .rounded(px(7.))
                    .selected(self.ui.left_mode == 2)
                    .toggled(self.ui.left_mode == 2)
                    .when(self.ui.left_mode == 2, |b| {
                        b.bg(colors.selected).text_color(colors.accent)
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.ui.left_mode = 2;
                        cx.notify();
                    })),
            )
            .child(div().flex_1().min_w_0())
            .child(self.sidebar_toggle(false, true, cx));
        self.workspace_header(header, true, false)
    }
    pub(super) fn reveal_current_file(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(path) = self
            .active
            .and_then(|i| self.tabs.get(i))
            .map(|t| t.path.clone())
            .filter(|p| !p.as_os_str().is_empty())
        else {
            return false;
        };
        let mut tree_path: PathBuf = path.components().collect();
        if self.ui.folder_files.is_some() {
            tree_path.pop();
        }
        let id: SharedString = tree_path.to_string_lossy().to_string().into();
        let found = self.tree.update(cx, |tree, cx| {
            if tree_path.as_os_str().is_empty() {
                tree.set_selected_index(None, cx);
                return true;
            }
            tree.reveal_item(&id, ScrollStrategy::Center, cx);
            if let Some(index) = tree.index_of(&id) {
                tree.set_selected_index(Some(index), cx);
                true
            } else {
                false
            }
        });
        if found {
            if self.ui.folder_files.is_some() {
                self.ui.tree_active = Some(tree_path);
            }
            self.ui.last_revealed_file = Some((self.generation, path));
        }
        found
    }
    pub(super) fn left_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        let menu_weak = cx.entity().downgrade();
        let active_path = self
            .active
            .and_then(|i| self.tabs.get(i))
            .map(|tab| tab.path.clone());
        let palette = crate::theme::palette(self.ui.prefs.light);
        let tree_foreground = palette.muted;
        let tree_active = palette.accent;
        let tree_guide = self.border();
        let guide_depths = self.tree.read(cx).depths();
        let guide_scroll = self.tree.read(cx).scroll_handle().clone();
        let editing = self.ui.tree_name.as_ref().map(|edit| edit.row.clone());
        let name_input = self.name.clone();
        let selected_path = self.ui.tree_active.clone().or(active_path);
        let root_bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
        let root_menu_bounds = root_bounds.clone();
        let root_menu_scroll = guide_scroll.clone();
        let root_row_count = guide_depths.len();
        let generation = self.generation;
        let folder_list_mode = self.ui.folder_files.is_some();
        let file_tree = Tree::new(&self.tree, move |i, entry, _, _, _| {
            let path = PathBuf::from(entry.item().id.as_ref());
            let folder = entry.is_folder();
            let show_chevron = folder
                && (!folder_list_mode || entry.item().children.iter().any(TreeItem::is_folder));
            let weak = weak.clone();
            let is_editing = editing.as_ref() == Some(&path);
            let selected = selected_path.as_ref() == Some(&path);
            let label_path = path.clone();
            let label_weak = weak.clone();
            let selector = format!("tree-name-{i}");
            let drop_path = path.clone();
            let drop_weak = weak.clone();
            let external_weak = weak.clone();
            let external_path = path.clone();
            let hover_path = path.clone();
            let drag = DraggedFile {
                path: path.clone(),
                folder,
                generation,
            };
            ListItem::new(i)
                .h(TREE_ROW_HEIGHT)
                .px_1p5()
                .py_0()
                .rounded(px(6.))
                .text_size(px(MIN_UI_FONT_SIZE))
                .text_color(tree_foreground)
                .accessibility_label(entry.item().label.clone())
                .when(!is_editing, |s| {
                    s.on_drag(drag.clone(), |drag, _, _, cx| {
                        cx.stop_propagation();
                        cx.new(|_| drag.clone())
                    })
                })
                .when(folder && !is_editing, |s| {
                    s.drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(tree_guide))
                        .on_drop(move |paths: &ExternalPaths, window, cx| {
                            cx.stop_propagation();
                            let _ = external_weak.update(cx, |this, cx| {
                                this.import_tree_files(
                                    paths.paths().to_vec(),
                                    external_path.clone(),
                                    window,
                                    cx,
                                );
                            });
                        })
                        .drag_over::<DraggedFile>(move |style, drag, _, _| {
                            if drag.generation == generation
                                && drag.destination(&hover_path).is_some()
                            {
                                style.bg(tree_guide)
                            } else {
                                style
                            }
                        })
                        .on_drop(move |drag: &DraggedFile, window, cx| {
                            cx.stop_propagation();
                            let _ = drop_weak.update(cx, |this, cx| {
                                this.drop_tree_file(drag, &drop_path, window, cx);
                            });
                        })
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .min_w_0()
                        .w_full()
                        .pl(px(entry.depth() as f32 * 17.))
                        .child(if show_chevron {
                            icon(if entry.is_expanded() {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            })
                        } else {
                            Icon::default().size(px(ui::ICON_SIZE))
                        })
                        .child(
                            div()
                                .id(("tree-name", i))
                                .debug_selector(move || selector.clone())
                                .flex_1()
                                .min_w_0()
                                .when(selected, |s| {
                                    s.font_weight(FontWeight::MEDIUM).text_color(tree_active)
                                })
                                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                    if !folder || is_editing {
                                        cx.stop_propagation();
                                    }
                                })
                                .when(!is_editing, |s| {
                                    s.on_drag(drag, |drag, _, _, cx| {
                                        cx.stop_propagation();
                                        cx.new(|_| drag.clone())
                                    })
                                })
                                .when(is_editing, |s| {
                                    s.child(
                                        Input::new(&name_input)
                                            .small()
                                            .focus_bordered(false)
                                            .h(px(24.))
                                            .w_full()
                                            .min_w_0()
                                            .px(px(4.))
                                            .rounded(px(4.))
                                            .border_1()
                                            .border_color(tree_active)
                                            .bg(palette.background)
                                            .text_size(px(MIN_UI_FONT_SIZE))
                                            .font_weight(FontWeight::NORMAL)
                                            .text_color(palette.foreground),
                                    )
                                })
                                .when(!is_editing, |s| {
                                    let label = if !folder
                                        && path.extension().is_some_and(|extension| {
                                            extension.eq_ignore_ascii_case("md")
                                        }) {
                                        path.file_stem().unwrap_or_default().to_string_lossy()
                                    } else {
                                        std::borrow::Cow::Borrowed(entry.item().label.as_ref())
                                    };
                                    s.child(div().truncate().child(label.into_owned()))
                                })
                                .on_click(move |_, window, cx| {
                                    if folder && !is_editing {
                                        return;
                                    }
                                    cx.stop_propagation();
                                    if is_editing {
                                        return;
                                    }
                                    let _ = label_weak.update(cx, |this, cx| {
                                        this.tree.update(cx, |tree, cx| {
                                            tree.set_selected_index(Some(i), cx)
                                        });
                                        if selected {
                                            if this.tabs.iter().any(|tab| tab.path == label_path)
                                                || label_path.extension().is_none_or(|ext| {
                                                    !ext.eq_ignore_ascii_case("md")
                                                })
                                            {
                                                this.begin_tree_name(
                                                    NameMode::Rename,
                                                    label_path.clone(),
                                                    window,
                                                    cx,
                                                );
                                            }
                                        } else {
                                            this.ui.tree_active = Some(label_path.clone());
                                            if !folder {
                                                this.open_tree_file(label_path.clone(), window, cx);
                                            }
                                            cx.notify();
                                        }
                                    });
                                }),
                        ),
                )
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    if !is_editing {
                        let _ = weak.update(cx, |this, cx| {
                            if folder {
                                this.select_tree_folder(path.clone(), window, cx);
                            } else {
                                this.ui.tree_active = Some(path.clone());
                                this.open_tree_file(path.clone(), window, cx);
                            }
                            cx.notify();
                        });
                    }
                })
        })
        .selection_highlight(false)
        .context_menu(move |_, entry, mut menu, _, _| {
            use gpui_component::menu::PopupMenuItem;
            if entry.is_folder() {
                let path = entry.item().id.to_string();
                let weak = menu_weak.clone();
                menu = menu.item(PopupMenuItem::new("新建笔记").on_click(move |_, w, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.begin_tree_name(NameMode::New, PathBuf::from(&path), w, cx);
                    });
                }));
                let path = PathBuf::from(entry.item().id.as_ref());
                let weak = menu_weak.clone();
                menu = menu.item(PopupMenuItem::new("新建文件夹").on_click(move |_, w, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.begin_tree_name(NameMode::Folder, path.clone(), w, cx)
                    });
                }));
                let path = PathBuf::from(entry.item().id.as_ref());
                let weak = menu_weak.clone();
                menu = menu.item(
                    PopupMenuItem::new("重命名文件夹").on_click(move |_, w, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.begin_tree_name(NameMode::RenameFolder, path.clone(), w, cx);
                        });
                    }),
                );
                let path = PathBuf::from(entry.item().id.as_ref());
                let weak = menu_weak.clone();
                return menu.item(PopupMenuItem::new("将文件夹移入回收站").on_click(
                    move |_, w, cx| {
                        let _ = weak
                            .update(cx, |this, cx| this.manage_folder(path.clone(), None, w, cx));
                    },
                ));
            }

            let path = PathBuf::from(entry.item().id.as_ref());
            if path
                .extension()
                .is_none_or(|ext| !ext.eq_ignore_ascii_case("md"))
            {
                if pdf_preview::is_pdf(&path) {
                    let path = path.clone();
                    let weak = menu_weak.clone();
                    menu = menu.item(PopupMenuItem::new("识别论文属性").on_click(
                        move |_, window, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.show_background_tasks(window, cx);
                                this.queue_paper(&path, true, cx);
                                cx.notify();
                            });
                        },
                    ));
                }
                for (action, label) in [
                    (0, "使用默认应用打开"),
                    (1, "重命名文件"),
                    (5, "复制文件"),
                    (2, "在文件管理器中显示"),
                    (3, "复制文件路径"),
                    (4, "将文件移入回收站"),
                ] {
                    let path = path.clone();
                    let weak = menu_weak.clone();
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
                        let _ = weak.update(cx, |this, cx| match action {
                            0 => {
                                if let Some(full) =
                                    this.vault.as_ref().and_then(|v| v.file_path(&path).ok())
                                {
                                    cx.open_with_system(&full);
                                }
                            }
                            1 => this.begin_tree_name(NameMode::Rename, path.clone(), w, cx),
                            5 => {
                                if let Some(vault) = &this.vault {
                                    let source = vault.root.join(&path);
                                    let parent = path
                                        .parent()
                                        .unwrap_or(std::path::Path::new(""))
                                        .to_path_buf();
                                    this.import_tree_files(vec![source], parent, w, cx);
                                }
                            }
                            4 => this.manage_tree_path(path.clone(), None, false, w, cx),
                            _ => {
                                if let Some(vault) = &this.vault {
                                    match vault.file_path(&path) {
                                        Ok(full) if action == 2 => cx.reveal_path(&full),
                                        Ok(full) => {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                full.to_string_lossy().to_string(),
                                            ))
                                        }
                                        Err(error) => {
                                            this.notifications.publish(error.to_string());
                                            cx.notify();
                                        }
                                    }
                                }
                            }
                        });
                    }));
                }
                return menu;
            }

            for &(id, label, _) in [8, 42, 15, 27, 11, 18, 19, 10]
                .iter()
                .filter_map(|id| command(*id))
            {
                let path = PathBuf::from(entry.item().id.as_ref());
                let weak = menu_weak.clone();
                menu = menu.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.ui.pending_command = Some((path.clone(), id));
                        this.open_note(path.clone(), w, cx);
                    });
                }));
            }
            menu
        });
        let colors = crate::theme::palette(self.ui.prefs.light);
        div()
            .id("workspace-left-panel")
            .debug_selector(|| "workspace-left-panel".into())
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .bg(self.side())
            .child(self.left_header(cx))
            .when(self.ui.left_mode == 0, |s| {
                s.on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                    cx.stop_propagation();
                    this.import_tree_files(paths.paths().to_vec(), PathBuf::new(), window, cx);
                }))
                .child(
                    div()
                        .flex()
                        .h(px(38.))
                        .items_center()
                        .px_2()
                        .gap_1()
                        .child(
                            tool("new-file", "square-pen", "新建笔记")
                                .on_click(cx.listener(|this, _, w, cx| this.focus_new(w, cx))),
                        )
                        .child(tool("new-folder", "folder-plus", "新建文件夹").on_click(
                            cx.listener(|this, _, w, cx| this.prompt_name(NameMode::Folder, w, cx)),
                        ))
                        .child({
                            let weak = cx.entity().downgrade();
                            let selected = (self.ui.prefs.sort_by, self.ui.prefs.sort_descending);
                            tool("sort", "arrow-up-down", "更改排序方式").dropdown_menu(
                                move |mut menu, _, _| {
                                    for (label, by, descending) in [
                                        ("文件名：A → Z", SortBy::Name, false),
                                        ("文件名：Z → A", SortBy::Name, true),
                                        ("修改时间：从新到旧", SortBy::Modified, true),
                                        ("修改时间：从旧到新", SortBy::Modified, false),
                                        ("创建时间：从新到旧", SortBy::Created, true),
                                        ("创建时间：从旧到新", SortBy::Created, false),
                                    ] {
                                        let weak = weak.clone();
                                        menu = menu.item(
                                            PopupMenuItem::new(label)
                                                .checked(selected == (by, descending))
                                                .on_click(move |_, _, cx| {
                                                    let _ = weak.update(cx, |this, cx| {
                                                        this.ui.prefs.sort_by = by;
                                                        this.ui.prefs.sort_descending = descending;
                                                        this.rebuild_sorted_tree(cx);
                                                        this.persist_workspace(cx);
                                                    });
                                                }),
                                        );
                                    }
                                    menu
                                },
                            )
                        })
                        .child(
                            tool("reveal", "locate", "自动显示当前文件")
                                .rounded(px(7.))
                                .when(self.ui.prefs.auto_reveal_file, |s| {
                                    s.bg(colors.selected).text_color(colors.accent)
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui.prefs.auto_reveal_file =
                                        !this.ui.prefs.auto_reveal_file;
                                    this.ui.last_revealed_file = None;
                                    if this.ui.prefs.auto_reveal_file {
                                        this.reveal_current_file(cx);
                                    }
                                    this.persist_workspace(cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            tool("collapse", "fold-vertical", "折叠所有文件夹").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.ui.prefs.expanded_folders.clear();
                                    this.rebuild_sorted_tree(cx);
                                }),
                            ),
                        )
                        .child(
                            tool("folder-list", "list", "切换文件列表扩展模式")
                                .debug_selector(|| "folder-list-toggle".into())
                                .selected(self.ui.folder_files.is_some())
                                .rounded(px(7.))
                                .when(self.ui.folder_files.is_some(), |s| {
                                    s.bg(colors.selected).text_color(colors.accent)
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_folder_list(window, cx)
                                })),
                        ),
                )
                .when(self.ui.folder_files.is_some(), |s| {
                    s.child(
                        Button::new("folder-list-root")
                            .ghost()
                            .label("笔记库根目录")
                            .selected(
                                self.ui
                                    .tree_active
                                    .as_ref()
                                    .is_none_or(|p| p.as_os_str().is_empty()),
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.activate_tree_root(window, cx)
                            })),
                    )
                })
                .child(
                    div()
                        .id("tree-root-drop")
                        .debug_selector(|| "tree-root-drop".into())
                        .on_click(
                            cx.listener(|this, _, window, cx| this.activate_tree_root(window, cx)),
                        )
                        .flex_1()
                        .min_h_0()
                        .px_3()
                        .on_drop(cx.listener(|this, drag: &DraggedFile, window, cx| {
                            cx.stop_propagation();
                            this.drop_tree_file(drag, std::path::Path::new(""), window, cx);
                        }))
                        .relative()
                        .child(
                            canvas(move |bounds, _, _| root_bounds.set(bounds), |_, _, _, _| {})
                                .absolute()
                                .inset_0(),
                        )
                        .child(div().absolute().inset_0().context_menu({
                            let weak = cx.entity().downgrade();
                            move |mut menu, window, cx| {
                                // Context menus build after mouse dispatch, so row handlers
                                // cannot stop a background menu through event propagation.
                                // Exclude visible rows, accounting for the live scroll offset.
                                let bounds = root_menu_bounds.get();
                                let position = window.mouse_position();
                                let offset = root_menu_scroll.0.borrow().base_handle.offset().y;
                                if position.x >= bounds.left() + px(12.)
                                    && position.x < bounds.right() - px(12.)
                                    && position.y
                                        < bounds.top()
                                            + offset
                                            + TREE_ROW_HEIGHT * root_row_count as f32
                                {
                                    return menu;
                                }
                                let _ =
                                    weak.update(cx, |this, cx| this.activate_tree_root(window, cx));
                                for (label, mode) in [
                                    ("新建笔记", NameMode::New),
                                    ("新建文件夹", NameMode::Folder),
                                ] {
                                    let weak = weak.clone();
                                    menu = menu.item(PopupMenuItem::new(label).on_click(
                                        move |_, window, cx| {
                                            let _ = weak.update(cx, |this, cx| {
                                                this.begin_tree_name(
                                                    mode,
                                                    PathBuf::new(),
                                                    window,
                                                    cx,
                                                );
                                            });
                                        },
                                    ));
                                }
                                menu
                            }
                        }))
                        .child(
                            // Guides are positioned in this box, not the padded one.
                            // An absolute child of the padded div aligns to the padding
                            // edge, 12px left of the rows.
                            div()
                                .size_full()
                                .relative()
                                .child(file_tree)
                                .child(file_tree_guides(guide_depths, guide_scroll, tree_guide)),
                        ),
                )
            })
            .when(self.ui.left_mode == 1, |s| {
                s.child(self.saved_search_controls(cx))
                    .when(!self.ui.quick_open, |s| {
                        s.child(
                            div().p_3().flex().gap_1().items_center().child(
                                div().flex_1().min_w_0().child(
                                    Input::new(&self.search)
                                        .prefix(icon("search"))
                                        .cleanable(true)
                                        .suffix(
                                            Button::new("search-case-sensitive")
                                                .ghost()
                                                .compact()
                                                .label("Aa")
                                                .accessibility_label("区分大小写")
                                                .tooltip("区分大小写")
                                                .toggled(self.ui.prefs.search_case_sensitive)
                                                .selected(self.ui.prefs.search_case_sensitive)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ui.prefs.search_case_sensitive =
                                                        !this.ui.prefs.search_case_sensitive;
                                                    this.run_search(cx);
                                                    this.persist_workspace(cx);
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                            ),
                        )
                    })
                    .child(
                        div()
                            .px_3()
                            .text_size(px(MIN_UI_FONT_SIZE))
                            .text_color(crate::theme::palette(self.ui.prefs.light).muted)
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().flex_1().min_w_0().truncate().child(if self.fulltext {
                                let notes = self
                                    .search_results
                                    .iter()
                                    .map(|hit| &hit.path)
                                    .collect::<std::collections::HashSet<_>>()
                                    .len();
                                let prefix = if self.ui.search_has_more {
                                    "已显示 "
                                } else {
                                    ""
                                };
                                format!(
                                    "{prefix}{notes} 篇笔记 · {} 条匹配",
                                    self.search_results.len()
                                )
                            } else {
                                format!("{} 项结果", self.search_results.len())
                            }))
                            .child(self.search_sort_button(cx))
                            .child(
                                tool("search-collapse", "fold-vertical", "展开或折叠全部搜索结果")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let paths: std::collections::BTreeSet<_> = this
                                            .search_results
                                            .iter()
                                            .map(|hit| hit.path.clone())
                                            .collect();
                                        if paths.is_subset(&this.ui.search_collapsed) {
                                            this.ui.search_collapsed.clear();
                                        } else {
                                            this.ui.search_collapsed = paths;
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(!self.ui.search_error.is_empty(), |s| {
                        s.child(
                            div()
                                .px_3()
                                .py_2()
                                .text_size(px(MIN_UI_FONT_SIZE))
                                .line_height(relative(1.4))
                                .whitespace_normal()
                                .text_color(crate::theme::palette(self.ui.prefs.light).danger)
                                .child(self.ui.search_error.clone()),
                        )
                    })
                    .child(self.search_list(false, cx))
            })
            .when(self.ui.left_mode == 2, |s| s.child(self.bookmark_panel(cx)))
            .into_any_element()
    }
    pub(super) fn rebuild_sorted_tree(&mut self, cx: &mut Context<Self>) {
        let creating = self
            .ui
            .tree_name
            .as_ref()
            .filter(|edit| edit.creating)
            .map(|edit| &edit.row);
        let paths = self
            .tree_files
            .iter()
            .chain(&self.ui.folders)
            .chain(creating);
        let mut items = make_tree(paths.map(PathBuf::as_path));
        fn apply(
            items: Vec<TreeItem>,
            folders: &std::collections::HashSet<&std::path::Path>,
            expanded: &std::collections::HashSet<&std::path::Path>,
            index: &Index,
            by: SortBy,
            descending: bool,
        ) -> Vec<TreeItem> {
            // Consume each node instead of cloning all its descendants once
            // per ancestor. Membership checks must not scan every folder for
            // every row on the UI thread.
            let mut items: Vec<_> = items
                .into_iter()
                .map(|mut item| {
                    let path = std::path::Path::new(item.id.as_ref());
                    let folder = item.is_folder() || folders.contains(path);
                    let open = expanded.contains(path);
                    let times = if by == SortBy::Name || folder {
                        Default::default()
                    } else {
                        index.notes.get(path).map(|n| n.times).unwrap_or_default()
                    };
                    item.children = apply(item.children, folders, expanded, index, by, descending);
                    (item.folder(folder).expanded(open), times)
                })
                .collect();
            items.sort_by(|(a, a_times), (b, b_times)| {
                inkstone_core::file_order::compare(
                    (&a.label, a.is_folder(), *a_times),
                    (&b.label, b.is_folder(), *b_times),
                    by,
                    descending,
                )
            });
            items.into_iter().map(|(item, _)| item).collect()
        }
        if let Some(edit) = &self.ui.tree_name
            && edit.creating
        {
            fn mark(items: &mut [TreeItem], row: &std::path::Path, folder: bool) {
                for item in items {
                    if std::path::Path::new(item.id.as_ref()) == row {
                        *item = item.clone().folder(folder);
                        item.label = if folder {
                            "未命名文件夹"
                        } else {
                            "未命名"
                        }
                        .into();
                    }
                    mark(&mut item.children, row, folder);
                }
            }
            mark(&mut items, &edit.row, edit.folder);
        }
        let folders = self.ui.folders.iter().map(PathBuf::as_path).collect();
        let expanded = self
            .ui
            .prefs
            .expanded_folders
            .iter()
            .map(PathBuf::as_path)
            .collect();
        let mut items = apply(
            items,
            &folders,
            &expanded,
            &self.index,
            self.ui.prefs.sort_by,
            self.ui.prefs.sort_descending,
        );
        if let Some(files) = &mut self.ui.folder_files {
            fn collect_files(
                items: &mut Vec<TreeItem>,
                parent: &std::path::Path,
                files: &mut std::collections::HashMap<PathBuf, Vec<PathBuf>>,
                editing: Option<&PathBuf>,
            ) {
                let mut children = Vec::new();
                items.retain_mut(|item| {
                    let path = PathBuf::from(item.id.as_ref());
                    if item.is_folder() {
                        collect_files(&mut item.children, &path, files, editing);
                        true
                    } else if Some(&path) == editing {
                        true
                    } else {
                        children.push(path);
                        false
                    }
                });
                files.insert(parent.to_owned(), children);
            }
            files.clear();
            collect_files(&mut items, std::path::Path::new(""), files, creating);
            if self
                .ui
                .tree_active
                .as_ref()
                .is_some_and(|path| !files.contains_key(path))
            {
                self.ui.tree_active = Some(PathBuf::new());
            }
        }
        self.tree.update(cx, |tree, cx| {
            let selected = tree.selected_item().cloned();
            tree.set_items(items, cx);
            tree.set_selected_item(selected.as_ref(), cx);
        });
        cx.notify();
    }
    pub(super) fn open_selected_result(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let hit = self
            .visible_search_hits(self.ui.quick_open, cx)
            .get(self.ui.selected)
            .map(|h| (h.path.clone(), h.offset));
        if let Some((path, offset)) = hit {
            self.pending_jump = Some((path.clone(), JumpTarget::Offset(offset)));
            self.open_note(path, w, cx);
            self.apply_jump(w, cx);
        }
    }
    fn showing_default_quick_results(&self, cx: &App) -> bool {
        self.search.read(cx).value().trim().is_empty()
    }
    pub(super) fn quick_result_count(&self, cx: &App) -> usize {
        if self.showing_default_quick_results(cx) {
            self.files.len().min(DEFAULT_QUICK_RESULTS)
        } else {
            self.search_results.len()
        }
    }
    pub(super) fn visible_search_hits(
        &self,
        modal: bool,
        cx: &Context<Self>,
    ) -> std::borrow::Cow<'_, [SearchHit]> {
        if modal && self.showing_default_quick_results(cx) {
            std::borrow::Cow::Owned(
                self.files
                    .iter()
                    .take(DEFAULT_QUICK_RESULTS)
                    .map(|p| SearchHit {
                        path: p.clone(),
                        display_name: None,
                        offset: 0,
                        match_end: 0,
                        line: 1,
                        excerpt: String::new(),
                        highlights: vec![],
                        title_highlights: vec![],
                    })
                    .collect(),
            )
        } else {
            std::borrow::Cow::Borrowed(&self.search_results)
        }
    }
    pub(super) fn search_list(&self, modal: bool, cx: &mut Context<Self>) -> AnyElement {
        if !modal && self.fulltext {
            return self.grouped_search_results(cx);
        }
        let colors = crate::theme::palette(self.ui.prefs.light);
        let hits = self.visible_search_hits(modal, cx);
        let empty = hits.is_empty();
        div()
            .id(if modal {
                "quick-results"
            } else {
                "search-results"
            })
            .when(modal, |s| s.track_scroll(&self.ui.modal_scroll))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_2()
            .when(empty && self.ui.search_loading, |s| {
                s.child(div().p_2().text_color(colors.muted).child("正在搜索…"))
            })
            .when(
                empty && !self.ui.search_loading && !self.search.read(cx).is_composing(),
                |s| {
                    s.child(self.empty_state(
                        "search",
                        "未找到笔记",
                        "试试其他关键词，或创建一篇新笔记。",
                    ))
                },
            )
            .children(hits.iter().enumerate().map(|(i, hit)| {
                let path = hit.path.clone();
                let offset = hit.offset;
                div()
                    .id(("result", i))
                    .when(modal && self.ui.selected == i, |s| {
                        s.bg(colors.selected).font_weight(FontWeight::MEDIUM)
                    })
                    .p_2()
                    .when(modal, |s| s.py(px(6.)).px_3().h(px(38.)).overflow_hidden())
                    .rounded(px(4.))
                    .cursor_pointer()
                    .when(!modal || self.ui.selected != i, |row| {
                        row.hover(|s| s.bg(colors.hover))
                    })
                    .child(div().text_size(px(14.)).truncate().child(
                        hit.display_name.clone().unwrap_or_else(|| {
                            if modal {
                                return path
                                    .with_extension("")
                                    .to_string_lossy()
                                    .replace(std::path::MAIN_SEPARATOR, "/");
                            }
                            path.file_stem()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .to_string()
                        }),
                    ))
                    .when(!modal, |s| {
                        s.child(
                            div()
                                .text_size(px(MIN_UI_FONT_SIZE))
                                .text_color(colors.muted)
                                .truncate()
                                .child(if hit.excerpt.is_empty() {
                                    path.to_string_lossy().to_string()
                                } else {
                                    format!("{}: {}", hit.line, hit.excerpt)
                                }),
                        )
                    })
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.pending_jump = Some((path.clone(), JumpTarget::Offset(offset)));
                        this.open_note(path.clone(), w, cx);
                        this.apply_jump(w, cx);
                    }))
            }))
            .into_any_element()
    }

    fn search_sort_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = (
            self.ui.prefs.search_sort_by,
            self.ui.prefs.search_descending,
        );
        let weak = cx.entity().downgrade();
        tool("search-sort", "arrow-up-down", "搜索结果排序")
            .dropdown_menu(move |mut menu, _, _| {
                for (by, descending, label) in [
                    (SortBy::Name, false, "文件名（升序）"),
                    (SortBy::Name, true, "文件名（降序）"),
                    (SortBy::Modified, true, "修改时间（从新到旧）"),
                    (SortBy::Modified, false, "修改时间（从旧到新）"),
                    (SortBy::Created, true, "创建时间（从新到旧）"),
                    (SortBy::Created, false, "创建时间（从旧到新）"),
                ] {
                    let weak = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(current == (by, descending))
                            .on_click(move |_, _, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    this.ui.prefs.search_sort_by = by;
                                    this.ui.prefs.search_descending = descending;
                                    this.ui.search_group_scroll.set_offset(Point::default());
                                    this.run_search(cx);
                                    this.persist_workspace(cx);
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            })
            .into_any_element()
    }
    fn grouped_search_results(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut groups: Vec<(PathBuf, Vec<&SearchHit>)> = vec![];
        let mut positions = std::collections::HashMap::new();
        for hit in &self.search_results {
            let position = *positions.entry(&hit.path).or_insert_with(|| {
                groups.push((hit.path.clone(), vec![]));
                groups.len() - 1
            });
            groups[position].1.push(hit);
        }
        let paths: Vec<_> = groups
            .iter()
            .map(|(path, _)| {
                path.to_string_lossy()
                    .replace(std::path::MAIN_SEPARATOR, "/")
            })
            .collect();
        let mut suffix_counts = std::collections::HashMap::new();
        for path in &paths {
            for suffix in path_suffixes(path) {
                *suffix_counts.entry(suffix).or_insert(0usize) += 1;
            }
        }
        div()
            .id("grouped-search-results")
            .track_scroll(&self.ui.search_group_scroll)
            .on_scroll_wheel(cx.listener(|_, _, w, cx| {
                cx.defer_in(w, |this, _, cx| {
                    let scroll = &this.ui.search_group_scroll;
                    if scroll.max_offset().y + scroll.offset().y <= px(120.) {
                        this.load_more_search(cx);
                    }
                });
            }))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_2()
            .when(
                groups.is_empty()
                    && !self.ui.search_loading
                    && self.ui.search_error.is_empty()
                    && !self.search.read(cx).value().trim().is_empty(),
                |s| {
                    s.child(
                        div()
                            .p_2()
                            .text_size(px(MIN_UI_FONT_SIZE))
                            .text_color(crate::theme::palette(self.ui.prefs.light).muted)
                            .child("未找到匹配结果"),
                    )
                },
            )
            .children(groups.into_iter().enumerate().map(|(i, (path, hits))| {
                let collapsed = self.ui.search_collapsed.contains(&path);
                let fold_path = path.clone();
                let open_path = path.clone();
                let offset = hits[0].offset;
                let full_path = &paths[i];
                let title = full_path.rsplit('/').next().unwrap_or(full_path);
                let name_start = full_path.len() - title.len();
                let ranges = &hits[0].title_highlights;
                let directory_match = ranges.iter().any(|r| r.start < name_start);
                let parent = search_parent_label(full_path, &suffix_counts, directory_match);
                let dirty = self
                    .tabs
                    .iter()
                    .any(|t| t.path == path && t.save.persistence.is_dirty());
                let highlighted = |label: &str, start: usize| {
                    StyledText::new(label.to_owned()).with_highlights(ranges.iter().filter_map(
                        |r| {
                            let left = r.start.max(start);
                            let right = r.end.min(start + label.len());
                            (left < right).then(|| {
                                (
                                    left - start..right - start,
                                    HighlightStyle {
                                        background_color: Some(
                                            crate::theme::palette(self.ui.prefs.light)
                                                .highlight
                                                .into(),
                                        ),
                                        font_weight: Some(FontWeight::SEMIBOLD),
                                        ..Default::default()
                                    },
                                )
                            })
                        },
                    ))
                };
                div()
                    .id(("search-group", i))
                    .mb_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .min_h(px(32.))
                            .child(
                                Button::new(("search-group-fold", i))
                                    .ghost()
                                    .compact()
                                    .w(px(20.))
                                    .label(if collapsed { "›" } else { "⌄" })
                                    .accessibility_label(format!("展开或折叠 {}", path.display()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.ui.search_collapsed.remove(&fold_path) {
                                            this.ui.search_collapsed.insert(fold_path.clone());
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(("search-group-file", i))
                                    .ghost()
                                    .compact()
                                    .flex_1()
                                    .text_size(px(MIN_UI_FONT_SIZE))
                                    .min_w_0()
                                    .justify_start()
                                    .overflow_hidden()
                                    .h_auto()
                                    .tooltip(full_path.clone())
                                    .accessibility_label(format!("打开 {full_path}"))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .truncate()
                                                    .child(highlighted(title, name_start))
                                                    .when(dirty, |row| row.child(" · 未保存")),
                                            )
                                            .when_some(parent, |col, folder| {
                                                let parent_start =
                                                    full_path[..name_start].rfind(folder);
                                                col.child(
                                                    div()
                                                        .truncate()
                                                        .text_size(px(12.))
                                                        .text_color(
                                                            crate::theme::palette(
                                                                self.ui.prefs.light,
                                                            )
                                                            .muted,
                                                        )
                                                        .child(if let Some(start) = parent_start {
                                                            highlighted(folder, start)
                                                        } else {
                                                            StyledText::new(folder.to_owned())
                                                        }),
                                                )
                                            }),
                                    )
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.pending_jump =
                                            Some((open_path.clone(), JumpTarget::Offset(offset)));
                                        this.open_note(open_path.clone(), w, cx);
                                        this.apply_jump(w, cx);
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(px(MIN_UI_FONT_SIZE))
                                    .text_color(crate::theme::palette(self.ui.prefs.light).muted)
                                    .child(hits.len().to_string()),
                            ),
                    )
                    .children(hits.into_iter().filter(|_| !collapsed).enumerate().map(
                        |(j, hit)| {
                            let path = path.clone();
                            let offset = hit.offset;
                            div()
                                .id(("search-line", j))
                                .px_3()
                                .py_2()
                                .border_1()
                                .when(j > 0, |s| s.border_t_0())
                                .border_color(self.border())
                                .when(j == 0, |s| s.rounded_t(px(4.)))
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(crate::theme::palette(self.ui.prefs.light).selected)
                                })
                                .child(
                                    div()
                                        .text_size(px(MIN_UI_FONT_SIZE))
                                        .line_height(relative(1.3))
                                        .whitespace_normal()
                                        .child(
                                            StyledText::new(hit.excerpt.trim_end().to_string())
                                                .with_highlights(
                                                    hit.highlights.iter().cloned().filter_map(
                                                        |mut range| {
                                                            range.end = range
                                                                .end
                                                                .min(hit.excerpt.trim_end().len());
                                                            if range.start >= range.end {
                                                                return None;
                                                            }
                                                            Some((
                                                                range,
                                                                HighlightStyle {
                                                                    background_color: Some(
                                                                        crate::theme::palette(
                                                                            self.ui.prefs.light,
                                                                        )
                                                                        .highlight
                                                                        .into(),
                                                                    ),
                                                                    font_weight: Some(
                                                                        FontWeight::SEMIBOLD,
                                                                    ),
                                                                    ..Default::default()
                                                                },
                                                            ))
                                                        },
                                                    ),
                                                ),
                                        ),
                                )
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.pending_jump =
                                        Some((path.clone(), JumpTarget::Offset(offset)));
                                    this.open_note(path.clone(), w, cx);
                                    this.apply_jump(w, cx);
                                }))
                        },
                    ))
            }))
            .when(
                self.ui.search_loading && self.search_results.is_empty(),
                |s| {
                    s.child(
                        div()
                            .p_2()
                            .text_size(px(MIN_UI_FONT_SIZE))
                            .child("正在搜索…"),
                    )
                },
            )
            .when(self.ui.search_has_more, |s| {
                s.child(
                    Button::new("search-load-more")
                        .ghost()
                        .w_full()
                        .label(if self.ui.search_loading {
                            "正在载入…"
                        } else {
                            "显示更多结果"
                        })
                        .disabled(self.ui.search_loading)
                        .on_click(cx.listener(|this, _, _, cx| this.load_more_search(cx))),
                )
            })
            .into_any_element()
    }
}

/// Row height of a file-tree entry. Guide lines use the same pitch so a column
/// stays one stroke instead of a stack of row-sized segments.
const TREE_ROW_HEIGHT: Pixels = px(27.);
/// Horizontal step between nested guide columns, matching the row indent.
const TREE_INDENT: Pixels = px(17.);
/// Guide x within a row: `px_1` (4px) plus the center of the 16px chevron.
const TREE_GUIDE_X: Pixels = px(12.);

/// One continuous indent guide: `depth` is the ancestor column, and the line
/// covers rows `start..end`.
struct TreeGuide {
    depth: usize,
    start: usize,
    end: usize,
}

/// Merge per-row indent marks into column runs.
///
/// A row used to paint its own segment, and that segment only covered the
/// text line, so every row boundary left a gap. A run is every consecutive
/// span where `depth` stays strictly above the column.
fn path_suffixes(path: &str) -> impl Iterator<Item = &str> {
    std::iter::once(path).chain(path.match_indices('/').map(|(i, _)| &path[i + 1..]))
}

fn search_parent_label<'a>(
    path: &'a str,
    counts: &std::collections::HashMap<&str, usize>,
    directory_match: bool,
) -> Option<&'a str> {
    let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
    if directory_match {
        return Some(parent);
    }
    if counts[name] == 1 {
        return None;
    }
    if parent.is_empty() {
        return Some("库根目录");
    }
    // Count suffixes including the filename so only its namesakes affect the label.
    path_suffixes(path)
        .take_while(|suffix| counts[suffix] == 1)
        .last()
        .and_then(|suffix| suffix.rsplit_once('/').map(|(folder, _)| folder))
        .or(Some(parent))
}

fn tree_guides(depths: &[usize]) -> Vec<TreeGuide> {
    let mut guides = Vec::new();
    // Start row of the open run in each ancestor column, nearest last.
    let mut open: Vec<Option<usize>> = Vec::new();
    for (ix, &depth) in depths.iter().enumerate() {
        while open.len() > depth {
            if let Some(start) = open.pop().flatten() {
                guides.push(TreeGuide {
                    depth: open.len(),
                    start,
                    end: ix,
                });
            }
        }
        while open.len() < depth {
            open.push(None);
        }
        for slot in &mut open {
            if slot.is_none() {
                *slot = Some(ix);
            }
        }
    }
    let len = depths.len();
    while let Some(start) = open.pop().flatten() {
        guides.push(TreeGuide {
            depth: open.len(),
            start,
            end: len,
        });
    }
    guides
}

/// Only inspect rows intersecting the viewport. Runs may start above or end
/// below it; the content mask clips those partial rows just as for full runs.
fn visible_tree_guides(depths: &[usize], offset: Pixels, height: Pixels) -> Vec<TreeGuide> {
    let row_height = f32::from(TREE_ROW_HEIGHT);
    let start = ((-f32::from(offset) / row_height).floor().max(0.) as usize).min(depths.len());
    let end = (((f32::from(height) - f32::from(offset)) / row_height)
        .ceil()
        .max(0.) as usize)
        .min(depths.len())
        .max(start);
    tree_guides(&depths[start..end])
        .into_iter()
        .map(|mut guide| {
            guide.start += start;
            guide.end += start;
            guide
        })
        .collect()
}

/// Indent guides for the file tree, one stroke per column.
///
/// Painted after the rows so a line is not cut by the next row, and clipped
/// to the viewport. Disclosure icons sit in a column the line does not cross.
fn file_tree_guides(
    depths: Vec<usize>,
    scroll: gpui::UniformListScrollHandle,
    color: Rgba,
) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            // Read during paint, after the list has clamped this frame's offset.
            // A value captured at render time is one frame behind the scroll.
            let offset_y = scroll.0.borrow().base_handle.offset().y;
            let guides = visible_tree_guides(&depths, offset_y, bounds.size.height);
            if guides.is_empty() {
                return;
            }
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                for guide in guides {
                    let x = bounds.left() + TREE_GUIDE_X + TREE_INDENT * guide.depth as f32;
                    let top = bounds.top() + offset_y + TREE_ROW_HEIGHT * guide.start as f32;
                    let height = TREE_ROW_HEIGHT * (guide.end - guide.start) as f32;
                    window.paint_quad(fill(
                        Bounds::from_corners(point(x, top), point(x + px(1.), top + height)),
                        color,
                    ));
                }
            });
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

#[cfg(test)]
mod tree_guide_tests {
    use super::{
        TREE_ROW_HEIGHT, path_suffixes, search_parent_label, tree_guides, visible_tree_guides,
    };
    use gpui::px;

    #[test]
    fn grouped_results_disambiguate_names_and_keep_matching_directory_context() {
        let paths = [
            "周记.md",
            "工作/五月/周记.md",
            "生活/五月/周记.md",
            "生活/六月/周记.md",
            "生活/六月/清单.md",
        ];
        let mut counts = std::collections::HashMap::new();
        for path in paths {
            for suffix in path_suffixes(path) {
                *counts.entry(suffix).or_default() += 1;
            }
        }
        for (path, label) in paths.into_iter().zip([
            Some("库根目录"),
            Some("工作/五月"),
            Some("生活/五月"),
            Some("六月"),
            None,
        ]) {
            assert_eq!(search_parent_label(path, &counts, false), label);
        }
        assert_eq!(
            search_parent_label(paths[4], &counts, true),
            Some("生活/六月")
        );
    }

    #[test]
    fn tree_guides_join_a_column_and_stop_at_the_next_sibling() {
        // Two expanded folders, the first with a nested child, then a file.
        let depths = [0, 1, 2, 2, 1, 0, 1, 0];
        let guides: Vec<_> = tree_guides(&depths)
            .into_iter()
            .map(|guide| (guide.depth, guide.start, guide.end))
            .collect();
        assert_eq!(guides, vec![(1, 2, 4), (0, 1, 5), (0, 6, 7)]);
    }

    #[test]
    fn visible_guides_match_full_tree_clipping_at_partial_rows_and_edges() {
        let depths = [0, 1, 2, 3, 2, 1, 0, 1, 2, 1, 0];
        let row = f32::from(TREE_ROW_HEIGHT);
        for offset in [30., 0., -0.5, -27., -43., -180., -290., -400.] {
            for height in [0., 1., 27., 55., 300., 600.] {
                let clipped = |guides: Vec<super::TreeGuide>| {
                    let mut segments: Vec<_> = guides
                        .into_iter()
                        .filter_map(|guide| {
                            let top = (offset + row * guide.start as f32).max(0.);
                            let bottom = (offset + row * guide.end as f32).min(height);
                            (top < bottom).then_some((guide.depth, top, bottom))
                        })
                        .collect();
                    segments.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
                    segments
                };
                assert_eq!(
                    clipped(visible_tree_guides(&depths, px(offset), px(height))),
                    clipped(tree_guides(&depths)),
                    "offset={offset}, height={height}"
                );
            }
        }
        assert!(visible_tree_guides(&[], px(0.), px(100.)).is_empty());
    }
}
