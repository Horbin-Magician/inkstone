//! Workspace-owned, explicitly reviewed edits. Neither a client nor a saved
//! proposal can start a write without an action in the desktop UI.
use super::*;
use inkstone_core::changes::{ApplyReport, ApplyStatus, ChangeSet};
use inkstone_tools::Source;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

mod panels;
mod storage;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Pending,
    Applying,
    InEditor,
    Rejected,
    Interrupted,
    Written,
    Incomplete,
}

impl Status {
    fn label(self) -> &'static str {
        match self {
            Self::Pending => "待审阅",
            Self::Applying => "正在应用",
            Self::InEditor => "已应用到编辑器",
            Self::Rejected => "已拒绝",
            Self::Interrupted => "应用中断",
            Self::Written => "已写入",
            Self::Incomplete => "未全部写入",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Proposal {
    id: String,
    client: String,
    changes: ChangeSet,
    sources: Vec<Source>,
    previews: Vec<String>,
    status: Status,
    report: Option<ApplyReport>,
}

pub(super) struct Review {
    proposal: usize,
    file: usize,
    page: usize,
    lines: Option<Vec<String>>,
    _load: Task<()>,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) dialog: Option<Review>,
    root: Option<PathBuf>,
    generation: u64,
    proposals: Vec<Arc<Proposal>>,
    writer: storage::Writer,
    applying: Option<Arc<AtomicBool>>,
    error: String,
    persistence_error: bool,
    scroll: ScrollHandle,
}

impl State {
    pub(super) fn stale_source(&mut self) {
        self.error = "引用来源已变化，已打开当前版本，未沿用旧位置。".into();
    }

    pub(super) fn stage(
        &mut self,
        id: String,
        client: String,
        changes: ChangeSet,
        sources: Vec<Source>,
        previews: Vec<String>,
    ) -> Result<(), String> {
        if self.persistence_error || self.root.is_none() {
            return Err("审阅记录暂不可用，请检查墨砚中的提示".into());
        }
        // In particular, never supersede a checkpoint authorizing a disk write.
        if self.busy() {
            return Err("正在应用已有提案，请稍后提交".into());
        }
        let mut files = 0;
        let mut bytes = 0;
        for change in self
            .proposals
            .iter()
            .flat_map(|p| &p.changes.changes)
            .chain(&changes.changes)
        {
            files += 1;
            bytes += change.before.as_ref().map_or(0, String::len) + change.after.len();
        }
        if files > 200 || bytes > 64 * 1024 * 1024 {
            return Err("审阅列表已满，请先在墨砚处理并清除已完成的提案".into());
        }
        if self
            .proposals
            .iter()
            .filter(|p| p.status == Status::Pending)
            .flat_map(|p| &p.changes.changes)
            .any(|pending| changes.changes.iter().any(|c| c.path == pending.path))
        {
            return Err("目标已有待审阅提案，请先在墨砚中处理".into());
        }
        self.proposals.push(Arc::new(Proposal {
            id,
            client,
            changes,
            sources,
            previews,
            status: Status::Pending,
            report: None,
        }));
        self.scroll.set_offset(Point::default());
        self.persist();
        Ok(())
    }

    pub(super) fn status(&self, id: &str) -> inkstone_mcp::Reply {
        let item = self
            .proposals
            .iter()
            .find(|p| p.id == id)
            .ok_or("未找到提案，可能已清除")?;
        let written = item.report.as_ref().map(|r| {
            r.files
                .iter()
                .filter(|(_, s)| matches!(s, ApplyStatus::Written { .. }))
                .count()
        });
        Ok(
            serde_json::json!({"proposal_id":id,"status":item.status,"files":item.changes.changes.len(),"written":written}),
        )
    }

    fn matches(&self, workspace: &Workspace) -> bool {
        self.generation == workspace.generation
            && self.root.as_ref() == workspace.vault.as_ref().map(|v| &v.root)
    }

    fn busy(&self) -> bool {
        self.applying.is_some()
    }

    fn item_mut(&mut self, index: usize) -> &mut Proposal {
        Arc::make_mut(&mut self.proposals[index])
    }

    fn persist(&self) {
        if let Some(root) = &self.root
            && !self.persistence_error
        {
            self.writer
                .checkpoint(&app_dir(), root, self.proposals.clone());
        }
    }

    fn switch_vault(&mut self, root: Option<PathBuf>, generation: u64) {
        self.dialog = None;
        if let Some(cancel) = self.applying.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.error.clear();
        self.root = root;
        self.generation = generation;
        self.proposals.clear();
        self.persistence_error = false;
        self.scroll.set_offset(Point::default());
        if let Some(root) = &self.root {
            match self.writer.load(&app_dir(), root) {
                Ok(proposals) => self.proposals = proposals,
                Err(e) => {
                    self.error = format!("无法载入审阅记录：{e}");
                    self.persistence_error = true;
                }
            }
        }
    }
}

impl Workspace {
    pub(super) fn open_reviews(&mut self, cx: &mut Context<Self>) {
        self.poll_reviews(cx);
        self.ui.prefs.right_open = true;
        self.ui.focus_mode = false;
        self.ui.right_mode = 5;
        self.reviews.scroll.set_offset(Point::default());
        cx.notify();
    }

    pub(super) fn poll_reviews(&mut self, cx: &mut Context<Self>) {
        if !self.reviews.matches(self) {
            self.sharing.stop();
            let root = self.vault.as_ref().map(|v| v.root.clone());
            self.reviews.switch_vault(root, self.generation);
            cx.notify();
        }
        for error in self.reviews.writer.errors.try_iter() {
            self.reviews.error = error;
            cx.notify();
        }
    }
    fn apply_proposal(
        &mut self,
        proposal_index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.reviews.busy() || self.loading || !self.reviews.matches(self) {
            return;
        }
        if self.reviews.persistence_error {
            self.reviews.error = "审阅记录损坏，无法记录应用结果；请先修复审阅记录".into();
            cx.notify();
            return;
        }
        let Some(proposal) = self.reviews.proposals.get(proposal_index).cloned() else {
            return;
        };
        if proposal.status != Status::Pending {
            return;
        }
        let Some(vault) = self.vault.clone() else {
            return;
        };
        self.flush_document_views(window, cx);
        self.reviews.error.clear();
        let changes = proposal.changes.clone();
        drop(proposal);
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
                    self.reviews.error = "笔记已变化或正在保存，请重新生成预览".into();
                    cx.notify();
                    return;
                }
                let editor = tab.save.editor.clone();
                editor.update(cx, |state, cx| state.replace_all(&change.after, window, cx));
                self.document_changed(editor, window, cx);
                self.reviews.item_mut(proposal_index).status = Status::InEditor;
                self.reviews.persist();
                cx.notify();
                return;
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
                self.reviews.error = "目标笔记有未保存编辑、冲突或组词，请先处理后重新审阅".into();
                cx.notify();
                return;
            }
        }
        let Some(ticket) = self.file_writes.try_begin_exclusive_operation() else {
            self.reviews.error = "请等待现有文件操作或同步完成".into();
            cx.notify();
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.reviews.applying = Some(cancel.clone());
        self.reviews.item_mut(proposal_index).status = Status::Applying;
        let generation = self.generation;
        let root = vault.root.clone();
        let checkpoint =
            self.reviews
                .writer
                .checkpoint(&app_dir(), &root, self.reviews.proposals.clone());
        let task = cx.background_executor().spawn(async move {
            checkpoint
                .recv()
                .unwrap_or_else(|_| Err("审阅记录保存已中断".into()))
                .map(|_| {
                    let report = changes.apply(&vault, || cancel.load(Ordering::Relaxed));
                    (changes, report)
                })
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.file_writes.finish(ticket);
                if this.generation != generation || this.reviews.root.as_ref() != Some(&root) {
                    return;
                }
                this.reviews.applying = None;
                let (changes, report) = match result {
                    Ok(result) => result,
                    Err(error) => {
                        this.reviews.item_mut(proposal_index).status = Status::Pending;
                        this.reviews.error = error;
                        this.reviews.persist();
                        cx.notify();
                        return;
                    }
                };
                this.flush_document_views(window, cx);
                for (change, (_, status)) in changes.changes.iter().zip(&report.files) {
                    if !matches!(status, ApplyStatus::Written { .. }) {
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
                    .filter(|(_, s)| matches!(s, ApplyStatus::Written { .. }))
                    .count();
                let message = format!(
                    "已写入 {written}/{} 篇；可在版本历史恢复",
                    report.files.len()
                );
                let proposal = this.reviews.item_mut(proposal_index);
                proposal.status = if written == report.files.len() {
                    Status::Written
                } else {
                    Status::Incomplete
                };
                proposal.report = Some(report);
                this.refresh_requested = true;
                this.rescan = true;
                this.notifications.publish(message);
                this.reviews.persist();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn reveal_source(
        &mut self,
        source: Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if is_pdf(&source.path) && !source.parsed_pdf {
            self.pending_jump = None;
            self.open_note(source.path, window, cx);
            return;
        }
        let path = if source.parsed_pdf {
            inkstone_core::properties::parsed_markdown(&source.path)
        } else {
            source.path
        };
        self.pending_jump = Some((
            path.clone(),
            JumpTarget::Citation {
                range: source.range,
                hash: source.hash,
            },
        ));
        self.open_note(path, window, cx);
        self.apply_jump(window, cx);
        cx.notify();
    }
}
