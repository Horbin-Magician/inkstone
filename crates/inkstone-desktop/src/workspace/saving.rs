//! Save scheduling, recovery journaling, and conflict copies.

use super::*;

impl Workspace {
    pub(super) fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_writes.operation_active() {
            return;
        }
        self.flush_document_views(window, cx);
        for tab in &mut self.tabs {
            tab.save.persistence.retry();
        }
        self.save_pending(window, cx);
    }
    pub(super) fn save_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_pending_note(None, window, cx);
    }
    pub(super) fn save_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.active.and_then(|index| self.tabs.get(index))
            && tab.preview.is_none()
            && !tab.path.as_os_str().is_empty()
        {
            self.save_one(tab.id, window, cx);
        }
    }
    pub(super) fn save_one(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_writes.operation_active() || self.has_pending_input(id, window, cx) {
            return;
        }
        self.flush_document_views(window, cx);
        if let Some(tab) = self.tabs.iter().find(|t| t.id == id) {
            tab.save.persistence.retry();
            self.save_pending_note(Some(id), window, cx);
        }
    }
    pub(super) fn save_pending_note(
        &mut self,
        only: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_writes.operation_active() {
            return;
        }
        let Some(vault) = self.vault.clone() else {
            return;
        };
        for tab in self
            .tabs
            .iter_mut()
            .filter(|tab| tab.preview.is_none() && only.is_none_or(|id| tab.id == id))
        {
            let editor = tab.save.editor.clone();
            if editor.update(cx, |state, cx| {
                state.marked_text_range(window, cx).is_some()
            }) {
                continue;
            }
            if tab.save.persistence.is_dirty()
                && (tab.save.persistence.has_conflict() || tab.save.persistence.error().is_some())
            {
                let text = tab.save.text_snapshot(cx).to_string();
                if tab.save.persistence.begin_journal(&text) {
                    let vault = vault.clone();
                    let path = tab.save.path.borrow().clone();
                    let baseline = tab.save.persistence.baseline().clone();
                    let save = tab.save.clone();
                    let generation = self.generation;
                    let task = cx
                        .background_executor()
                        .spawn(async move { vault.journal(&path, baseline.as_deref(), &text) });
                    cx.spawn(async move |this, cx| {
                        if let Err(error) = task.await {
                            let _ = this.update(cx, |this, cx| {
                                if let Some(tab) = this
                                    .tabs
                                    .iter_mut()
                                    .find(|t| std::rc::Rc::ptr_eq(&t.save, &save))
                                {
                                    tab.save.persistence.journal_failed();
                                }
                                if this.generation != generation {
                                    return;
                                }
                                this.notifications
                                    .publish(format!("恢复副本写入失败：{error}"));
                                cx.notify();
                            });
                        }
                    })
                    .detach();
                }
            }
            if !tab.save.persistence.begin() {
                continue;
            }
            let generation = self.generation;
            let save = tab.save.clone();
            let path = tab.save.path.borrow().clone();
            let baseline = tab.save.persistence.baseline().clone();
            let text = tab.save.text_snapshot(cx).to_string();
            let vault = vault.clone();
            let draft = save.draft.borrow().as_ref().map(|state| state.io.clone());
            let created = baseline.is_none();
            let job = super::save_coordinator::SaveJob::new(vault, path, baseline, text, draft);
            // Independent document saves may overlap, but exclusive operations
            // must wait for the worker even if the originating view disappears.
            let ticket = self.file_writes.begin();
            let task = cx.background_executor().spawn(async move { job.run() });
            cx.spawn_in(window, async move |this, cx| {
                let super::save_coordinator::SaveOutcome {
                    result,
                    previous_revision,
                    saved_revision,
                    cleanup_error: cleanup,
                } = task.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.file_writes.finish(ticket);
                    if this.generation != generation {
                        return;
                    }
                    if created {
                        this.file_history
                            .created(&save.path.borrow(), false, saved_revision);
                    } else if let (Some(before), Some(after)) = (previous_revision, saved_revision)
                    {
                        this.file_history.replaced(&before, &after);
                    }
                    let saved = {
                        let Some(tab) = this
                            .tabs
                            .iter_mut()
                            .find(|t| std::rc::Rc::ptr_eq(&t.save, &save))
                        else {
                            return;
                        };
                        match result {
                            Ok(receipt) => {
                                if let Some(draft) = tab.save.draft.borrow_mut().as_mut() {
                                    draft.completed =
                                        if cleanup.is_none() { Some(None) } else { None };
                                }
                                if let Some(error) = cleanup {
                                    this.notifications
                                        .publish(format!("正文已保存，草稿清理将重试：{error}"));
                                }
                                let saved_path = tab.path.clone();
                                let saved_text = receipt.text.clone();
                                tab.save
                                    .persistence
                                    .saved(receipt.text, tab.save.text_snapshot(cx).as_ref());
                                if !this.files.contains(&tab.path) {
                                    this.files.push(tab.path.clone());
                                    this.files.sort();
                                }
                                Some((saved_path, saved_text))
                            }
                            Err(error) => {
                                this.notifications.publish(error.to_string());
                                tab.save.persistence.failed(
                                    matches!(
                                        error,
                                        VaultError::Conflict { .. }
                                            | VaultError::RaceConflict { .. }
                                    ),
                                    this.notifications.text().to_owned(),
                                );
                                None
                            }
                        }
                    };
                    if let Some((path, text)) = saved {
                        this.note_indexed_change(path, text, window, cx);
                        this.schedule_auto_sync(true);
                    }
                    this.finish_pending_closes(window, cx);
                    this.finish_pending_navigation(window, cx);
                    cx.notify();
                });
            })
            .detach();
        }
    }
    pub(super) fn save_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_writes.operation_active() || self.vault.is_none() {
            self.notifications
                .publish("请等待文件操作完成后再另存。".into());
            cx.notify();
            return;
        }
        if self
            .active
            .and_then(|i| self.tabs.get(i))
            .is_some_and(|t| t.preview.is_some())
        {
            return;
        }
        let Some(id) = self.active.and_then(|i| self.tabs.get(i)).map(|tab| tab.id) else {
            return;
        };
        if self.has_pending_input(id, window, cx) {
            self.notifications
                .publish("请完成当前编辑后再另存。".into());
            cx.notify();
            return;
        }
        self.document_view_changed(id, window, cx);
        self.sync_from_split(window, cx);
        let tab = self.tabs.iter().find(|tab| tab.id == id).unwrap();
        if tab.save.persistence.is_saving() {
            return;
        }
        let document = tab.save.clone();
        let mut path = document.path.borrow().clone();
        let stem = inkstone_core::properties::copy_stem(&tab.path);
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        path.set_file_name(format!("{stem}-副本-{timestamp}.md"));
        self.relocate_document(&document, path);
        document.persistence.prepare_copy();
        self.sync_reference_contexts(cx);
        self.save_one(id, window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[gpui::test]
    fn current_save_and_copy_leave_other_drafts_untouched(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        std::fs::create_dir(&root).unwrap();
        let vault = Vault::open(&root, dir.path().join("recovery")).unwrap();
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| {
                w.vault = Some(vault);
                w.add_tab("other.md".into(), None, true, window, cx);
                w.add_tab("current.md".into(), None, true, window, cx);
                w.execute_command(4, window, cx);
                assert!(!w.file_writes.can_start_exclusive_operation());
            })
            .unwrap();
        cx.run_until_parked();
        assert!(root.join("current.md").exists());
        assert!(!root.join("other.md").exists());
        let copy = handle
            .update(cx, |w, window, cx| {
                assert!(w.file_writes.can_start_exclusive_operation());
                let ticket = w.file_writes.begin_operation();
                w.save_copy(window, cx);
                assert_eq!(w.tabs[1].path, PathBuf::from("current.md"));
                w.file_writes.finish(ticket);
                w.save_copy(window, cx);
                w.tabs[1].path.clone()
            })
            .unwrap();
        cx.run_until_parked();
        assert_ne!(copy, PathBuf::from("current.md"));
        assert!(root.join(copy).exists());
        assert!(!root.join("other.md").exists());
        handle
            .update(cx, |w, window, cx| w.execute_command(117, window, cx))
            .unwrap();
        cx.run_until_parked();
        assert!(root.join("other.md").exists());
    }

    #[gpui::test]
    fn recovery_write_failure_respects_workspace_generation(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for switch_generation in [false, true] {
            let temp = std::env::temp_dir().join(format!(
                "inkstone-journal-generation-{}-{switch_generation}",
                std::process::id()
            ));
            std::fs::create_dir_all(temp.join("vault")).unwrap();
            let mut vault = Vault::open(temp.join("vault"), temp.join("recovery")).unwrap();
            let invalid = temp.join("not-a-directory");
            std::fs::write(&invalid, b"preserve").unwrap();
            vault.recovery_dir = invalid.clone();
            let handle = cx.add_window(Workspace::new);
            handle
                .update(cx, |w, window, cx| {
                    w.vault = Some(vault);
                    w.add_tab("note.md".into(), Some("draft".into()), false, window, cx);
                    w.tabs[0].save.persistence.preserve_external_change();
                    w.save_pending(window, cx);
                    if switch_generation {
                        w.generation += 1;
                    }
                    w.notifications.publish("current workspace status".into());
                })
                .unwrap();
            cx.run_until_parked();
            handle
                .update(cx, |w, _, _| {
                    if switch_generation {
                        assert_eq!(w.notifications.text(), "current workspace status");
                    } else {
                        assert!(w.notifications.text().contains("恢复副本写入失败"));
                    }
                    assert!(w.tabs[0].save.persistence.begin_journal("draft"));
                    assert!(w.tabs[0].save.persistence.has_conflict());
                })
                .unwrap();
            assert_eq!(std::fs::read(invalid).unwrap(), b"preserve");
            std::fs::remove_dir_all(temp).unwrap();
        }
    }
}
