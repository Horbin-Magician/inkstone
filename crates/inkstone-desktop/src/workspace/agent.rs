//! Workspace adapter: the agent can stage proposals, only this layer applies them.
use super::ui::{icon, tool};
use super::*;
use crate::theme::MIN_UI_FONT_SIZE;
use gpui_component::{
    Disableable, Sizable,
    button::{Button, ButtonVariants},
    input::{Enter, Textarea, TextareaState},
    menu::{DropdownMenu, PopupMenuItem},
    spinner::Spinner,
    text::TextView,
};
use inkstone_agent::{
    AgentEvent, AgentRun, RunState, Scope,
    provider::ModelConfig,
    runtime::{Cancel, RequestMode, RunRequest},
    storage::{self, Message, Proposal, ProposalStatus, Session, Settings},
    tools::Source,
};
use inkstone_core::changes::{ApplyReport, ApplyStatus};
use std::collections::BTreeMap;

type AgentSnapshot = (PathBuf, String, std::ops::Range<usize>);

const POLISH: &str = "请润色当前选区或笔记，保留原意，提出修改供我审阅。";
const SUMMARY: &str = "请总结当前资料或选区，列出要点并引用来源。";
const PROBE_OK: &str = "流式连接与工具参数测试通过";
const SCOPES: [(&str, &str); 4] = [
    ("file-text", "当前文件 / 选区"),
    ("folder", "指定文件夹"),
    ("list", "指定笔记或 PDF"),
    ("library", "整个笔记库"),
];
const SUGGESTIONS: [(&str, &str, &str); 4] = [
    ("file-text", "总结要点", SUMMARY),
    ("pencil", "润色文字", POLISH),
    (
        "list-checks",
        "提取待办",
        "请从当前资料或选区中提取待办事项，整理为任务列表。",
    ),
    (
        "quote",
        "解释概念",
        "请解释当前资料或选区中的关键概念，并引用相关来源。",
    ),
];

pub(super) struct Review {
    proposal: usize,
    file: usize,
    page: usize,
    lines: Option<Vec<String>>,
    _load: Task<()>,
}
pub(super) struct State {
    pub(super) review: Option<Review>,
    settings: Settings,
    secrets: BTreeMap<String, String>,
    fields: Vec<Entity<InputState>>,
    prompt: Entity<TextareaState>,
    scope_input: Entity<InputState>,
    scope: usize,
    mode: RequestMode,
    sessions: Vec<Arc<Session>>,
    selected: usize,
    root: Option<PathBuf>,
    generation: u64,
    run: Option<AgentRun>,
    stream_task: Option<Task<()>>,
    sequence: u64,
    applying: Option<Cancel>,
    show_tools: bool,
    error: String,
    persistence_error: bool,
    writer: storage::SessionWriter,
    last_checkpoint: std::time::Instant,
    scroll: ScrollHandle,
}
impl State {
    pub fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let settings = storage::read::<Settings>(&app_dir().join("agent-settings.json"));
        let secrets = storage::load_secrets(&app_dir());
        let error = settings
            .as_ref()
            .err()
            .or(secrets.as_ref().err())
            .map(ToString::to_string)
            .unwrap_or_default();
        let mut settings = settings.unwrap_or_default();
        if settings.models.is_empty() {
            settings.models.push(ModelConfig::default());
        }
        settings.selected = settings.selected.min(settings.models.len() - 1);
        let fields: Vec<_> = [
            "配置名称",
            "服务地址（含 /v1）",
            "模型名称",
            "API Key（本地明文保存）",
            "上下文容量",
            "输出上限",
            "排除目录，逗号分隔",
            "DeepSeek 联网 API Key（可选）",
        ]
        .into_iter()
        .map(|label| cx.new(|cx| InputState::new(window, cx).placeholder(label)))
        .collect();
        let prompt = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 10)
                .submit_on_enter(true)
                .placeholder("向 Agent 提问或描述任务")
        });
        let mut state = Self {
            review: None,
            settings,
            secrets: secrets.unwrap_or_default(),
            fields,
            prompt,
            scope_input: cx.new(|cx| {
                InputState::new(window, cx).placeholder("库内目录 / 笔记或 PDF 路径，逗号分隔")
            }),
            scope: 0,
            mode: RequestMode::Chat,
            sessions: vec![Arc::default()],
            selected: 0,
            root: None,
            generation: 0,
            run: None,
            stream_task: None,
            sequence: 0,
            applying: None,
            show_tools: false,
            writer: Default::default(),
            last_checkpoint: std::time::Instant::now(),
            persistence_error: false,
            error,
            scroll: ScrollHandle::new(),
        };
        state.fields[3].update(cx, |s, cx| s.set_masked(true, window, cx));
        state.fields[7].update(cx, |s, cx| s.set_masked(true, window, cx));
        state.fill_fields(window, cx);
        state
    }
    pub(super) fn stale_source(&mut self) {
        self.error = "引用来源已变化；打开当前版本，不再使用旧位置".into();
    }
    fn fill_fields(&mut self, window: &mut Window, cx: &mut Context<Workspace>) {
        let model = &self.settings.models[self.settings.selected];
        let values = [
            model.name.clone(),
            model.base_url.clone(),
            model.model.clone(),
            self.secrets.get(&model.id).cloned().unwrap_or_default(),
            model.context_tokens.to_string(),
            model.output_tokens.to_string(),
            self.settings
                .excluded
                .iter()
                .map(|p| p.to_string_lossy())
                .collect::<Vec<_>>()
                .join(","),
            self.secrets
                .get(inkstone_agent::web::SECRET_ID)
                .cloned()
                .unwrap_or_default(),
        ];
        for (field, value) in self.fields.iter().zip(values) {
            field.update(cx, |s, cx| s.set_value(value, window, cx));
        }
    }
    fn session(&self) -> &Session {
        &self.sessions[self.selected]
    }
    fn session_mut(&mut self) -> &mut Session {
        Arc::make_mut(&mut self.sessions[self.selected])
    }
    fn busy(&self) -> bool {
        self.run.is_some() || self.applying.is_some()
    }
    fn persist(&mut self) {
        if self.persistence_error {
            return;
        }
        if let Some(root) = &self.root {
            self.writer
                .checkpoint(&app_dir(), root, self.sessions.clone());
        }
        self.last_checkpoint = std::time::Instant::now();
    }
}
impl Workspace {
    pub(super) fn open_agent(
        &mut self,
        command: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ui.prefs.right_open = true;
        self.ui.focus_mode = false;
        self.ui.right_mode = 5;
        let prompt = match command {
            113 => POLISH,
            114 => SUMMARY,
            _ => "",
        };
        if !prompt.is_empty() {
            self.agent
                .prompt
                .update(cx, |s, cx| s.set_value(prompt, window, cx));
        }
        window.focus(&self.agent.prompt.focus_handle(cx), cx);
        cx.notify();
    }
    pub(super) fn poll_agent(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let root = self.vault.as_ref().map(|v| v.root.clone());
        let mut changed = self.agent.switch_vault(root, self.generation);
        for error in self.agent.writer.errors.try_iter() {
            self.agent.error = error;
            changed = true;
        }
        if self.agent.poll_run() {
            changed = true;
            // Follow streamed output unless the reader has scrolled up.
            let scroll = &self.agent.scroll;
            if scroll.offset().y + scroll.max_offset().y <= px(48.) {
                scroll.scroll_to_bottom();
            }
        }
        if changed {
            cx.notify();
        }
    }
    fn agent_save_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let values: Vec<_> = self
            .agent
            .fields
            .iter()
            .map(|f| f.read(cx).value().to_string())
            .collect();
        let old = &self.agent.settings.models[self.agent.settings.selected];
        let config = ModelConfig {
            id: old.id.clone(),
            name: values[0].trim().into(),
            base_url: values[1].trim().into(),
            model: values[2].trim().into(),
            context_tokens: values[4].parse().unwrap_or(0),
            output_tokens: values[5].parse().unwrap_or(0),
        };
        let excluded: Vec<PathBuf> = values[6]
            .split(',')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .collect();
        if let Err(error) = config
            .validate()
            .and_then(|_| storage::check_exclusions(&excluded))
        {
            self.agent.error = error.to_string();
            cx.notify();
            return false;
        }
        self.agent.settings.models[self.agent.settings.selected] = config.clone();
        self.agent.settings.excluded = excluded;
        self.agent
            .secrets
            .insert(config.id, values[3].trim().to_owned());
        self.agent.secrets.insert(
            inkstone_agent::web::SECRET_ID.into(),
            values[7].trim().to_owned(),
        );
        let result = storage::save_secrets(&app_dir(), &self.agent.secrets).and_then(|_| {
            storage::write(&app_dir().join("agent-settings.json"), &self.agent.settings)
        });
        match result {
            Ok(()) => {
                self.agent.error.clear();
                self.agent.fill_fields(window, cx);
                cx.notify();
                true
            }
            Err(error) => {
                self.agent.error = error.to_string();
                cx.notify();
                false
            }
        }
    }
    fn agent_current_path(&self, cx: &Context<Self>) -> Option<PathBuf> {
        if let Some(pane) = self.current_pane() {
            let path = &pane.read(cx).current_path;
            return Some(
                inkstone_core::properties::parsed_pdf_source(path).unwrap_or_else(|| path.clone()),
            );
        }
        self.active
            .and_then(|index| self.tabs.get(index))
            .filter(|tab| is_pdf(&tab.path))
            .map(|tab| tab.path.clone())
    }
    fn agent_snapshot(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<AgentSnapshot>, String> {
        let Some(pane) = self.current_pane() else {
            return Ok(None);
        };
        let (path, input) = {
            let pane = pane.read(cx);
            (pane.current_path.clone(), pane.editor.clone())
        };
        if input.read(cx).is_composing()
            || self
                .tabs
                .iter()
                .filter(|t| t.path == path)
                .any(|t| self.has_pending_input(t.id, window, cx))
        {
            return Err("请先完成中文组词再发送".into());
        }
        let editor = input.read(cx);
        let text = editor.value().to_string();
        let selection = editor.selected_range();
        let range = if self.agent.scope == 0 && !selection.is_empty() {
            selection
        } else {
            0..text.len()
        };
        Ok(Some((path, text, range)))
    }
    fn agent_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.poll_agent(window, cx);
        if self.agent.busy() {
            return;
        }
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let prompt = self.agent.prompt.read(cx).value().to_string();
        if prompt.trim().is_empty() {
            return;
        }
        let config = self.agent.settings.models[self.agent.settings.selected].clone();
        if let Err(error) = config.validate() {
            self.agent.error = error.to_string();
            self.open_agent_settings(window, cx);
            cx.notify();
            return;
        }
        self.flush_document_views(window, cx);
        let snapshot = if self.agent.mode == RequestMode::Probe {
            None
        } else {
            match self.agent_snapshot(window, cx) {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    self.agent.error = error;
                    cx.notify();
                    return;
                }
            }
        };
        let current_path = self.agent_current_path(cx);
        let input = self.agent.scope_input.read(cx).value();
        let scope = match if self.agent.mode == RequestMode::Probe {
            3
        } else {
            self.agent.scope
        } {
            0 => match &current_path {
                Some(path) => Scope::Notes(vec![path.clone()]),
                None => {
                    self.agent.error = "请打开 Markdown 笔记或 PDF，或选择文件夹 / 全库范围".into();
                    cx.notify();
                    return;
                }
            },
            1 => Scope::Folder(PathBuf::from(input.trim())),
            2 => Scope::Notes(
                input
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
                    .collect(),
            ),
            _ => Scope::Vault,
        };
        let selection = if self.agent.scope == 0 && self.agent.mode != RequestMode::Probe {
            self.current_pane().and_then(|pane| {
                let range = pane.read(cx).editor.read(cx).selected_range();
                snapshot.as_ref().and_then(|(path, text, _)| {
                    (!range.is_empty()).then_some((path.as_path(), range, text.as_str()))
                })
            })
        } else {
            None
        };
        let excluded = self.agent.settings.excluded.clone();
        let history = self
            .agent
            .session_mut()
            .history_messages(&scope, &excluded, selection);
        let session = self.agent.session_mut();
        if session.messages.is_empty() {
            session.title = prompt.chars().take(24).collect();
        }
        session.messages.push(Message {
            requests: vec![],
            role: "user".into(),
            text: prompt.clone(),
        });
        session.messages.push(Message {
            requests: vec![],
            role: "assistant".into(),
            text: String::new(),
        });
        session.state = RunState::Preparing;
        session.usage = None;
        self.agent.error.clear();
        self.agent.sequence = self.agent.sequence.wrapping_add(1);
        // Use a timestamp for source IDs so reopened sessions cannot reuse citations.
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros() as u64;
        let key = self
            .agent
            .secrets
            .get(&config.id)
            .cloned()
            .unwrap_or_default();
        self.agent.run = Some(AgentRun::spawn(RunRequest {
            mode: self.agent.mode,
            id,
            generation: self.generation,
            vault,
            config,
            key,
            web_key: self
                .agent
                .secrets
                .get(inkstone_agent::web::SECRET_ID)
                .cloned()
                .unwrap_or_default(),
            scope,
            excluded: self.agent.settings.excluded.clone(),
            snapshot,
            current_path,
            history,
            prompt,
        }));
        self.agent.stream_task = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let keep = this
                    .update_in(cx, |this, w, cx| {
                        if this.agent.run.as_ref().is_none_or(|run| run.id != id) {
                            return false;
                        }
                        this.poll_agent(w, cx);
                        this.agent.run.is_some()
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
        self.agent
            .prompt
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.agent.scroll.scroll_to_bottom();
        self.agent.persist();
        cx.notify();
    }
    fn agent_stop(&mut self, cx: &mut Context<Self>) {
        if let Some(run) = &self.agent.run {
            run.cancel.cancel();
        }
        if let Some(cancel) = &self.agent.applying {
            cancel.cancel();
        }
        cx.notify();
    }
    fn agent_new_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.agent.busy() {
            return;
        }
        self.agent.review = None;
        // Reuse an untouched session instead of piling up empty entries.
        if !self.agent.session().messages.is_empty() {
            self.agent.sessions.push(Arc::default());
            self.agent.selected = self.agent.sessions.len() - 1;
            self.agent.persist();
        }
        self.agent.error.clear();
        window.focus(&self.agent.prompt.focus_handle(cx), cx);
        cx.notify();
    }
    fn agent_select_session(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.agent.busy() || index >= self.agent.sessions.len() {
            return;
        }
        self.agent.review = None;
        self.agent.selected = index;
        self.agent.error.clear();
        self.agent.scroll.scroll_to_bottom();
        cx.notify();
    }
    fn agent_delete_session(&mut self, cx: &mut Context<Self>) {
        if self.agent.busy() {
            return;
        }
        self.agent.review = None;
        self.agent.sessions.remove(self.agent.selected);
        if self.agent.sessions.is_empty() {
            self.agent.sessions.push(Arc::default());
        }
        self.agent.selected = self.agent.sessions.len() - 1;
        self.agent.persist();
        cx.notify();
    }
    fn agent_select_model(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.agent.busy() || index >= self.agent.settings.models.len() {
            return;
        }
        self.agent.settings.selected = index;
        self.agent.fill_fields(window, cx);
        cx.notify();
    }
    fn agent_suggest(&mut self, prompt: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.agent
            .prompt
            .update(cx, |s, cx| s.set_value(prompt, window, cx));
        window.focus(&self.agent.prompt.focus_handle(cx), cx);
        cx.notify();
    }
    fn agent_apply(&mut self, proposal_index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.agent.busy() {
            return;
        }
        if self.agent.persistence_error {
            self.agent.error = "会话文件损坏，无法记录应用结果；请先修复会话存储".into();
            cx.notify();
            return;
        }
        let Some(proposal) = self.agent.session().proposals.get(proposal_index).cloned() else {
            return;
        };
        if proposal.status != ProposalStatus::Pending {
            return;
        }
        let Some(vault) = self.vault.clone() else {
            return;
        };
        self.flush_document_views(window, cx);
        let changes = proposal.changes;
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
                    self.agent.error = "笔记已变化或正在保存，请重新生成预览".into();
                    cx.notify();
                    return;
                }
                let editor = tab.save.editor.clone();
                editor.update(cx, |state, cx| state.replace_all(&change.after, window, cx));
                self.document_changed(editor, window, cx);
                self.agent.session_mut().proposals[proposal_index].status =
                    ProposalStatus::InEditor;
                self.agent.session_mut().state = RunState::Completed;
                self.agent.persist();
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
                self.agent.error = "目标笔记有未保存编辑、冲突或组词，请先处理后重新审阅".into();
                cx.notify();
                return;
            }
        }
        let Some(ticket) = self.file_writes.try_begin_exclusive_operation() else {
            self.agent.error = "请等待现有文件操作或同步完成".into();
            cx.notify();
            return;
        };
        let cancel = Cancel::default();
        self.agent.applying = Some(cancel.clone());
        self.agent.session_mut().state = RunState::Applying;
        self.agent.session_mut().proposals[proposal_index].status = ProposalStatus::Applying;
        let session_id = self.agent.session().id.clone();
        let generation = self.generation;
        let root = vault.root.clone();
        let checkpoint =
            self.agent
                .writer
                .checkpoint(&app_dir(), &root, self.agent.sessions.clone());
        let task = cx.background_executor().spawn(async move {
            checkpoint
                .recv()
                .unwrap_or_else(|_| Err("会话保存已中断".into()))
                .map(|_| {
                    let report = changes.apply(&vault, || cancel.cancelled());
                    (changes, report)
                })
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.file_writes.finish(ticket);
                if this.generation != generation || this.agent.root.as_ref() != Some(&root) {
                    return;
                }
                this.agent.applying = None;
                let (changes, report) = match result {
                    Ok(result) => result,
                    Err(error) => {
                        let session = this.agent.session_mut();
                        session.state = RunState::AwaitingReview;
                        session.proposals[proposal_index].status = ProposalStatus::Pending;
                        this.agent.error = error;
                        this.agent.persist();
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
                if let Some(session) = this.agent.sessions.iter_mut().find(|s| s.id == session_id) {
                    let session = Arc::make_mut(session);
                    session.state = if written == report.files.len() {
                        RunState::Completed
                    } else {
                        RunState::Failed
                    };
                    if let Some(proposal) = session.proposals.get_mut(proposal_index) {
                        proposal.status = ProposalStatus::Summary(message.clone());
                        proposal.report = Some(report);
                    }
                }
                this.refresh_requested = true;
                this.rescan = true;
                this.notifications.publish(message);
                this.agent.persist();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn agent_source(&mut self, source: Source, window: &mut Window, cx: &mut Context<Self>) {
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
    fn agent_test_model(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.agent_save_settings(window, cx) || self.agent.busy() {
            return;
        }
        self.agent.prompt.update(cx, |s, cx| {
            s.set_value(
                "测试模型连接、流式回复与工具调用能力（不读取笔记）。",
                window,
                cx,
            )
        });
        self.agent.mode = RequestMode::Probe;
        self.agent_send(window, cx);
        self.agent.mode = RequestMode::Chat;
    }
    fn open_agent_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ui.settings = true;
        self.select_settings_tab(10, window, cx);
        window.focus(&self.ui.modal_focus, cx);
    }
}

mod controller;
mod panels;
#[cfg(test)]
mod tests;
