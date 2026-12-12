//! External file refresh and index/tree synchronization.

use super::*;

/// Build lookup/backlink maps on the file worker, then install them on the UI
/// thread. A changed source snapshot must never be overwritten by old work.
pub(super) struct PreparedRelocation {
    source: Arc<Index>,
    relocated: Arc<Index>,
}

impl PreparedRelocation {
    pub(super) fn new(
        source: Arc<Index>,
        old: &std::path::Path,
        new: Option<&std::path::Path>,
        folder: bool,
    ) -> Self {
        let relocated = Arc::new(source.relocate(old, new, folder));
        Self { source, relocated }
    }

    fn resolve(
        self,
        current: &Arc<Index>,
        old: &std::path::Path,
        new: Option<&std::path::Path>,
        folder: bool,
    ) -> Arc<Index> {
        if Arc::ptr_eq(&self.source, current) {
            self.relocated
        } else {
            // Normally the exclusive file-operation guard keeps this snapshot
            // stable. Preserve newer data if another index update slipped in.
            Arc::new(current.relocate(old, new, folder))
        }
    }
}

/// Sync represents a move as a deletion and an addition. Only pair paths when
/// the same contents identify exactly one removed and one newly added note.
fn moved_note(previous: &Index, current: &Index, old: &std::path::Path) -> Option<PathBuf> {
    let source = previous.notes.get(old)?;
    if previous.notes.iter().any(|(path, note)| {
        path != old
            && !current.notes.contains_key(path)
            && !current.errors.contains_key(path)
            && note.text == source.text
    }) {
        return None;
    }
    let mut candidates = current.notes.iter().filter(|(path, note)| {
        !previous.notes.contains_key(*path)
            && !previous.errors.contains_key(*path)
            && note.text == source.text
    });
    let (new, _) = candidates.next()?;
    candidates.next().is_none().then(|| new.clone())
}

/// A pass owns its inputs. Events arriving while it runs belong to the next pass.
struct RefreshBatch {
    changed: std::collections::BTreeSet<PathBuf>,
    known: std::collections::BTreeMap<PathBuf, String>,
    structure_changed: bool,
    rescan: bool,
}

impl RefreshBatch {
    fn take(workspace: &mut Workspace) -> Self {
        let mut changed = std::mem::take(&mut workspace.changed_paths);
        let known = std::mem::take(&mut workspace.known_writes);
        let structure_changed = std::mem::take(&mut workspace.structure_changed);
        let rescan = std::mem::take(&mut workspace.rescan)
            || (changed.is_empty() && known.is_empty() && !structure_changed);
        // Structural refresh reads the vault. Keep known paths in that read so a
        // delete or import cannot be hidden by bytes we wrote earlier.
        let known = if structure_changed || rescan {
            changed.extend(known.into_keys());
            std::collections::BTreeMap::new()
        } else {
            known
        };
        Self {
            changed,
            known,
            structure_changed,
            rescan,
        }
    }

    fn affects(&self, path: &std::path::Path, previous: &Index) -> bool {
        self.rescan
            || self.structure_changed
            || self.changed.contains(path)
            || self.known.contains_key(path)
            || !previous.notes.contains_key(path)
    }
}

impl Workspace {
    pub(super) fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading || self.file_writes.operation_active() {
            return;
        }
        if self.refreshing {
            // Import/sync completions can request a refresh before the tick loop.
            // Keep their queued changes for a pass after the current result lands.
            self.refresh_requested = true;
            return;
        }
        let Some(vault) = self.vault.clone() else {
            return;
        };
        self.refresh_requested = false;
        self.refreshing = true;
        let generation = self.generation;
        let folder_revision = self.folder_revision;
        let batch = RefreshBatch::take(self);
        let previous = self.index.clone();
        let folders = self.ui.folders.clone();
        let mut owners = std::collections::HashSet::new();
        let requests: Vec<_> = self
            .tabs
            .iter()
            .filter(|t| {
                !t.path.as_os_str().is_empty()
                    && t.preview.is_none()
                    && batch.affects(&t.path, &previous)
                    && owners.insert(t.save.editor.entity_id())
            })
            .map(|t| {
                (
                    t.save.editor.entity_id(),
                    t.path.clone(),
                    t.save.persistence.baseline().clone(),
                    (t.save.persistence.is_dirty() && !self.has_pending_input(t.id, window, cx))
                        .then(|| t.save.text_snapshot(cx)),
                )
            })
            .collect();
        let RefreshBatch {
            changed,
            known,
            structure_changed,
            rescan,
        } = batch;
        let task = cx.background_executor().spawn(async move {
            let _span =
                inkstone_core::performance::span(inkstone_core::performance::Stage::FileRefresh);
            let (index, folders) = if rescan {
                let tree = vault.scan_tree()?;
                (
                    Arc::new(previous.refresh_from_files(&vault, tree.files)?),
                    tree.folders,
                )
            } else if structure_changed {
                refresh_created_index(&vault, previous.clone(), changed)?
            } else {
                // Reuse the folder listing unless a changed note introduces a parent
                // that is not already visible. Index bytes we already wrote first;
                // a watcher event for the same path still reads the file, so an
                // external edit in the same burst replaces those bytes.
                let mut index = (*previous).clone();
                let folders = if changed.iter().chain(known.keys()).any(|path| {
                    path.parent().is_some_and(|parent| {
                        !parent.as_os_str().is_empty()
                            && !folders.iter().any(|folder| folder == parent)
                    })
                }) {
                    vault.folders()?
                } else {
                    folders
                };
                let known_changed = index.apply_known(&vault, known);
                let disk_changed = index.refresh_paths(&vault, changed)?;
                let index = if known_changed || disk_changed {
                    Arc::new(index)
                } else {
                    previous.clone()
                };
                (index, folders)
            };
            // An ordinary body edit keeps both path inventories intact.
            let inventory_changed = rescan
                || structure_changed
                || previous.notes.len() != index.notes.len()
                || previous.errors.len() != index.errors.len()
                || !previous.notes.keys().eq(index.notes.keys())
                || !previous.errors.keys().eq(index.errors.keys());
            let files = inventory_changed.then(|| index.note_paths());
            let mut documents = vec![];
            for (id, path, baseline, draft) in requests {
                let missing = baseline.is_some()
                    && !index.notes.contains_key(&path)
                    && !index.errors.contains_key(&path);
                if !missing && Arc::ptr_eq(&previous, &index) {
                    continue;
                }
                let destination = missing
                    .then(|| moved_note(&previous, &index, &path))
                    .flatten();
                let disk = vault.read(destination.as_deref().unwrap_or(&path));
                let disk = match (&disk, draft.as_ref()) {
                    (Ok(None), Some(text)) if missing && destination.is_none() => vault
                        .journal(&path, baseline.as_deref(), text.as_ref())
                        .map(|_| None),
                    _ => disk,
                };
                documents.push((id, path, baseline, destination, disk, draft));
            }
            Ok::<_, VaultError>((files, documents, index, folders))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if generation != this.generation { return; }
                this.refreshing = false;
                if this.file_writes.operation_active() {
                    this.refresh_requested = true;
                    this.rescan = true;
                    return;
                }
                let queued_refresh = this.refresh_requested;
                match result {
                    Ok((files, documents, index, folders)) => {
                        if this.folder_revision == folder_revision {
                            this.ui.folders = folders;
                        }
                        let inventory_changed = files.is_some();
                        if let Some(files) = files {
                            this.files = files;
                        }
                        let index_changed = !Arc::ptr_eq(&this.index, &index);
                        if index_changed {
                            if rescan || structure_changed {
                                this.queue_new_papers(&index.files, cx);
                            }
                            this.index = index;
                        } else if this.ui.tree_folders != this.ui.folders {
                            this.ui.tree_folders = this.ui.folders.clone();
                            this.rebuild_sorted_tree(cx);
                        }
                        for (id, path, baseline, destination, disk, draft) in documents {
                            let Some(position) = this.tabs.iter().position(|t| t.save.editor.entity_id() == id) else { continue; };
                            if matches!(disk, Ok(None)) && baseline.is_some() {
                                this.flush_document_views(window, cx);
                            }
                            let split_pending = this.has_pending_input(this.tabs[position].id, window, cx);
                            let tab = &this.tabs[position];
                            if tab.save.persistence.is_saving() || tab.path != path || *tab.save.persistence.baseline() != baseline {
                                this.refresh_requested = true;
                                continue;
                            }
                            let disk = match disk {
                                Ok(disk) => disk,
                                Err(error) => {
                                    tab.save.persistence.preserve_external_change();
                                    this.notifications.publish(format!("无法读取 {}：{error}。编辑内容已保留。", path.display()));
                                    continue;
                                }
                            };
                            if let Some(new) = destination {
                                if disk.is_none() {
                                    this.refresh_requested = true;
                                    this.rescan = true;
                                    continue;
                                }
                                let document = tab.save.clone();
                                this.relocate_document(&document, new.clone());
                                this.relocate_navigation(&path, Some(&new), false, cx);
                                this.ui.prefs.locations.relocate(&path, &new);
                                if this.ui.tree_active.as_ref() == Some(&path) {
                                    this.ui.tree_active = Some(new);
                                }
                                this.persist_workspace(cx);
                            } else if disk.is_none() && baseline.is_some() {
                                // A read can race a rename after the index scan. Reconcile both
                                // paths together before interpreting absence as a deletion.
                                if this.index.notes.contains_key(&path) || this.index.errors.contains_key(&path) {
                                    this.refresh_requested = true;
                                    this.rescan = true;
                                    continue;
                                }
                                if split_pending || (tab.save.persistence.is_dirty()
                                    && draft.as_ref() != Some(&tab.save.text_snapshot(cx))) {
                                    this.changed_paths.insert(path);
                                    this.refresh_requested = true;
                                    continue;
                                }
                                if draft.is_some() {
                                    this.notifications.publish(format!("{} 已删除，未保存的编辑已存入恢复记录。", path.display()));
                                }
                                let document = tab.save.clone();
                                for i in (0..this.tabs.len()).rev() {
                                    if std::rc::Rc::ptr_eq(&this.tabs[i].save, &document) {
                                        this.remove_tab_view_with_history(i, false, window, cx);
                                    }
                                }
                                this.ui.closed.retain(|closed| closed.view.path != path);
                                this.relocate_navigation(&path, None, false, cx);
                                continue;
                            }
                            let tab = &this.tabs[position];
                            match tab.save.persistence.external_change(disk, split_pending) {
                                super::save_state::ExternalChange::Unchanged => {}
                                super::save_state::ExternalChange::PreserveLocal => {
                                    this.notifications.publish(format!("{} 在外部发生变化。编辑内容已保留；可用“另存为副本”保存当前版本。", tab.path.display()));
                                }
                                super::save_state::ExternalChange::Reload(text) => {
                                    let editor = tab.save.editor.clone();
                                    let selection = editor.read(cx).selected_range();
                                    editor.update(cx, |state, cx| { state.set_value(text, window, cx); state.set_selected_range(selection, cx); });
                                    this.notifications.publish(format!("已重新加载外部修改：{}", tab.path.display()));
                                    this.document_changed(editor, window, cx);
                                }
                            }
                        }
                        if index_changed {
                            this.update_index_ui(inventory_changed, cx);
                            this.run_search(cx);
                        }
                        // Writes arriving during this pass must not wait for the
                        // periodic watcher poll. Retry only after success so disk
                        // errors cannot create a tight refresh loop.
                        if queued_refresh {
                            this.refresh(window, cx);
                        }
                    }
                    Err(error) => {
                        // This pass consumed its paths before starting the worker.
                        // Reconcile them from disk on the next request, even when
                        // that request only reports an unrelated file change.
                        this.rescan = true;
                        this.notifications.publish(error.to_string());
                    }
                }
                cx.notify();
            });
        }).detach();
    }
    pub(super) fn sync_index_ui(&mut self, cx: &mut Context<Self>) {
        self.update_index_ui(true, cx);
    }

    fn update_index_ui(&mut self, inventory_changed: bool, cx: &mut Context<Self>) {
        self.prepare_link_paths();
        let tab_panes: Vec<_> = self
            .tabs
            .iter()
            .map(|tab| (tab.path.clone(), tab.pane.clone()))
            .collect();
        for (path, pane) in tab_panes {
            let paths = self.cached_link_paths(&path);
            pane.update(cx, |pane, _| {
                pane.set_paths(paths);
                if let Some(vault) = &self.vault {
                    pane.image_dir = vault
                        .root
                        .join(path.parent().unwrap_or(std::path::Path::new("")));
                }
            });
        }
        let split_source = self.views.split.as_ref().map(|split| split.source);
        if let Some(source) = split_source {
            let source = self
                .tabs
                .iter()
                .find(|t| t.id == source)
                .map(|tab| (tab.path.clone(), tab.pane.read(cx).image_dir.clone()));
            if let Some((path, image_dir)) = source {
                let paths = self.cached_link_paths(&path);
                let Some(split) = &self.views.split else {
                    return;
                };
                split.pane.update(cx, |p, _| {
                    p.image_dir = image_dir;
                    p.set_paths(paths);
                });
            } else {
                self.views.split = None;
                self.views.secondary_focused = false;
            }
        }
        // The disk inventory includes attachments; freshly indexed notes can
        // precede the next disk scan and must remain visible as well.
        if !inventory_changed {
            if self.ui.tree_folders != self.ui.folders
                || self.ui.prefs.sort_by != inkstone_core::file_order::SortBy::Name
            {
                self.ui.tree_folders = self.ui.folders.clone();
                self.rebuild_sorted_tree(cx);
            }
            self.sync_reference_contexts(cx);
            return;
        }
        let mut files = self.index.files.clone();
        files.extend(self.index.note_paths());
        files.sort();
        files.dedup();
        if self.tree_files != files
            || self.ui.tree_folders != self.ui.folders
            || self.ui.prefs.sort_by != inkstone_core::file_order::SortBy::Name
        {
            self.ui.tree_folders = self.ui.folders.clone();
            self.tree_files = files;
            self.rebuild_sorted_tree(cx);
        }
        self.sync_reference_contexts(cx);
    }
    /// Reflect a completed rename or trash in the open index before the watcher reconciles.
    pub(super) fn apply_relocated_index(
        &mut self,
        old: &std::path::Path,
        new: Option<&std::path::Path>,
        folder: bool,
        prepared: PreparedRelocation,
        cx: &mut Context<Self>,
    ) {
        if let Some(selected) = &self.ui.tree_active
            && (selected == old || (folder && selected.starts_with(old)))
        {
            self.ui.tree_active = new.map(|new| {
                if folder {
                    new.join(selected.strip_prefix(old).unwrap())
                } else {
                    new.to_owned()
                }
            });
        }
        let ratings = &mut self.ui.prefs.file_ratings;
        let mut moved = Vec::new();
        ratings.retain(|path, rating| {
            if path == old {
                moved.extend(new.map(|new| (new.to_owned(), *rating)));
                false
            } else if folder && let Ok(suffix) = path.strip_prefix(old) {
                moved.extend(new.map(|new| (new.join(suffix), *rating)));
                false
            } else {
                true
            }
        });
        ratings.extend(moved);
        self.ui.prefs.anchor_bookmarks.retain_mut(|entry| {
            let affected = entry.path == old || (folder && entry.path.starts_with(old));
            if affected {
                let Some(new) = new else {
                    return false;
                };
                entry.path = if folder {
                    new.join(entry.path.strip_prefix(old).unwrap())
                } else {
                    new.to_owned()
                };
            }
            true
        });
        if folder {
            self.ui.folders = self
                .ui
                .folders
                .iter()
                .filter_map(|path| {
                    if path == old {
                        new.map(std::path::Path::to_path_buf)
                    } else if let Ok(suffix) = path.strip_prefix(old) {
                        new.map(|parent| parent.join(suffix))
                    } else {
                        Some(path.clone())
                    }
                })
                .collect();
            self.ui.folders.sort();
            self.ui.folders.dedup();
            self.folder_revision += 1;
        }
        self.index = prepared.resolve(&self.index, old, new, folder);
        self.files = self.index.note_paths();
        self.sync_index_ui(cx);
    }
    /// Record bytes already written. Content refresh indexes them without a vault walk.
    pub(super) fn note_indexed_change(
        &mut self,
        path: PathBuf,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if inkstone_core::properties::parsed_pdf_source(&path).is_some() {
            return;
        }
        self.known_writes.insert(path, text);
        self.refresh_requested = true;
        self.refresh(window, cx);
    }
}

// Creation events (including Windows' CreateKind::Any) can describe an empty
// folder or an imported directory. Discover new files without reparsing notes
// whose contents did not change.
pub(super) fn refresh_created_index(
    vault: &Vault,
    previous: Arc<Index>,
    mut changed: std::collections::BTreeSet<PathBuf>,
) -> Result<(Arc<Index>, Vec<PathBuf>), VaultError> {
    let tree = vault.scan_tree()?;
    let files = tree.files;
    let notes: std::collections::BTreeSet<_> =
        files.iter().filter(|p| is_markdown(p)).cloned().collect();
    changed.retain(|p| notes.contains(p));
    changed.extend(
        notes
            .iter()
            .filter(|p| !previous.notes.contains_key(*p))
            .cloned(),
    );
    let removed = previous
        .notes
        .keys()
        .chain(previous.errors.keys())
        .any(|p| !notes.contains(p));
    if changed.is_empty() && !removed && files == previous.files {
        return Ok((previous, tree.folders));
    }
    let mut index = (*previous).clone();
    // Let the index remove missing notes through its normal update path so
    // path/alias lookup and backlinks cannot retain deleted entries.
    changed.extend(
        previous
            .notes
            .keys()
            .chain(previous.errors.keys())
            .filter(|p| !notes.contains(*p))
            .cloned(),
    );
    index.refresh_paths(vault, changed)?;
    index.files = files;
    Ok((Arc::new(index), tree.folders))
}

pub(super) fn make_tree<'a>(files: impl IntoIterator<Item = &'a std::path::Path>) -> Vec<TreeItem> {
    use std::collections::{BTreeMap, BTreeSet};
    let mut children: BTreeMap<PathBuf, BTreeSet<PathBuf>> = BTreeMap::new();
    for file in files {
        let mut path = PathBuf::new();
        for component in file.components() {
            let parent = path.clone();
            path.push(component);
            children.entry(parent).or_default().insert(path.clone());
        }
    }
    fn build(
        parent: &std::path::Path,
        children: &BTreeMap<PathBuf, BTreeSet<PathBuf>>,
    ) -> Vec<TreeItem> {
        children
            .get(parent)
            .into_iter()
            .flat_map(|items| items.iter())
            .map(|path| {
                TreeItem::new(
                    path.to_string_lossy().to_string(),
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string(),
                )
                .children(build(path, children))
            })
            .collect()
    }
    build(std::path::Path::new(""), &children)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use std::path::Path;

    #[test]
    fn targeted_refresh_reconciles_only_affected_or_unindexed_documents() {
        let mut index = Index::default();
        for name in ["a.md", "b.md", "c.md"] {
            index.update(name.into(), "body".into());
        }
        let mut batch = RefreshBatch {
            changed: [PathBuf::from("a.md")].into(),
            known: [(PathBuf::from("b.md"), "new".into())].into(),
            structure_changed: false,
            rescan: false,
        };
        for name in ["a.md", "b.md", "new.md"] {
            assert!(batch.affects(Path::new(name), &index));
        }
        assert!(!batch.affects(Path::new("c.md"), &index));
        batch.structure_changed = true;
        assert!(batch.affects(Path::new("c.md"), &index));
        batch.structure_changed = false;
        batch.rescan = true;
        assert!(batch.affects(Path::new("c.md"), &index));
    }

    #[gpui::test]
    fn refreshed_tabs_follow_moves_and_close_on_deletion(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let root =
            std::env::temp_dir().join(format!("inkstone-tab-relocation-{}", std::process::id()));
        std::fs::create_dir_all(root.join("folder")).unwrap();
        std::fs::write(root.join("a.md"), "original").unwrap();
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| w.load_vault(root.clone(), window, cx))
            .unwrap();
        cx.run_until_parked();
        let ids = handle
            .update(cx, |w, window, cx| {
                w.watcher = None;
                w.watch_events = None;
                w.add_tab("a.md".into(), Some("original".into()), false, window, cx);
                let ids = w.tabs.iter().map(|t| t.id).collect::<Vec<_>>();
                assert_eq!(ids.len(), 2);
                w.new_blank(window, cx);
                std::fs::rename(root.join("a.md"), root.join("folder/b.md")).unwrap();
                w.rescan = true;
                w.refresh(window, cx);
                ids
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                let blank = w
                    .tabs
                    .iter()
                    .position(|t| t.path.as_os_str().is_empty())
                    .unwrap();
                assert!(!w.tabs[blank].save.persistence.has_conflict());
                w.close_tab_at(blank, window, cx);
                assert_eq!(w.tabs.iter().map(|t| t.id).collect::<Vec<_>>(), ids);
                for tab in &w.tabs {
                    assert_eq!(tab.path, Path::new("folder/b.md"));
                    assert_eq!(tab.save.path.borrow().as_path(), tab.path);
                    assert!(!tab.save.persistence.has_conflict());
                }
                let editor = w.tabs[0].save.editor.clone();
                editor.update(cx, |editor, cx| editor.set_value("local edit", window, cx));
                w.document_changed(editor, window, cx);
                w.tabs[0].pinned = true;
                std::fs::remove_file(root.join("folder/b.md")).unwrap();
                w.rescan = true;
                w.refresh(window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, _| {
                assert!(w.tabs.is_empty());
                assert!(w.active.is_none());
                assert!(
                    w.vault
                        .as_ref()
                        .unwrap()
                        .recoveries()
                        .unwrap()
                        .iter()
                        .any(|entry| {
                            entry.record.relative == Path::new("folder/b.md")
                                && entry.record.draft == "local edit"
                        })
                );
                assert!(
                    w.ui.closed
                        .iter()
                        .all(|closed| closed.view.path != Path::new("folder/b.md"))
                );
                window.remove_window();
            })
            .unwrap();
        cx.run_until_parked();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn identical_additions_or_deletions_do_not_identify_a_move() {
        let mut before = Index::default();
        before.update("old.md".into(), "same".into());
        let mut after = Index::default();
        after.update("new.md".into(), "same".into());
        let old = Path::new("old.md");
        assert_eq!(moved_note(&before, &after, old), Some("new.md".into()));
        after.update("copy.md".into(), "same".into());
        assert_eq!(moved_note(&before, &after, old), None);
        after = Index::default();
        after.update("new.md".into(), "same".into());
        before.update("other.md".into(), "same".into());
        assert_eq!(moved_note(&before, &after, old), None);
    }

    #[gpui::test]
    fn failed_refresh_keeps_full_reconciliation_for_the_next_request(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let root =
            std::env::temp_dir().join(format!("inkstone-refresh-retry-{}", std::process::id()));
        let vault = root.join("vault");
        let unavailable = root.join("unavailable");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::write(vault.join("a.md"), "old a").unwrap();
        std::fs::write(vault.join("b.md"), "old b").unwrap();
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| w.load_vault(vault.clone(), window, cx))
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                w.watcher = None;
                w.watch_events = None;
                std::fs::write(vault.join("a.md"), "new a").unwrap();
                std::fs::rename(&vault, &unavailable).unwrap();
                w.rescan = true;
                w.refresh(window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                assert!(!w.refreshing);
                assert_eq!(w.index.notes[Path::new("a.md")].text, "old a");
                std::fs::rename(&unavailable, &vault).unwrap();
                std::fs::write(vault.join("b.md"), "new b").unwrap();
                // Only B produces the next event: the failed pass must not lose A.
                w.changed_paths.insert("b.md".into());
                w.refresh(window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, _| {
                assert_eq!(w.index.notes[Path::new("a.md")].text, "new a");
                assert_eq!(w.index.notes[Path::new("b.md")].text, "new b");
                assert!(!w.rescan);
                window.remove_window();
            })
            .unwrap();
        cx.run_until_parked();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui::test]
    fn overlapping_refresh_requests_keep_changes_for_the_next_pass(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let root = std::env::temp_dir().join(format!(
            "inkstone-overlapping-refresh-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.md"), "original").unwrap();
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| w.load_vault(root.clone(), window, cx))
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                w.watcher = None;
                w.watch_events = None;
                w.refresh(window, cx);
                assert!(w.refreshing);
                std::fs::write(root.join("a.md"), "latest").unwrap();
                std::fs::write(root.join("new.md"), "imported").unwrap();
                w.note_indexed_change("a.md".into(), "latest".into(), window, cx);
                w.changed_paths.insert("new.md".into());
                w.rescan = true;
                w.refresh(window, cx);
                assert!(
                    w.refresh_requested,
                    "overlapping refresh must remain queued"
                );
                assert_eq!(
                    w.known_writes.get(Path::new("a.md")).map(String::as_str),
                    Some("latest")
                );
                assert!(w.changed_paths.contains(Path::new("new.md")));
                assert!(w.rescan);
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, _| {
                assert!(!w.refreshing);
                assert!(!w.refresh_requested);
                assert_eq!(w.index.notes[Path::new("a.md")].text, "latest");
                assert_eq!(w.index.notes[Path::new("new.md")].text, "imported");
                assert_eq!(
                    w.tabs[0].save.persistence.baseline().as_deref(),
                    Some("latest")
                );
                window.remove_window();
            })
            .unwrap();
        cx.run_until_parked();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui::test]
    fn vault_switch_releases_old_refresh_and_defers_new_refreshes(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let root =
            std::env::temp_dir().join(format!("inkstone-refresh-switch-{}", std::process::id()));
        std::fs::create_dir_all(root.join("old")).unwrap();
        std::fs::create_dir_all(root.join("new")).unwrap();
        std::fs::write(root.join("old/old.md"), "original").unwrap();
        std::fs::write(root.join("new/new.md"), "new vault").unwrap();
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| {
                w.load_vault(root.join("old"), window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                w.watcher = None;
                w.watch_events = None;
                std::fs::write(root.join("old/old.md"), "external update").unwrap();
                w.changed_paths.insert("old.md".into());
                w.refresh(window, cx);
                assert!(w.refreshing);
                w.load_vault(root.join("missing"), window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                assert!(!w.loading);
                assert!(
                    !w.refreshing,
                    "stale completion must not leave refresh busy"
                );
                assert!(w.refresh_requested, "invalidated refresh must be retried");
                assert!(w.rescan);
                w.refresh(window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                assert_eq!(w.index.notes[Path::new("old.md")].text, "external update");
                assert_eq!(
                    w.tabs[0].save.persistence.baseline().as_deref(),
                    Some("external update")
                );
                w.load_vault(root.join("new"), window, cx);
                assert!(w.loading);
                w.refresh_requested = true;
                w.changed_paths.insert("old.md".into());
                w.refresh(window, cx);
                assert!(!w.refreshing, "must not refresh old vault during loading");
                assert!(w.refresh_requested);
                assert!(w.changed_paths.contains(Path::new("old.md")));
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, _| {
                assert!(!w.loading);
                assert!(!w.refreshing);
                assert_eq!(w.files, [PathBuf::from("new.md")]);
                assert!(!w.index.notes.contains_key(Path::new("old.md")));
                assert_eq!(w.index.notes[Path::new("new.md")].text, "new vault");
                w.watcher = None;
                w.watch_events = None;
                window.remove_window();
            })
            .unwrap();
        cx.run_until_parked();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui::test]
    fn index_refresh_updates_completions_in_every_duplicate_view(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let handle = cx.add_window(Workspace::new);
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                Arc::make_mut(&mut w.index).update("old-target.md".into(), String::new());
                for _ in 0..2 {
                    w.add_tab("source.md".into(), Some("[[".into()), false, window, cx);
                }
                w.index = Arc::new(Index::default());
                Arc::make_mut(&mut w.index).update("new-target.md".into(), String::new());
                w.sync_index_ui(cx);
            })
            .unwrap();
        cx.run_until_parked();
        for view in 0..2 {
            handle
                .update(cx, |w, window, cx| {
                    w.activate_tab(view, window, cx);
                    w.tabs[view]
                        .pane
                        .read(cx)
                        .editor
                        .clone()
                        .update(cx, |editor, cx| {
                            editor.focus(window, cx);
                            editor.set_selected_range(2..2, cx);
                            editor.request_completions(window, cx);
                        });
                })
                .unwrap();
            cx.run_until_parked();
            handle
                .update(cx, |w, _, cx| {
                    let editor = w.tabs[view].pane.read(cx).editor.read(cx);
                    let items = &editor.completion_menu_state().items;
                    assert!(
                        items.iter().any(|item| item.label == "new-target"),
                        "view {view} did not receive new completion targets: {items:?}"
                    );
                    assert!(!items.iter().any(|item| item.label == "old-target"));
                })
                .unwrap();
        }
        handle
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
    }

    #[test]
    fn prepared_relocation_installs_worker_result_and_preserves_newer_updates() {
        let mut index = Index::default();
        index.update("folder/a.md".into(), "A".into());
        index.update("other.md".into(), "old".into());
        let source = Arc::new(index);
        let old = Path::new("folder");
        let new = Some(Path::new("moved"));
        let prepared = PreparedRelocation::new(source.clone(), old, new, true);
        let worker_result = prepared.relocated.clone();
        let installed = prepared.resolve(&source, old, new, true);
        assert!(Arc::ptr_eq(&worker_result, &installed));
        assert!(!installed.notes.contains_key(Path::new("folder/a.md")));
        assert_eq!(installed.notes[Path::new("moved/a.md")].text, "A");

        let prepared = PreparedRelocation::new(source.clone(), old, new, true);
        let mut latest = (*source).clone();
        latest.update("other.md".into(), "newer external text".into());
        latest.update("added.md".into(), "new file".into());
        let installed = prepared.resolve(&Arc::new(latest), old, new, true);
        assert_eq!(
            installed.notes[Path::new("other.md")].text,
            "newer external text"
        );
        assert!(installed.notes.contains_key(Path::new("added.md")));
        assert!(installed.notes.contains_key(Path::new("moved/a.md")));

        let prepared = PreparedRelocation::new(installed.clone(), Path::new("moved"), None, true);
        let removed = prepared.resolve(&installed, Path::new("moved"), None, true);
        assert!(!removed.notes.contains_key(Path::new("moved/a.md")));
        assert_eq!(
            removed.notes[Path::new("other.md")].text,
            "newer external text"
        );
    }
}
