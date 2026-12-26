use super::*;
use inkstone_core::changes::{ApplyStatus, ChangeSet};

impl Workspace {
    pub(super) fn apply_shared_changes(
        &mut self,
        changes: ChangeSet,
        client: std::sync::Weak<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Task<Reply>, String> {
        let vault = self.vault.clone().ok_or("笔记库已关闭")?;
        self.flush_document_views(window, cx);
        // A single open document is changed through its existing undoable editor.
        if changes.changes.len() == 1 {
            let change = &changes.changes[0];
            if let Some(tab) = self.tabs.iter().find(|t| t.path == change.path) {
                if change.before.as_deref() != Some(tab.save.editor.read(cx).value().as_ref())
                    || tab.save.persistence.is_saving()
                    || tab.save.persistence.has_conflict()
                    || self.has_pending_input(tab.id, window, cx)
                    || self.file_writes.operation_active()
                {
                    return Err("笔记已变化或正在保存，请重新共享".into());
                }
                let editor = tab.save.editor.clone();
                editor.update(cx, |state, cx| state.replace_all(&change.after, window, cx));
                self.document_changed(editor, window, cx);
                return Ok(Task::ready(Ok(json!({"status":"in_editor"}))));
            }
        }
        for change in &changes.changes {
            if self.tabs.iter().filter(|t| t.path == change.path).any(|t| {
                t.save.persistence.is_dirty()
                    || t.save.persistence.is_saving()
                    || t.save.persistence.has_conflict()
                    || self.has_pending_input(t.id, window, cx)
                    || change.before.as_deref() != Some(t.save.editor.read(cx).value().as_ref())
            }) {
                return Err("目标笔记有未保存编辑、冲突或组词，请先处理后重新共享".into());
            }
        }
        let Some(ticket) = self.file_writes.try_begin_exclusive_operation() else {
            return Err("请等待现有文件操作或同步完成".into());
        };
        let generation = self.generation;
        let task = cx.background_executor().spawn(async move {
            // Dropping the connection or grant stops the batch between files.
            let report = changes.apply(&vault, || client.upgrade().is_none());
            (changes, report)
        });
        Ok(cx.spawn_in(window, async move |this, cx| {
            let (changes, report) = task.await;
            this.update_in(cx, |this, window, cx| {
                this.file_writes.finish(ticket);
                if this.generation != generation {
                    return Err("笔记库已切换".into());
                }
                this.flush_document_views(window, cx);
                for (change, (_, status)) in changes.changes.iter().zip(&report.files) {
                    if !matches!(status, ApplyStatus::Written) {
                        continue;
                    }
                    if let Some(tab) = this.tabs.iter().find(|t| t.path == change.path) {
                        let document = tab.save.clone();
                        let pending = this.has_pending_input(tab.id, window, cx);
                        if document.persistence.apply_reviewed_edit(
                            change.before.as_deref().unwrap_or_default(),
                            &change.after,
                            document.editor.read(cx).value().as_ref(),
                            pending,
                        ) {
                            document.editor.update(cx, |state, cx| {
                                state.replace_all(&change.after, window, cx)
                            });
                            this.document_changed(document.editor.clone(), window, cx);
                        }
                    }
                }
                let written = report
                    .files
                    .iter()
                    .filter(|(_, s)| matches!(s, ApplyStatus::Written))
                    .count();
                let message = format!(
                    "已写入 {written}/{} 篇；可在版本历史恢复",
                    report.files.len()
                );

                this.refresh_requested = true;
                this.rescan = true;
                this.notifications.publish(message);
                cx.notify();
                // Keep recovery paths and filesystem errors local.
                let files: Vec<_> = report
                    .files
                    .iter()
                    .map(|(path, status)| {
                        let state = match status {
                            ApplyStatus::Written => "written",
                            ApplyStatus::Conflict => "conflict",
                            ApplyStatus::Failed => "failed",
                            ApplyStatus::NotExecuted => "not_executed",
                        };
                        json!({"path":path,"status":state})
                    })
                    .collect();
                let status = if written == files.len() {
                    "written"
                } else {
                    "incomplete"
                };
                Ok(json!({"status":status,"files":files}))
            })
            .unwrap_or_else(|_| Err("窗口已关闭".into()))
        }))
    }
}
