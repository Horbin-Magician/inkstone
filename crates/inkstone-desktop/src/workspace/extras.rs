use super::*;

#[derive(Clone, Copy, PartialEq)]
enum PropertyEdit {
    Autosave,
    Finish,
    Delete,
}

pub(super) enum PropertyTarget {
    Tab(usize),
    FolderFile {
        path: PathBuf,
        generation: u64,
        attachment: Option<attachment_properties::AttachmentProperties>,
    },
}

// macOS clipboard images may be TIFF, which our Markdown attachment renderer
// does not recognize. Convert the payload, not just its filename, before saving.
pub(super) fn normalize_clipboard_image(
    name: String,
    bytes: Vec<u8>,
) -> std::io::Result<(String, Vec<u8>)> {
    let is_tiff = std::path::Path::new(&name)
        .extension()
        .is_some_and(|extension| {
            matches!(
                extension.to_string_lossy().to_ascii_lowercase().as_str(),
                "tif" | "tiff"
            )
        })
        || image::guess_format(&bytes).ok() == Some(image::ImageFormat::Tiff);
    if !is_tiff {
        return Ok((name, bytes));
    }
    let decoded = image::load_from_memory_with_format(&bytes, image::ImageFormat::Tiff)
        .map_err(std::io::Error::other)?;
    let mut png = std::io::Cursor::new(Vec::new());
    decoded
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(std::io::Error::other)?;
    let name = std::path::Path::new(&name)
        .with_extension("png")
        .to_string_lossy()
        .into_owned();
    Ok((name, png.into_inner()))
}

impl Workspace {
    pub(super) fn duplicate_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.current_pane().is_none() {
            return;
        }
        if self.file_writes.operation_active() {
            return;
        }
        self.sync_from_split(window, cx);
        let Some(tab) = self.active.and_then(|i| self.tabs.get(i)) else {
            return;
        };
        if self.has_pending_input(tab.id, window, cx) {
            self.notifications
                .publish("请完成输入法组词后复制笔记。".into());
            cx.notify();
            return;
        }
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let source = tab.path.clone();
        if source.as_os_str().is_empty() {
            return;
        }
        let text = tab.pane.read(cx).editor.read(cx).value().to_string();
        let reserved = self.tabs.iter().map(|t| t.path.clone()).collect::<Vec<_>>();
        let generation = self.generation;
        let write_ticket = self.file_writes.begin();
        let task = cx.background_executor().spawn(async move {
            vault
                .duplicate_note(&source, &text, &reserved)
                .map(|(path, receipt)| {
                    let revision = vault.file_revision(&path).ok();
                    (path, receipt, revision)
                })
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.file_writes.finish(write_ticket);
                if this.generation != generation {
                    return;
                }
                match result {
                    Ok((path, receipt, revision)) => {
                        this.file_history.created(&path, false, revision);
                        this.notifications
                            .publish(format!("已创建副本：{}", path.display()));
                        this.note_indexed_change(path.clone(), receipt.text.clone(), window, cx);
                        this.add_tab(path, Some(receipt.text), false, window, cx);
                    }
                    Err(error) => this.notifications.publish(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn sync_reference_contexts(&mut self, cx: &mut Context<Self>) {
        let root = self
            .vault
            .as_ref()
            .map(|v| v.root.clone())
            .unwrap_or_default();
        for tab in &self.tabs {
            tab.pane.update(cx, |p, cx| {
                p.set_reference_context(tab.path.clone(), root.clone(), self.index.clone(), cx);
                p.set_heading_numbering(self.ui.prefs.numbered_notes.contains(&tab.path), cx);
            });
        }
        if let Some(split) = &self.views.split
            && let Some(tab) = self.tabs.iter().find(|t| t.id == split.source)
        {
            split.pane.update(cx, |p, cx| {
                p.set_reference_context(tab.path.clone(), root, self.index.clone(), cx);
                p.set_heading_numbering(self.ui.prefs.numbered_notes.contains(&tab.path), cx);
            });
        }
    }
    pub(super) fn follow_reference(
        &mut self,
        reference: inkstone_core::rendering::Reference,
        new_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if reference.wiki {
            let note_exists = matches!(
                self.index.resolve(&reference.from, &reference.target),
                Resolution::Found(_)
            );
            if !note_exists
                && let Some(vault) = &self.vault
                && let Some(path) =
                    inkstone_core::rendering::asset_path(&vault.root, &reference, &self.index.files)
            {
                self.open_attachment(path, window, cx);
                return;
            }
            if !note_exists && inkstone_core::rendering::attachment_target(&reference.target) {
                self.notifications
                    .publish(format!("附件不存在：{}", reference.target));
                cx.notify();
                return;
            }
            self.follow_link(reference.from, reference.target, new_tab, window, cx);
        } else {
            self.follow_markdown_link(reference.from, &reference.target, new_tab, window, cx);
        }
    }
    pub(super) fn toggle_referenced_task(
        &mut self,
        target: inkstone_core::rendering::TaskTarget,
        checked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_writes.operation_active() {
            return;
        }
        let Some(after) =
            inkstone_core::index::set_task(&target.baseline, target.marker.clone(), checked)
        else {
            return;
        };
        if let Some(id) = self
            .tabs
            .iter()
            .find(|t| t.path == target.path)
            .map(|t| t.id)
            && self.has_pending_input(id, window, cx)
        {
            self.notifications
                .publish("请完成输入法组词后更改任务。".into());
            cx.notify();
            return;
        }
        if let Some(tab) = self.tabs.iter().find(|t| t.path == target.path) {
            let editor = tab.save.editor.clone();
            if editor.read(cx).value().as_ref() != target.baseline.as_ref() {
                self.notifications
                    .publish("任务内容已改变，请等待预览更新后重试。".into());
                cx.notify();
                return;
            }
            editor.update(cx, |s, cx| {
                let selected = s.selected_range();
                let scroll = s.scroll_offset();
                s.set_selected_range(target.marker, cx);
                s.replace(if checked { "x" } else { " " }, window, cx);
                s.set_selected_range(selected, cx);
                s.set_scroll_offset(scroll, cx);
            });
            return;
        }
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let generation = self.generation;
        let previous = self.index.clone();
        let work_index = previous.clone();
        let write_ticket = self.file_writes.begin();
        let task = cx.background_executor().spawn(async move {
            let receipt = vault.save(&target.path, Some(&target.baseline), &after)?;
            let mut index = (*work_index).clone();
            index.update(target.path, receipt.text);
            Ok::<_, VaultError>(Arc::new(index))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.file_writes.finish(write_ticket);
                if this.generation != generation {
                    return;
                }
                match result {
                    Ok(index) => {
                        if Arc::ptr_eq(&this.index, &previous) {
                            this.index = index;
                            this.sync_index_ui(cx);
                            this.run_search(cx);
                        }
                        this.notifications.publish("任务状态已保存".into());
                        this.schedule_auto_sync(true);
                    }
                    Err(error) => {
                        this.ui.window_close_requested = false;
                        this.notifications.publish(error.to_string());
                    }
                }
                this.refresh_requested = true;
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn manage_folder(
        &mut self,
        old: PathBuf,
        new: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.manage_tree_path(old, new, true, window, cx);
    }

    pub(super) fn manage_tree_path(
        &mut self,
        old: PathBuf,
        new: Option<PathBuf>,
        folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_tree_path(old, new, folder, None, window, cx);
    }

    pub(super) fn change_tree_path(
        &mut self,
        old: PathBuf,
        new: Option<PathBuf>,
        folder: bool,
        undo_revision: Option<inkstone_core::vault::FileRevision>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        if !self.file_operation_ready(cx) {
            return;
        }
        // Renames may update links in any note. Trash only affects documents
        // at the target path, so unrelated drafts must not consume the action.
        let parsed =
            (!folder && is_pdf(&old)).then(|| inkstone_core::properties::parsed_markdown(&old));
        let needs_guard = |path: &std::path::Path| {
            new.is_some()
                || path == old
                || parsed.as_deref() == Some(path)
                || (folder && path.starts_with(&old))
        };
        if self.tabs.iter().any(|t| {
            needs_guard(&t.path)
                && (t.save.persistence.is_dirty()
                    || t.save.persistence.is_saving()
                    || t.save.persistence.has_conflict())
        }) {
            self.notifications
                .publish("请先保存打开的笔记，再移动或删除文件。".into());
            if undo_revision.is_none() {
                self.save_all(window, cx);
            } else {
                cx.notify();
            }
            return;
        }
        let guarded_ids: Vec<_> = self
            .tabs
            .iter()
            .filter(|tab| needs_guard(&tab.path))
            .map(|tab| tab.id)
            .collect();
        if guarded_ids
            .into_iter()
            .any(|id| self.has_pending_input(id, window, cx))
        {
            self.notifications
                .publish("请完成输入法组词后管理文件。".into());
            cx.notify();
            return;
        }
        let generation = self.generation;
        let from = old.clone();
        let to = new.clone();
        let previous_index = self.index.clone();
        let Some(write_ticket) = self.file_writes.try_begin_exclusive_operation() else {
            return;
        };
        let undoing = undo_revision.is_some();
        let task = cx.background_executor().spawn(async move {
            let (edits, undo) = if let Some(to) = &to {
                let index = previous_index.refresh_from_disk(&vault)?;
                let edits = index.relocation_edits(&from, to, folder, Some(&vault.root));
                let revision = vault.file_revision(&from)?;
                if undo_revision.is_some_and(|expected| expected != revision) {
                    return Err(VaultError::Io(std::io::Error::other(
                        "文件已修改或替换，无法撤回移动。",
                    )));
                }
                if folder {
                    vault.rename_folder(&from, to)?;
                } else if is_markdown(&from) && is_markdown(to) {
                    let baseline = vault.read(&from)?.ok_or(VaultError::InvalidPath)?;
                    vault.rename_note(&from, to, &baseline)?;
                } else {
                    vault.rename_file(&from, to)?;
                }
                (
                    edits,
                    (!undoing).then(|| file_undo::FileUndo::Relocate {
                        original: Some(from.clone()),
                        current: to.clone(),
                        folder,
                        revision,
                    }),
                )
            } else if let Some(revision) = undo_revision {
                vault.trash_created(&from, &revision)?;
                (vec![], None)
            } else {
                let stored = if folder {
                    vault.trash_folder(&from)?
                } else {
                    vault.trash_file(&from)?
                };
                (
                    vec![],
                    Some(file_undo::FileUndo::Restore(
                        inkstone_core::vault::TrashEntry {
                            original: from.clone(),
                            stored,
                            directory: folder,
                        },
                    )),
                )
            };
            let prepared = super::file_sync::PreparedRelocation::new(
                previous_index,
                &from,
                to.as_deref(),
                folder,
            );
            Ok::<_, VaultError>((edits, prepared, undo))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.file_writes.finish(write_ticket);
                if this.generation != generation {
                    return;
                }
                match result {
                    Ok((edits, prepared, undo)) => {
                        if let Some(undo) = undo {
                            this.file_history.push(undo);
                        } else {
                            this.file_history.complete_undo();
                        }
                        if let Some(new) = &new {
                            this.ui.prefs.locations.relocate(&old, new);
                        }
                        let active = this.active.and_then(|i| this.tabs.get(i)).map(|t| t.id);
                        let parsed_new = new
                            .as_deref()
                            .map(inkstone_core::properties::parsed_markdown);
                        let relocated = |path: &std::path::Path| {
                            if Some(path) == parsed.as_deref() {
                                return Some(parsed_new.clone());
                            }
                            let suffix = path.strip_prefix(&old).ok()?;
                            Some(
                                new.as_ref()
                                    .map(|to| if folder { to.join(suffix) } else { to.clone() }),
                            )
                        };
                        this.tabs.retain_mut(|tab| {
                            if let Some(destination) = relocated(&tab.path) {
                                if let Some(destination) = destination {
                                    tab.path = destination;
                                    if let Some(TabPreview::Pdf(reader)) = &tab.preview
                                        && let Some(vault) = &this.vault
                                    {
                                        reader.update(cx, |reader, _| {
                                            reader.relocate(&vault.root.join(&tab.path))
                                        });
                                    }
                                    if tab.attachment_properties.is_some()
                                        && let Some(vault) = &this.vault
                                    {
                                        tab.attachment_properties = Some(
                                            attachment_properties::AttachmentProperties::open(
                                                &vault.root.join(&tab.path),
                                            ),
                                        );
                                    }
                                    tab.save.path.replace(tab.path.clone());
                                } else if tab.save.persistence.is_dirty() {
                                    tab.save.persistence.preserve_external_change();
                                    return true;
                                } else {
                                    return false;
                                }
                            }
                            true
                        });
                        for paths in [
                            &mut this.ui.prefs.bookmarks,
                            &mut this.ui.prefs.pinned_paths,
                            &mut this.ui.prefs.expanded_folders,
                        ] {
                            paths.retain_mut(|path| {
                                if let Some(destination) = relocated(path) {
                                    if let Some(destination) = destination {
                                        *path = destination;
                                    } else {
                                        return false;
                                    }
                                }
                                true
                            });
                        }
                        this.ui.closed.retain_mut(|closed| {
                            if let Some(destination) = relocated(&closed.view.path) {
                                if let Some(destination) = destination {
                                    closed.view.path = destination;
                                } else {
                                    return false;
                                }
                            }
                            true
                        });
                        if let Some(parsed) = &parsed {
                            this.relocate_navigation(parsed, parsed_new.as_deref(), false, cx);
                        }
                        this.relocate_navigation(&old, new.as_deref(), folder, cx);
                        this.active = active
                            .and_then(|id| this.tabs.iter().position(|t| t.id == id))
                            .or_else(|| (!this.tabs.is_empty()).then_some(0));
                        this.remove_missing_views();
                        this.notifications.publish(if undoing && new.is_none() {
                            format!("已撤回新建并移入回收站：{}", old.display())
                        } else if undoing {
                            format!("已撤回文件操作：{}", old.display())
                        } else if new.is_some() {
                            "已移动。".into()
                        } else if folder {
                            "文件夹已移入可恢复回收站。".into()
                        } else {
                            "文件已移入可恢复回收站。".into()
                        });
                        this.schedule_auto_sync(true);
                        // The move is a rename. Reuse parsed notes instead of rebuilding the vault index.
                        this.apply_relocated_index(&old, new.as_deref(), folder, prepared, cx);
                        this.offer_link_updates(edits, w, cx);
                        this.structure_changed = true;
                        this.refresh_requested = true;
                        this.persist_workspace(cx);
                        this.tick(w, cx);
                    }
                    Err(e) => this.notifications.publish(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn edit_property(
        &mut self,
        name: &str,
        value: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (target, text) = if self.showing_folder_list() {
            let Some(path) = self.selected_folder_file(cx).map(ToOwned::to_owned) else {
                return;
            };
            self.flush_document_views(w, cx);
            match self.folder_property_source(path, cx) {
                Ok(source) => source,
                Err(error) => {
                    self.notifications.publish(error.to_string());
                    cx.notify();
                    return;
                }
            }
        } else {
            if !self.ensure_active_note(w, cx) {
                return;
            }
            let Some(tab) = self.active.and_then(|i| self.tabs.get(i)) else {
                return;
            };
            let text = if let Some(pane) = self.current_pane() {
                pane.read(cx).editor.read(cx).value().to_string()
            } else if let Some(text) = tab.attachment_properties.as_ref().and_then(|p| p.text()) {
                text.to_owned()
            } else {
                return;
            };
            (PropertyTarget::Tab(tab.id), text)
        };
        let properties = inkstone_core::properties::parse(&text);
        let property = properties.iter().find(|p| p.name == name);
        let virtual_rating = name == inkstone_core::properties::RATING && property.is_none();
        let value = if matches!(target, PropertyTarget::FolderFile { .. }) {
            match property {
                Some(property) => property.value.as_str(),
                None if name.is_empty() || virtual_rating => value,
                None => {
                    self.notifications
                        .publish("属性已变更，请重新选择。".into());
                    cx.notify();
                    return;
                }
            }
        } else {
            value
        };
        self.ui.property_baseline = Some((target, text));
        self.ui.property_details = name.is_empty();
        self.ui.property_row = Some(name.to_owned());
        self.ui.right_mode = 4;
        self.ui.prefs.right_open = true;
        self.ui.property_error.clear();
        self.ui
            .property_list_entry
            .update(cx, |s, cx| s.set_value("", w, cx));
        self.ui.property_kind = if name == inkstone_core::properties::RATING {
            inkstone_core::properties::Kind::Number
        } else if matches!(name, "aliases" | "cssclasses") {
            inkstone_core::properties::Kind::List
        } else {
            self.ui
                .prefs
                .property_types
                .get(&name.to_lowercase())
                .copied()
                .unwrap_or_else(|| inkstone_core::properties::Kind::infer(value))
        };
        self.ui.property_original = (!name.is_empty() && !virtual_rating).then(|| name.to_owned());
        let display = self.ui.property_kind.editor_value(value);
        self.ui
            .property_key
            .update(cx, |s, cx| s.set_value(name.to_string(), w, cx));
        self.ui.property_value.update(cx, |s, cx| {
            s.set_value(display, w, cx);
            s.focus(w, cx);
        });
        self.sync_property_dates(w, cx);
        if self.effective_property_kind(cx) == inkstone_core::properties::Kind::List
            && self.property_list_values(cx).is_ok()
        {
            self.ui
                .property_list_entry
                .update(cx, |s, cx| s.focus(w, cx));
        }
        if self.effective_property_kind(cx) == inkstone_core::properties::Kind::Checkbox {
            w.focus(&self.ui.property_focus, cx);
        }
        if name.is_empty() {
            self.ui.property_key.update(cx, |s, cx| s.focus(w, cx));
        }
        cx.notify();
    }

    pub(super) fn property_target_is_current(&self, cx: &App) -> bool {
        match self.ui.property_baseline.as_ref().map(|(target, _)| target) {
            Some(PropertyTarget::Tab(id)) => self
                .active
                .and_then(|i| self.tabs.get(i))
                .is_some_and(|tab| tab.id == *id),
            Some(PropertyTarget::FolderFile {
                path, generation, ..
            }) => {
                self.generation == *generation
                    && self.selected_folder_file(cx) == Some(path.as_path())
            }
            None => false,
        }
    }

    pub(super) fn effective_property_kind(
        &self,
        cx: &Context<Self>,
    ) -> inkstone_core::properties::Kind {
        match self.ui.property_key.read(cx).value().as_ref() {
            "aliases" | "cssclasses" => inkstone_core::properties::Kind::List,
            inkstone_core::properties::RATING => inkstone_core::properties::Kind::Number,
            _ => self.ui.property_kind,
        }
    }
    pub(super) fn change_property_kind(
        &mut self,
        kind: inkstone_core::properties::Kind,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use inkstone_core::properties::Kind;
        let previous = self.effective_property_kind(cx);
        if previous == kind {
            return;
        }
        if previous == Kind::List && !self.add_property_list_item(w, cx) {
            return;
        }
        if kind == Kind::List {
            let value = self.ui.property_value.read(cx).value().to_string();
            let items = if value.is_empty() {
                vec![]
            } else {
                vec![value]
            };
            self.ui.property_value.update(cx, |s, cx| {
                s.set_value(serde_json::to_string(&items).unwrap(), w, cx)
            });
        }
        self.ui.property_kind = kind;
        self.ui.property_error.clear();
        self.sync_property_dates(w, cx);
        if kind == Kind::Checkbox {
            self.ui.property_value.update(cx, |s, cx| {
                s.set_value((s.value().as_ref() == "true").to_string(), w, cx)
            });
            w.focus(&self.ui.property_focus, cx);
        } else if kind == Kind::List {
            self.ui
                .property_list_entry
                .update(cx, |s, cx| s.focus(w, cx));
        } else {
            self.ui.property_value.update(cx, |s, cx| s.focus(w, cx));
        }
        cx.notify();
    }
    pub(super) fn sync_property_dates(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        use gpui_component::date_picker::DateTime;
        let value = self.ui.property_value.read(cx).value();
        let date = chrono::NaiveDate::parse_from_str(&value, "%Y-%m-%d")
            .ok()
            .and_then(|date| date.and_hms_opt(0, 0, 0));
        let time = chrono::NaiveDateTime::parse_from_str(&value, "%Y-%m-%dT%H:%M:%S")
            .ok()
            .or_else(|| chrono::NaiveDateTime::parse_from_str(&value, "%Y-%m-%dT%H:%M").ok());
        for (picker, value) in self
            .ui
            .property_dates
            .iter()
            .zip([date.or(time), time.or(date)])
        {
            picker.update(cx, |s, cx| s.set_date_time(DateTime::Single(value), w, cx));
        }
    }
    pub(super) fn accept_property_date(
        &mut self,
        index: usize,
        value: gpui_component::date_picker::DateTime,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use inkstone_core::properties::Kind;
        let kind = self.effective_property_kind(cx);
        if self.ui.property_row.is_none()
            || !matches!((index, kind), (0, Kind::Date) | (1, Kind::DateTime))
        {
            return;
        }
        let text = value
            .start()
            .map(|date| {
                date.format(if index == 0 {
                    "%Y-%m-%d"
                } else {
                    "%Y-%m-%dT%H:%M:%S"
                })
                .to_string()
            })
            .unwrap_or_default();
        self.ui
            .property_value
            .update(cx, |s, cx| s.set_value(text, w, cx));
        self.ui.property_error.clear();
        self.autosave_property(w, cx);
        cx.notify();
    }
    pub(super) fn save_property(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.effective_property_kind(cx) == inkstone_core::properties::Kind::List
            && !self.add_property_list_item(w, cx)
        {
            return;
        }
        self.apply_property(PropertyEdit::Finish, w, cx);
    }
    pub(super) fn property_list_values(&self, cx: &Context<Self>) -> Result<Vec<String>, String> {
        let encoded = inkstone_core::properties::Kind::List
            .encode(&self.ui.property_value.read(cx).value())?;
        serde_json::from_str(&encoded).map_err(|e| e.to_string())
    }
    pub(super) fn add_property_list_item(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.ui.property_row.is_none()
            || self.effective_property_kind(cx) != inkstone_core::properties::Kind::List
        {
            return false;
        }
        let value = self
            .ui
            .property_list_entry
            .read(cx)
            .value()
            .trim()
            .to_string();
        if value.is_empty() {
            return true;
        }
        match self.property_list_values(cx) {
            Ok(mut items) => {
                items.push(value);
                self.ui.property_value.update(cx, |s, cx| {
                    s.set_value(serde_json::to_string(&items).unwrap(), w, cx)
                });
                self.ui.property_list_entry.update(cx, |s, cx| {
                    s.set_value("", w, cx);
                    s.focus(w, cx);
                });
                self.ui.property_error.clear();
                cx.notify();
                true
            }
            Err(error) => {
                self.ui.property_error = error;
                cx.notify();
                false
            }
        }
    }
    pub(super) fn remove_property_list_item(
        &mut self,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Ok(mut items) = self.property_list_values(cx)
            && self.ui.property_row.is_some()
            && self.effective_property_kind(cx) == inkstone_core::properties::Kind::List
            && index < items.len()
        {
            items.remove(index);
            self.ui.property_value.update(cx, |s, cx| {
                s.set_value(serde_json::to_string(&items).unwrap(), w, cx)
            });
            self.ui.property_error.clear();
            cx.notify();
        }
    }
    pub(super) fn delete_property(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.apply_property(PropertyEdit::Delete, w, cx);
    }
    pub(super) fn autosave_property(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.ui.property_key.read(cx).value().trim().is_empty()
            || !self.property_target_is_current(cx)
        {
            return;
        }
        self.apply_property(PropertyEdit::Autosave, w, cx);
    }

    fn apply_property(&mut self, edit: PropertyEdit, w: &mut Window, cx: &mut Context<Self>) {
        let kind = self.effective_property_kind(cx);
        let Some((mut target, text)) = self.ui.property_baseline.take() else {
            return;
        };
        let result = if edit == PropertyEdit::Delete {
            self.ui
                .property_original
                .as_deref()
                .ok_or_else(|| "没有可删除的属性。".to_string())
                .and_then(|name| inkstone_core::properties::remove(&text, name))
        } else {
            let key = self.ui.property_key.read(cx).value();
            let entry = self.ui.property_list_entry.read(cx).value();
            let encoded =
                if kind == inkstone_core::properties::Kind::List && !entry.trim().is_empty() {
                    self.property_list_values(cx).map(|mut items| {
                        items.push(entry.trim().to_owned());
                        serde_json::to_string(&items).unwrap()
                    })
                } else {
                    kind.encode(&self.ui.property_value.read(cx).value())
                };
            encoded.and_then(|value| {
                inkstone_core::properties::edit(
                    &text,
                    self.ui.property_original.as_deref(),
                    &key,
                    &value,
                )
            })
        };
        let result = result.and_then(|updated| {
            if updated != text {
                self.write_property(&mut target, &text, updated.clone(), w, cx)
                    .map_err(|error| error.to_string())?;
            }
            Ok(updated)
        });
        match result {
            Ok(updated) => {
                if edit != PropertyEdit::Delete {
                    let key = self.ui.property_key.read(cx).value().to_string();
                    if self
                        .ui
                        .prefs
                        .property_types
                        .insert(key.to_lowercase(), kind)
                        != Some(kind)
                    {
                        self.persist_workspace(cx);
                    }
                    self.ui.property_original = Some(key.clone());
                    self.ui.property_row = Some(key);
                }
                if edit != PropertyEdit::Autosave {
                    self.end_property_edit();
                } else {
                    self.ui.property_baseline = Some((target, updated));
                    self.ui.property_error.clear();
                }
            }
            Err(error) => {
                self.ui.property_baseline = Some((target, text));
                if edit != PropertyEdit::Autosave {
                    self.notifications.publish(error.clone());
                }
                self.ui.property_error = error;
            }
        }
        cx.notify();
    }

    fn folder_property_source(
        &self,
        path: PathBuf,
        cx: &App,
    ) -> anyhow::Result<(PropertyTarget, String)> {
        let vault = self
            .vault
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("请先打开笔记库。"))?;
        let mut attachment = None;
        let text = if is_markdown(&path) {
            if let Some(tab) = self
                .tabs
                .iter()
                .find(|tab| tab.path == path && tab.preview.is_none())
            {
                tab.save.editor.read(cx).value().to_string()
            } else {
                vault
                    .read(&path)?
                    .ok_or_else(|| anyhow::anyhow!("找不到笔记。"))?
            }
        } else {
            let properties =
                attachment_properties::AttachmentProperties::open(&vault.file_path(&path)?);
            let text = properties
                .source
                .clone()
                .map_err(anyhow::Error::msg)?
                .unwrap_or_default();
            attachment = Some(properties);
            text
        };
        Ok((
            PropertyTarget::FolderFile {
                path,
                generation: self.generation,
                attachment,
            },
            text,
        ))
    }

    fn write_property(
        &mut self,
        target: &mut PropertyTarget,
        before: &str,
        updated: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        match target {
            PropertyTarget::Tab(id) => {
                let pane = self.current_pane();
                let tab = self
                    .active
                    .and_then(|i| self.tabs.get_mut(i))
                    .filter(|t| t.id == *id)
                    .ok_or_else(|| anyhow::anyhow!("当前文件已变更，请重新打开属性编辑。"))?;
                if let Some(pane) = pane {
                    let editor = pane.read(cx).editor.clone();
                    anyhow::ensure!(
                        editor.read(cx).value().as_ref() == before,
                        "笔记已变更，请重新打开属性编辑。"
                    );
                    editor.update(cx, |s, cx| {
                        s.replace_all(updated, w, cx);
                    });
                } else {
                    self.file_writes.check_attachment_write()?;
                    let properties = tab
                        .attachment_properties
                        .as_mut()
                        .ok_or_else(|| anyhow::anyhow!("当前文件无法保存属性。"))?;
                    anyhow::ensure!(
                        properties.text() == Some(before),
                        "附件属性已变更，请重新打开属性编辑。"
                    );
                    properties.save(updated)?;
                    self.folder_metadata.invalidate_properties();
                }
            }
            PropertyTarget::FolderFile {
                path,
                generation,
                attachment,
            } => {
                anyhow::ensure!(
                    self.generation == *generation
                        && self.selected_folder_file(cx) == Some(path.as_path()),
                    "当前文件已变更，请重新打开属性编辑。"
                );
                anyhow::ensure!(
                    !self.loading && !self.file_writes.operation_active(),
                    "文件操作进行中，请稍后重试。"
                );
                if let Some(properties) = attachment {
                    let mut saved = properties.clone();
                    saved.save(updated)?;
                    *properties = saved;
                    for tab in self
                        .tabs
                        .iter_mut()
                        .filter(|tab| tab.path == *path && tab.preview.is_some())
                    {
                        tab.attachment_properties = Some(properties.clone());
                    }
                    self.folder_metadata.invalidate_properties();
                } else if let Some(tab) = self
                    .tabs
                    .iter()
                    .find(|tab| tab.path == *path && tab.preview.is_none())
                {
                    anyhow::ensure!(
                        !self.has_pending_input(tab.id, w, cx)
                            && !tab.save.persistence.has_conflict(),
                        "请先完成输入并处理笔记冲突。"
                    );
                    let id = tab.id;
                    let editor = tab.save.editor.clone();
                    anyhow::ensure!(
                        editor.read(cx).value().as_ref() == before,
                        "笔记已变更，请重新打开属性编辑。"
                    );
                    editor.update(cx, |s, cx| s.replace_all(updated, w, cx));
                    self.document_changed(editor, w, cx);
                    self.save_one(id, w, cx);
                } else {
                    let vault = self
                        .vault
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("请先打开笔记库。"))?;
                    vault.save(path, Some(before), &updated)?;
                    self.note_indexed_change(path.clone(), updated, w, cx);
                }
            }
        }
        Ok(())
    }

    pub(super) fn choose_attachments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active.and_then(|index| self.tabs.get(index)) else {
            self.notifications
                .publish("请先打开要插入附件的笔记。".into());
            cx.notify();
            return;
        };
        let Some(pane) = self.current_pane() else {
            return;
        };
        let target = (tab.id, pane.entity_id());
        let generation = self.generation;
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("插入附件".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = dialog
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result.map_err(|error| error.to_string()));
            let _ = this.update_in(cx, |this, window, cx| {
                this.finish_attachment_selection(generation, target, result, window, cx);
            });
        })
        .detach();
    }
    fn finish_attachment_selection(
        &mut self,
        generation: u64,
        target: (usize, EntityId),
        result: Result<Option<Vec<PathBuf>>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.generation != generation {
            return;
        }
        match result {
            Ok(Some(paths)) if !paths.is_empty() => {
                let current = self
                    .active
                    .and_then(|index| self.tabs.get(index))
                    .zip(self.current_pane())
                    .map(|(tab, pane)| (tab.id, pane.entity_id()));
                if current != Some(target) {
                    self.notifications
                        .publish("目标笔记或视图已改变，请重新选择附件。".into());
                    cx.notify();
                    return;
                }
                self.import_files(paths, window, cx);
            }
            Ok(_) => (),
            Err(error) => {
                self.notifications.publish(format!("无法选择附件：{error}"));
                cx.notify();
            }
        }
    }

    pub(super) fn import_files(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.import_payload(paths, None, window, cx);
    }
    pub(super) fn paste_image(
        &mut self,
        name: String,
        bytes: Vec<u8>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.import_payload(vec![], Some((name, bytes)), window, cx);
    }
    fn import_payload(
        &mut self,
        paths: Vec<PathBuf>,
        image: Option<(String, Vec<u8>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ui.link_update.is_some() {
            return;
        }
        if self.file_writes.operation_active() {
            return;
        }
        let (Some(vault), Some(tab)) = (
            self.vault.clone(),
            self.active.and_then(|i| self.tabs.get(i)),
        ) else {
            return;
        };
        if tab.path.as_os_str().is_empty() || self.has_pending_input(tab.id, window, cx) {
            self.notifications
                .publish("请先打开笔记并完成输入法组词，再插入附件。".into());
            cx.notify();
            return;
        }
        let folder = match self.ui.prefs.locations.directory(Some(&tab.path), true) {
            Ok(folder) => folder,
            Err(error) => {
                self.notifications.publish(error.into());
                cx.notify();
                return;
            }
        };
        let id = tab.id;
        let secondary = self.views.secondary_focused;
        let generation = self.generation;
        let write_ticket = self.file_writes.begin();
        let task = cx.background_executor().spawn(async move {
            let mut results = vec![];
            for path in paths {
                results.push(vault.import_attachment_to(&folder, &path));
            }
            if let Some((name, bytes)) = image {
                results.push(match normalize_clipboard_image(name, bytes) {
                    Ok((name, bytes)) => vault.store_attachment_to(&folder, &name, &bytes),
                    Err(error) => Err(error.into()),
                });
            }
            (results, vault.scan_files())
        });
        cx.spawn_in(window, async move |this, cx| {
            let (results, files) = task.await;
            let catalog_error = files.as_ref().err().map(ToString::to_string);
            // Recognition follows the completed import, even while composing
            // text delays inserting the attachment link into the editor.
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                if let Ok(files) = files {
                    this.queue_new_papers(&files, cx);
                    Arc::make_mut(&mut this.index).files = files;
                } else {
                    for path in results
                        .iter()
                        .filter_map(|r| r.as_ref().ok())
                        .filter(|p| is_pdf(p))
                    {
                        this.queue_paper(path, false, cx);
                    }
                }
            });
            loop {
                let pending = this
                    .update_in(cx, |this, w, cx| {
                        this.generation == generation
                            && this.tabs.iter().any(|t| t.id == id)
                            && this.has_pending_input(id, w, cx)
                    })
                    .unwrap_or(false);
                if !pending {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(50))
                    .await;
            }
            let _ = this.update_in(cx, |this, w, cx| {
                this.file_writes.finish(write_ticket);
                if this.generation != generation {
                    return;
                }
                let Some(tab) = this.tabs.iter().find(|t| t.id == id) else {
                    this.notifications
                        .publish("附件已导入，可从笔记库的附件文件夹查看。".into());
                    cx.notify();
                    return;
                };
                let mut markdown = String::new();
                let mut errors: Vec<String> = catalog_error.clone().into_iter().collect();
                for result in results {
                    match result {
                        Ok(path) => {
                            let image = path.extension().is_some_and(|s| {
                                matches!(
                                    s.to_string_lossy().to_ascii_lowercase().as_str(),
                                    "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "bmp"
                                )
                            });
                            markdown.push_str(&inkstone_core::locations::attachment_link(
                                &tab.path,
                                &path,
                                &this.index.files,
                                if catalog_error.is_some() {
                                    inkstone_core::locations::LinkFormat::Absolute
                                } else {
                                    this.ui.prefs.link_format
                                },
                                this.ui.prefs.use_markdown_links,
                                image,
                            ));
                            markdown.push('\n');
                        }
                        Err(e) => errors.push(e.to_string()),
                    }
                }
                let imported = !markdown.is_empty();
                if imported {
                    let pane = if secondary {
                        this.views
                            .split
                            .as_ref()
                            .filter(|s| s.source == id)
                            .map(|s| s.pane.clone())
                            .unwrap_or_else(|| tab.pane.clone())
                    } else {
                        tab.pane.clone()
                    };
                    pane.update(cx, |pane, cx| {
                        pane.reading = false;
                        pane.editor.update(cx, |s, cx| s.replace(markdown, w, cx));
                        cx.notify();
                    });
                }
                this.notifications.publish(if errors.is_empty() {
                    "附件已插入".into()
                } else {
                    errors.join("；")
                });
                if !imported || !errors.is_empty() {
                    // A failed import can still have copied some files.
                    this.schedule_auto_sync(true);
                }
                this.structure_changed = true;
                this.refresh_requested = true;
                this.refresh(w, cx);
                this.sync_reference_contexts(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[gpui::test]
    #[ignore = "requires packaged PDFium beside the test executable"]
    fn imported_paper_is_recognized_while_attachment_link_waits_for_composition(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("note.md"), "").unwrap();
        let pdf = dir.path().join("paper.pdf");
        std::fs::write(&pdf, include_bytes!("../../tests/fixtures/two-pages.pdf")).unwrap();
        let vault = Vault::open(&root, dir.path().join("recovery")).unwrap();
        let handle = cx.add_window(Workspace::new);
        let editor = handle
            .update(cx, |w, win, cx| {
                w.vault = Some(vault);
                w.startup_pending = false;
                w.add_tab("note.md".into(), Some(String::new()), false, win, cx);
                w.import_files(vec![pdf], win, cx);
                let editor = w.current_pane().unwrap().read(cx).editor.clone();
                editor.update(cx, |s, cx| {
                    s.replace_and_mark_text_in_range(None, "ni", Some(2..2), win, cx)
                });
                editor
            })
            .unwrap();
        cx.run_until_parked();
        let sidecar = inkstone_core::properties::sidecar(&root.join("附件/paper.pdf"));
        assert!(
            std::fs::read_to_string(sidecar)
                .unwrap()
                .contains("page_count: 2")
        );
        handle
            .update(cx, |_, win, cx| {
                assert!(!editor.read(cx).value().contains("paper.pdf"));
                editor.update(cx, |s, cx| s.unmark_text(win, cx));
            })
            .unwrap();
        cx.executor().advance_clock(Duration::from_millis(60));
        cx.run_until_parked();
        editor.read_with(cx, |s, _| assert!(s.value().contains("paper.pdf")));
    }

    #[gpui::test]
    fn attachment_dialog_does_not_import_into_a_different_note(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let root = std::env::temp_dir().join(format!(
            "inkstone-attachment-picker-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("vault")).unwrap();
        std::fs::write(root.join("vault/a.md"), "first").unwrap();
        std::fs::write(root.join("vault/b.md"), "second").unwrap();
        std::fs::write(root.join("image.png"), b"attachment bytes").unwrap();
        let vault = Vault::open(root.join("vault"), root.join("recovery")).unwrap();
        let before = vault.scan_files().unwrap();
        let handle = cx.add_window(Workspace::new);
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                w.vault = Some(vault.clone());
                w.add_tab("a.md".into(), Some("first".into()), false, window, cx);
                w.choose_attachments(window, cx);
                w.add_tab("b.md".into(), Some("second".into()), false, window, cx);
            })
            .unwrap();
        cx.simulate_path_prompt_response(|_| Some(vec![root.join("image.png")]));
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                assert_eq!(
                    w.tabs[w.active.unwrap()]
                        .save
                        .editor
                        .read(cx)
                        .value()
                        .as_ref(),
                    "second"
                );
                assert!(w.notifications.text().contains("目标笔记或视图已改变"));
                assert_eq!(w.file_writes.pending(), 0);
                window.remove_window();
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(vault.scan_files().unwrap(), before);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui::test]
    fn attachment_picker_rejects_changed_view_and_scopes_errors(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let handle = cx.add_window(Workspace::new);
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                w.add_tab("a.md".into(), Some("first".into()), false, window, cx);
                let generation = w.generation;
                let target = (
                    w.tabs[w.active.unwrap()].id,
                    w.current_pane().unwrap().entity_id(),
                );
                w.finish_attachment_selection(
                    generation,
                    target,
                    Err("picker unavailable".into()),
                    window,
                    cx,
                );
                assert_eq!(w.notifications.text(), "无法选择附件：picker unavailable");
                w.notifications.publish("keep".into());
                for result in [Ok(None), Ok(Some(vec![]))] {
                    w.finish_attachment_selection(generation, target, result, window, cx);
                    assert_eq!(w.notifications.text(), "keep");
                }
                w.split_active(true, window, cx);
                w.finish_attachment_selection(
                    generation,
                    target,
                    Ok(Some(vec!["file.png".into()])),
                    window,
                    cx,
                );
                assert!(w.notifications.text().contains("视图已改变"));
                w.add_tab("b.md".into(), Some("second".into()), false, window, cx);
                w.finish_attachment_selection(
                    generation,
                    target,
                    Ok(Some(vec!["file.png".into()])),
                    window,
                    cx,
                );
                assert!(w.notifications.text().contains("目标笔记"));
                w.generation += 1;
                w.notifications.publish("new context".into());
                for result in [Err("old error".into()), Ok(Some(vec!["file.png".into()]))] {
                    w.finish_attachment_selection(generation, target, result, window, cx);
                    assert_eq!(w.notifications.text(), "new context");
                }
                assert_eq!(w.file_writes.pending(), 0);
                assert_eq!(w.tabs[0].save.editor.read(cx).value().as_ref(), "first");
            })
            .unwrap();
    }
}
