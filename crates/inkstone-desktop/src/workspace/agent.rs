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
        if self.agent.root != root || self.agent.generation != self.generation {
            self.agent.review = None;
            self.agent.run.take();
            if let Some(cancel) = self.agent.applying.take() {
                cancel.cancel();
            }
            if matches!(
                self.agent.session().state,
                RunState::Preparing | RunState::Requesting | RunState::Reading | RunState::Applying
            ) {
                self.agent.session_mut().state = RunState::Interrupted;
            }
            self.agent.persist();
            self.agent.root = root.clone();
            self.agent.generation = self.generation;
            self.agent.selected = 0;
            self.agent.scope = 0;
            match root
                .as_ref()
                .map(|root| self.agent.writer.load(&app_dir(), root))
                .transpose()
            {
                Ok(sessions) => {
                    self.agent.sessions = sessions.unwrap_or_default();
                    self.agent.persistence_error = false;
                }
                Err(error) => {
                    self.agent.sessions.clear();
                    self.agent.error = error.to_string();
                    self.agent.persistence_error = true;
                }
            }
            if self.agent.sessions.is_empty() {
                self.agent.sessions.push(Arc::default());
            }
            cx.notify();
        }
        for error in self.agent.writer.errors.try_iter() {
            self.agent.error = error;
        }
        let mut events = vec![];
        let mut finished = false;
        if let Some(run) = &self.agent.run {
            if run.generation != self.generation || Some(&run.vault) != self.agent.root.as_ref() {
                run.cancel.cancel();
                finished = true;
            } else if run.cancel.cancelled() {
                events.push(AgentEvent::State(RunState::Cancelled));
                finished = true;
            } else {
                for _ in 0..128 {
                    match run.events.try_recv() {
                        Ok(AgentEvent::Finished) => {
                            finished = true;
                            break;
                        }
                        Ok(event) => events.push(event),
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            finished = true;
                            break;
                        }
                    }
                }
            }
        }
        let changed = !events.is_empty() || finished;
        for event in events {
            match event {
                AgentEvent::State(state) => {
                    if state == RunState::Requesting {
                        self.agent.session_mut().usage = None;
                    }
                    self.agent.session_mut().state = state;
                }
                AgentEvent::Text(text) => {
                    if let Some(message) = self.agent.session_mut().messages.last_mut() {
                        message.text.push_str(&text);
                    }
                }
                AgentEvent::Tool { name, result } => {
                    self.agent.session_mut().tools.push((name, result))
                }
                AgentEvent::Sources(sources) => {
                    let session = self.agent.session_mut();
                    for source in sources {
                        if !session.sources.iter().any(|s| s.id == source.id) {
                            session.sources.push(source);
                        }
                    }
                }
                AgentEvent::Proposal(changes, previews) => {
                    self.agent.session_mut().proposals.push(Proposal {
                        previews,
                        changes,
                        status: ProposalStatus::Pending,
                        report: None,
                    })
                }
                AgentEvent::Usage(usage) => {
                    if let Some(reply) = self.agent.session_mut().messages.last_mut() {
                        reply.requests.push(usage);
                    }
                }
                AgentEvent::Error(error) => self.agent.error = error,
                AgentEvent::Probe => self.agent.error = PROBE_OK.into(),
                AgentEvent::Finished => (),
            }
        }
        if finished {
            if matches!(
                self.agent.session().state,
                RunState::Preparing | RunState::Requesting | RunState::Reading
            ) {
                self.agent.session_mut().state = RunState::Interrupted;
                self.agent.error = "执行已中断；保留现有输出，不自动重发请求".into();
            }
            self.agent.run.take();
            self.agent.persist();
        }
        if changed {
            if self.agent.last_checkpoint.elapsed() >= Duration::from_secs(1) {
                self.agent.persist();
            }
            // Follow streamed output unless the reader has scrolled up.
            let scroll = &self.agent.scroll;
            if scroll.offset().y + scroll.max_offset().y <= px(48.) {
                scroll.scroll_to_bottom();
            }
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

    pub(super) fn agent_settings_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.agent.busy();
        let mut rows = vec![
            self.settings_row(
                "agent-current-config",
                "当前配置",
                "切换要编辑和使用的模型配置。",
                self.agent_model_menu(
                    Button::new("agent-settings-model")
                        .h(px(32.))
                        .disabled(busy)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(self.agent_model_name())
                                .child(icon("chevrons-up-down")),
                        ),
                    false,
                    cx,
                ),
                false,
                16.,
            ),
        ];
        for (i, (id, title, description)) in [
            ("agent-config-name", "配置名称", "用于区分多个模型配置。"),
            (
                "agent-config-url",
                "服务地址",
                "模型服务的 API 基础地址，包含 /v1。",
            ),
            ("agent-config-model", "模型", "需要支持流式回复与工具调用。"),
            (
                "agent-config-key",
                "API Key",
                "密钥在本机以明文独立保存，不随笔记同步。",
            ),
            (
                "agent-config-context",
                "上下文容量",
                "单位为 token，包含输入与输出。",
            ),
            (
                "agent-config-output",
                "输出上限",
                "每次请求的最大输出 token，包含推理 token。",
            ),
            (
                "agent-config-excluded",
                "排除目录",
                "库内相对路径，以逗号分隔；对所有范围生效。",
            ),
            (
                "agent-web-key",
                "DeepSeek 联网 API Key",
                "用于网页搜索与读取，所有模型共用；留空时仅 DeepSeek 官方模型复用模型密钥。按调用计费，密钥在本机独立保存。",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            rows.push(self.settings_row(
                id,
                title,
                description,
                Input::new(&self.agent.fields[i]).w(px(320.)).disabled(busy),
                true,
                16.,
            ));
        }
        let actions = self
            .settings_target("agent-actions", div())
            .flex()
            .flex_wrap()
            .gap_2()
            .child(
                Button::new("agent-save-config")
                    .primary()
                    .label("保存配置")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.agent_save_settings(w, cx);
                    })),
            )
            .child(
                Button::new("agent-test-config")
                    .label("测试连接与工具")
                    .disabled(busy || self.vault.is_none())
                    .on_click(cx.listener(|this, _, w, cx| this.agent_test_model(w, cx))),
            )
            .child(
                Button::new("agent-add-config")
                    .label("新增配置")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.agent.settings.models.push(ModelConfig {
                            id: Session::default().id,
                            ..Default::default()
                        });
                        this.agent.settings.selected = this.agent.settings.models.len() - 1;
                        this.agent.fill_fields(w, cx);
                        cx.notify();
                    })),
            );
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(self.settings_nav(cx))
            .child(
                self.settings_content()
                    .gap_2()
                    .child(self.settings_title("Agent"))
                    .child(self.settings_group("模型与权限", rows))
                    .child(
                        div()
                            .w_full()
                            .max_w(px(700.))
                            .mx_auto()
                            .px_4()
                            .child(actions),
                    )
                    .when(busy, |panel| panel.child("Agent 正在运行，请稍候。"))
                    .when(!self.agent.error.is_empty(), |panel| {
                        panel.child(self.agent.error.clone())
                    }),
            )
            .into_any_element()
    }

    fn agent_model_name(&self) -> String {
        let name = &self.agent.settings.models[self.agent.settings.selected].name;
        if name.trim().is_empty() {
            "未命名配置".into()
        } else {
            name.clone()
        }
    }
    fn agent_model_menu(&self, button: Button, manage: bool, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        let selected = self.agent.settings.selected;
        let names: Vec<_> = self
            .agent
            .settings
            .models
            .iter()
            .map(|m| m.name.clone())
            .collect();
        button
            .dropdown_menu(move |mut menu, _, _| {
                for (i, name) in names.iter().enumerate() {
                    let weak = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(if name.trim().is_empty() {
                            "未命名配置".to_string()
                        } else {
                            name.clone()
                        })
                        .checked(i == selected)
                        .on_click(move |_, window, cx| {
                            let _ =
                                weak.update(cx, |this, cx| this.agent_select_model(i, window, cx));
                        }),
                    );
                }
                if manage {
                    let weak = weak.clone();
                    menu = menu.separator().item(
                        PopupMenuItem::new("管理模型配置…")
                            .icon(icon("settings"))
                            .on_click(move |_, window, cx| {
                                let _ = weak
                                    .update(cx, |this, cx| this.open_agent_settings(window, cx));
                            }),
                    );
                }
                menu
            })
            .into_any_element()
    }
    fn agent_header(&self, colors: crate::theme::Palette, cx: &mut Context<Self>) -> Div {
        let busy = self.agent.busy();
        let session = self.agent.session();
        let title = if session.title.trim().is_empty() {
            "新对话".to_string()
        } else {
            session.title.clone()
        };
        let status = if busy {
            Some(state_label(&session.state))
        } else {
            match session.state {
                RunState::Failed
                | RunState::Cancelled
                | RunState::Interrupted
                | RunState::Limited
                | RunState::AwaitingReview
                    if !session.messages.is_empty() =>
                {
                    Some(state_label(&session.state))
                }
                _ => None,
            }
        };
        let weak = cx.entity().downgrade();
        let selected = self.agent.selected;
        let titles: Vec<_> = self
            .agent
            .sessions
            .iter()
            .map(|s| {
                if s.title.trim().is_empty() {
                    "新对话".to_string()
                } else {
                    s.title.clone()
                }
            })
            .collect();
        let history = tool("agent-sessions", "history", "会话历史")
            .disabled(busy)
            .dropdown_menu(move |mut menu, _, _| {
                menu = menu.label("最近会话").max_h(px(360.)).scrollable(true);
                // Newest first, matching how the sessions were created.
                for (i, title) in titles.iter().enumerate().rev() {
                    let weak = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(title.clone())
                            .checked(i == selected)
                            .on_click(move |_, _, cx| {
                                let _ =
                                    weak.update(cx, |this, cx| this.agent_select_session(i, cx));
                            }),
                    );
                }
                let weak = weak.clone();
                menu.separator().item(
                    PopupMenuItem::new("删除当前会话")
                        .icon(icon("trash"))
                        .on_click(move |_, _, cx| {
                            let _ = weak.update(cx, |this, cx| this.agent_delete_session(cx));
                        }),
                )
            });
        div()
            .flex()
            .items_center()
            .gap_2()
            .pl_3()
            .pr_2()
            .h(px(44.))
            .flex_shrink_0()
            .border_b_1()
            .border_color(colors.border)
            .child(icon("sparkles").text_color(colors.accent))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .when_some(status, |col, status| {
                        col.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_size(px(MIN_UI_FONT_SIZE))
                                .text_color(colors.muted)
                                .when(busy, |row| {
                                    row.child(Spinner::new().xsmall().color(colors.accent.into()))
                                })
                                .child(status),
                        )
                    }),
            )
            .child(
                tool("agent-new", "message-square-plus", "新对话")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, w, cx| this.agent_new_session(w, cx))),
            )
            .child(history)
            .child(
                tool("agent-settings", "settings", "Agent 设置")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_agent_settings(window, cx);
                    })),
            )
    }
    fn agent_empty(&self, colors: crate::theme::Palette, cx: &mut Context<Self>) -> Div {
        let mut suggestions = div().flex().flex_col().gap_2().w_full().max_w(px(320.));
        for (i, (ico, label, prompt)) in SUGGESTIONS.into_iter().enumerate() {
            suggestions = suggestions.child(
                Button::new(("agent-suggestion", i))
                    .outline()
                    .w_full()
                    .h_auto()
                    .py_2()
                    .justify_start()
                    .accessibility_label(label)
                    .icon(icon(ico).text_color(colors.accent))
                    .label(label)
                    .on_click(cx.listener(move |this, _, w, cx| this.agent_suggest(prompt, w, cx))),
            );
        }
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .px_3()
            .pt_8()
            .pb_4()
            .child(
                div()
                    .p_3()
                    .rounded(px(16.))
                    .bg(colors.selected)
                    .child(icon("sparkles").text_color(colors.accent)),
            )
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("今天想处理什么？"),
            )
            .child(
                div()
                    .text_center()
                    .text_color(colors.muted)
                    .child("阅读论文、总结笔记或润色文字，修改都会先由你审阅"),
            )
            .child(suggestions)
    }
    fn agent_message(
        &self,
        i: usize,
        message: &Message,
        thinking: bool,
        usage: Option<&serde_json::Value>,
        colors: crate::theme::Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let copy = message.text.clone();
        let group: SharedString = format!("agent-message-{i}").into();
        let copy_button = div()
            .opacity(0.)
            .group_hover(group.clone(), |s| s.opacity(1.))
            .child(
                Button::new(("agent-copy-message", i))
                    .ghost()
                    .xsmall()
                    .icon(icon("copy"))
                    .tooltip("复制")
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                    }),
            );
        if message.role == "user" {
            return div()
                .group(group)
                .flex()
                .flex_col()
                .items_end()
                .gap_1()
                .child(
                    div()
                        .max_w(relative(0.88))
                        .px_3()
                        .py_2()
                        .rounded(px(14.))
                        .bg(colors.selected)
                        .child(message.text.clone()),
                )
                .child(copy_button)
                .into_any_element();
        }
        let body = if thinking {
            div()
                .flex()
                .items_center()
                .gap_2()
                .py_1()
                .text_color(colors.muted)
                .child(Spinner::new().small().color(colors.accent.into()))
                .child(format!("{}…", state_label(&self.agent.session().state)))
                .into_any_element()
        } else if message.text.is_empty() {
            div()
                .text_color(colors.muted)
                .child("（没有文字回复）")
                .into_any_element()
        } else {
            let weak = cx.weak_entity();
            let markdown = citation_markdown(&message.text, &self.agent.session().sources);
            TextView::markdown(("agent-reply", i), markdown)
                .on_link_click(move |url, event, window, cx| {
                    if event.is_right_click() {
                        return;
                    }
                    if let Some(id) = url.strip_prefix("inkstone-citation:") {
                        let _ = weak.update(cx, |this, cx| {
                            if let Some(source) = this
                                .agent
                                .session()
                                .sources
                                .iter()
                                .find(|s| s.id == id)
                                .cloned()
                            {
                                this.agent_source(source, window, cx);
                            }
                        });
                    } else if inkstone_core::rendering::is_external_link(url) {
                        cx.open_url(url);
                    }
                })
                .selectable(true)
                .into_any_element()
        };
        div()
            .group(group)
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(px(MIN_UI_FONT_SIZE))
                    .text_color(colors.muted)
                    .child(icon("sparkles").text_color(colors.accent))
                    .child("Agent"),
            )
            .child(
                div()
                    .debug_selector(move || format!("agent-reply-body-{i}"))
                    .child(body),
            )
            .when(!thinking, |col| {
                let (stats, coverage) = if message.requests.is_empty() {
                    (
                        usage.map(usage_stats).unwrap_or_default(),
                        "最近一次请求".to_string(),
                    )
                } else {
                    task_usage(&message.requests)
                };
                col.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_h(px(22.))
                        .when(!message.text.is_empty(), |row| row.child(copy_button))
                        .when(!message.requests.is_empty(), |row| {
                            row.child(
                                div()
                                    .text_size(px(MIN_UI_FONT_SIZE))
                                    .child(coverage.clone()),
                            )
                        })
                        .when(!stats.is_empty(), |row| {
                            row.child(self.agent_usage(i, &stats, coverage, colors))
                        }),
                )
            })
            .into_any_element()
    }
    fn agent_usage(
        &self,
        i: usize,
        stats: &[(&'static str, u64)],
        coverage: String,
        colors: crate::theme::Palette,
    ) -> impl IntoElement {
        let exact = stats
            .iter()
            .map(|(label, n)| format!("{label} {n} token"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut row = div()
            .id(("agent-usage", i))
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x_2()
            .gap_y_0p5()
            .text_size(px(MIN_UI_FONT_SIZE))
            .text_color(colors.muted)
            .tooltip(move |window, cx| {
                gpui_component::tooltip::Tooltip::new(format!("{coverage}\n{exact}"))
                    .build(window, cx)
            });
        for (j, (label, n)) in stats.iter().enumerate() {
            if j > 0 {
                row = row.child(div().size(px(3.)).rounded_full().bg(colors.border));
            }
            row = row.child(
                div().flex().items_baseline().gap_1().child(*label).child(
                    div()
                        .text_color(colors.foreground)
                        .font_weight(FontWeight::MEDIUM)
                        .child(compact_tokens(*n)),
                ),
            );
        }
        row
    }
    fn open_proposal_file(
        &mut self,
        proposal: usize,
        file: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(change) = self
            .agent
            .session()
            .proposals
            .get(proposal)
            .and_then(|p| p.changes.changes.get(file))
            .cloned()
        else {
            return;
        };
        let diff = cx
            .background_executor()
            .spawn(async move { change.unified_diff().lines().map(str::to_owned).collect() });
        let load = cx.spawn(async move |this, cx| {
            let lines = diff.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(review) = &mut this.agent.review {
                    review.lines = Some(lines);
                    cx.notify();
                }
            });
        });
        self.agent.review = Some(Review {
            proposal,
            file,
            page: 0,
            lines: None,
            _load: load,
        });
        window.focus(&self.ui.modal_focus, cx);
        cx.notify();
    }

    pub(super) fn proposal_review_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        const PAGE: usize = 100;
        let review = self.agent.review.as_ref().unwrap();
        let index = review.proposal;
        let proposal = &self.agent.session().proposals[index];
        let files = &proposal.changes.changes;
        let file = review.file;
        let path = files[file].path.display().to_string();
        let weak = cx.entity().downgrade();
        let file_menu = Button::new("review-file")
            .ghost()
            .min_w_0()
            .tooltip(path.clone())
            .label(path)
            .child(icon("chevron-down"))
            .dropdown_menu(move |mut menu, _, cx| {
                let Some(this) = weak.upgrade() else {
                    return menu;
                };
                let this = this.read(cx);
                let Some(proposal) = this.agent.session().proposals.get(index) else {
                    return menu;
                };
                menu = menu.max_h(px(360.)).scrollable(true);
                for (i, change) in proposal.changes.changes.iter().enumerate() {
                    let weak = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(change.path.display().to_string())
                            .checked(i == file)
                            .on_click(move |_, window, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    this.open_proposal_file(index, i, window, cx)
                                });
                            }),
                    );
                }
                menu
            });
        let colors = crate::theme::palette(self.ui.prefs.light);
        let lines = review.lines.as_deref().unwrap_or_default();
        let page = review.page;
        let pages = lines.len().div_ceil(PAGE).max(1);
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(format!("文件 {}/{}", file + 1, files.len()))
                    .child(file_menu),
            )
            .child(
                div()
                    .id(SharedString::from(format!("review-diff-{file}-{page}")))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_2()
                    .bg(colors.surface)
                    .font_family(gpui_component::Theme::global(cx).mono_font_family.clone())
                    .when(review.lines.is_none(), |s| s.child("正在生成差异…"))
                    .when(review.lines.is_some() && lines.is_empty(), |s| {
                        s.child("正文内容相同")
                    })
                    .children(lines.iter().skip(page * PAGE).take(PAGE).map(|line| {
                        div()
                            .whitespace_normal()
                            .when(line.starts_with('+'), |row| row.text_color(colors.accent))
                            .when(line.starts_with('-'), |row| row.text_color(colors.danger))
                            .child(line.clone())
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .when(pages > 1, |row| {
                        row.child(
                            Button::new("review-prev")
                                .small()
                                .label("上一页")
                                .disabled(page == 0)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(r) = &mut this.agent.review {
                                        r.page = r.page.saturating_sub(1);
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(format!("{}/{}", page + 1, pages))
                        .child(
                            Button::new("review-next")
                                .debug_selector(|| "review-next".into())
                                .small()
                                .label("下一页")
                                .disabled(page + 1 >= pages)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(r) = &mut this.agent.review {
                                        r.page = (r.page + 1).min(pages - 1);
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .when(proposal.status == ProposalStatus::Pending, |row| {
                        row.child(
                            Button::new("review-apply")
                                .primary()
                                .label(format!("应用这 {} 篇修改", files.len()))
                                .disabled(self.agent.busy() || review.lines.is_none())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.close_overlays(window, cx);
                                    this.agent_apply(index, window, cx);
                                })),
                        )
                    }),
            )
            .into_any_element()
    }

    fn agent_proposal(
        &self,
        i: usize,
        proposal: &Proposal,
        colors: crate::theme::Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let busy = self.agent.busy();
        let pending = proposal.status == ProposalStatus::Pending;
        let light = self.ui.prefs.light;
        let (added, removed) = if light {
            (rgb(0x13803c), rgb(0xdc2638))
        } else {
            (rgb(0x3ee07b), rgb(0xff5c6a))
        };
        let (added_bg, removed_bg) = if light {
            (rgba(0x13803c1a), rgba(0xdc263818))
        } else {
            (rgba(0x3ee07b22), rgba(0xff5c6a24))
        };
        let mono = gpui_component::Theme::global(cx).mono_font_family.clone();
        let card = div()
            .debug_selector(move || format!("agent-proposal-{i}"))
            // Preserve the full card height inside the scrolling conversation.
            .flex_shrink_0()
            .flex()
            .flex_col()
            .rounded(px(12.))
            .border_1()
            .border_color(if pending {
                colors.accent
            } else {
                colors.border
            })
            .bg(colors.background)
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .bg(colors.surface)
                    .border_b_1()
                    .border_color(colors.border)
                    .child(icon("square-pen").text_color(colors.accent))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!(
                                "修改提案 {} · {} 篇",
                                i + 1,
                                proposal.changes.changes.len()
                            )),
                    )
                    .child(pill(
                        String::from(proposal.status.clone()),
                        if pending { colors.accent } else { colors.muted },
                        if pending {
                            colors.selected
                        } else {
                            colors.hover
                        },
                    )),
            );
        let mut body = div().flex().flex_col().gap_3().p_3();
        if proposal.changes.changes.len() > 1 {
            body = body.child(
                div()
                    .text_size(px(MIN_UI_FONT_SIZE))
                    .text_color(colors.muted)
                    .child("关联修改须整组接受，避免缺失链接目标。"),
            );
        }
        for (j, change) in proposal.changes.changes.iter().enumerate() {
            let diff = proposal
                .previews
                .get(j)
                .map(String::as_str)
                .unwrap_or("点击「查看完整修改」可读取这篇笔记的差异。");
            let mut lines = div().flex().flex_col().min_w_0();
            let total = diff.lines().count();
            for line in diff.lines().take(DIFF_LINES) {
                let (fg, bg) = match line.as_bytes().first() {
                    _ if line.starts_with("+++") || line.starts_with("---") => (colors.muted, None),
                    Some(b'+') => (added, Some(added_bg)),
                    Some(b'-') => (removed, Some(removed_bg)),
                    Some(b'@') => (colors.accent, None),
                    _ => (colors.foreground, None),
                };
                lines = lines.child(
                    div()
                        .px_2()
                        .text_color(fg)
                        .when_some(bg, |row, bg| row.bg(bg))
                        .child(if line.is_empty() {
                            " ".to_string()
                        } else {
                            line.to_string()
                        }),
                );
            }
            if total > DIFF_LINES {
                lines = lines.child(div().px_2().text_color(colors.muted).child(format!(
                    "……还有 {} 行未显示，完整修改仍保留。",
                    total - DIFF_LINES
                )));
            }
            let path = change.path.clone();
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon("file-text").text_color(colors.muted))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(change.path.display().to_string()),
                            )
                            .when(change.before.is_none(), |row| {
                                row.child(pill("新建", colors.accent, colors.selected))
                            })
                            .child(
                                Button::new(("agent-history", i * 100 + j))
                                    .ghost()
                                    .xsmall()
                                    .icon(icon("history"))
                                    .tooltip("查看版本历史 / 恢复")
                                    .disabled(busy)
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.open_history_path(path.clone(), w, cx)
                                    })),
                            ),
                    )
                    .when(!change.reason.trim().is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(MIN_UI_FONT_SIZE))
                                .text_color(colors.muted)
                                .child(change.reason.clone()),
                        )
                    })
                    .child(
                        div()
                            .id(("agent-diff", i * 100 + j))
                            .max_h(px(280.))
                            .overflow_y_scroll()
                            .py_1()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(colors.border)
                            .bg(colors.surface)
                            .font_family(mono.clone())
                            .line_height(relative(1.5))
                            .text_size(px(MIN_UI_FONT_SIZE))
                            .child(lines),
                    ),
            );
        }
        if !proposal.changes.changes.is_empty() {
            body = body.child(
                Button::new(("agent-full-review", i))
                    .debug_selector(move || format!("agent-full-review-{i}"))
                    .label("查看完整修改")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_proposal_file(i, 0, window, cx)
                    })),
            );
        }
        if let Some(report) = &proposal.report {
            body = body.child(
                div()
                    .text_size(px(MIN_UI_FONT_SIZE))
                    .text_color(colors.muted)
                    .child(report_text(report)),
            );
        }
        if pending {
            body = body.child(
                div()
                    .debug_selector(move || format!("agent-proposal-actions-{i}"))
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new(("agent-reject", i))
                            .ghost()
                            .small()
                            .label("拒绝")
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.agent.session_mut().proposals[i].status =
                                    ProposalStatus::Rejected;
                                this.agent.persist();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(("agent-accept", i))
                            .primary()
                            .small()
                            .icon(icon("check"))
                            .label(format!("应用这 {} 篇修改", proposal.changes.changes.len()))
                            .disabled(busy)
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.agent_apply(i, w, cx)),
                            ),
                    ),
            );
        }
        card.child(body)
    }
    fn agent_composer(&self, colors: crate::theme::Palette, cx: &mut Context<Self>) -> Div {
        let busy = self.agent.busy();
        let weak = cx.entity().downgrade();
        let scope = self.agent.scope;
        let current = self.agent_current_path(cx);
        let scope_label = if scope == 0 {
            let selected = self
                .current_pane()
                .is_some_and(|pane| !pane.read(cx).editor.read(cx).selected_range().is_empty());
            match current.as_ref().and_then(|path| path.file_name()) {
                Some(name) if selected => format!("选区 · {}", name.to_string_lossy()),
                Some(name) => name.to_string_lossy().into_owned(),
                None => "未打开文件".into(),
            }
        } else {
            SCOPES[scope].1.into()
        };
        let scope_button = Button::new("agent-scope")
            .ghost()
            .small()
            .tooltip("发送给 Agent 的资料范围")
            .disabled(busy)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .max_w(px(130.))
                    .child(icon(SCOPES[scope].0).text_color(colors.muted))
                    .child(div().truncate().child(scope_label))
                    .child(icon("chevron-down").text_color(colors.muted)),
            )
            .dropdown_menu(move |mut menu, _, _| {
                menu = menu.label("资料范围");
                for (i, (ico, label)) in SCOPES.into_iter().enumerate() {
                    let weak = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .icon(icon(ico))
                            .checked(i == scope)
                            .on_click(move |_, window, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    this.agent.scope = i;
                                    if matches!(i, 1 | 2) {
                                        window.focus(&this.agent.scope_input.focus_handle(cx), cx);
                                    }
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            });
        let model = self.agent_model_menu(
            Button::new("agent-model")
                .ghost()
                .small()
                .tooltip("切换模型配置")
                .disabled(busy)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .max_w(px(140.))
                        .child(div().truncate().child(self.agent_model_name()))
                        .child(icon("chevron-down").text_color(colors.muted)),
                ),
            true,
            cx,
        );
        let action = if busy {
            Button::new("agent-composer-stop")
                .icon(icon("stop"))
                .tooltip("停止")
                .rounded(px(10.))
                .on_click(cx.listener(|this, _, _, cx| this.agent_stop(cx)))
        } else {
            Button::new("agent-send")
                .primary()
                .icon(icon("arrow-up"))
                .tooltip("发送（Enter）")
                .rounded(px(10.))
                .disabled(self.vault.is_none())
                .on_click(cx.listener(|this, _, w, cx| this.agent_send(w, cx)))
        };
        div()
            .flex()
            .flex_col()
            .gap_1p5()
            .px_3()
            .pt_2()
            .pb_2()
            .flex_shrink_0()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .overflow_hidden()
                    .rounded(px(14.))
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.surface)
                    .shadow_xs()
                    .when(matches!(scope, 1 | 2), |card| {
                        card.child(
                            div()
                                .px_2()
                                .pt_2()
                                .child(Input::new(&self.agent.scope_input).small().disabled(busy)),
                        )
                    })
                    .child(
                        // The textarea only propagates plain Enter (submit); handling it here
                        // also stops the key from falling back to a newline insertion.
                        div()
                            .min_w_0()
                            .px_1()
                            .pt_1()
                            .on_action(cx.listener(|this, _: &Enter, w, cx| this.agent_send(w, cx)))
                            .child(Textarea::new(&self.agent.prompt).appearance(false)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_1p5()
                            .pb_1p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .child(scope_button)
                                    .child(model),
                            )
                            .child(action.flex_shrink_0().w(px(30.)).h(px(30.))),
                    ),
            )
            .child(
                div()
                    .px_1()
                    .text_size(px(MIN_UI_FONT_SIZE))
                    .text_color(colors.muted)
                    .child("Enter 发送 · Shift+Enter 换行"),
            )
    }

    pub(super) fn agent_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let colors = crate::theme::palette(self.ui.prefs.light);
        let busy = self.agent.busy();
        let mut panel = div()
            .id("agent-panel")
            .track_scroll(&self.agent.scroll)
            .min_w_0()
            .whitespace_normal()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_3()
            .py_3()
            .gap_4();
        let session = self.agent.session();
        if session.messages.is_empty() {
            panel = panel.child(self.agent_empty(colors, cx));
        }
        let last = session.messages.len().saturating_sub(1);
        for (i, message) in session.messages.iter().enumerate() {
            let thinking = busy && i == last && message.role != "user" && message.text.is_empty();
            // Usage belongs to the latest request, so it sits under the latest reply.
            let usage = session.usage.as_ref().filter(|_| i == last);
            panel = panel.child(self.agent_message(i, message, thinking, usage, colors, cx));
        }
        if !session.tools.is_empty() {
            let open = self.agent.show_tools;
            let mut log = div().flex().flex_col().gap_1().child(
                Button::new("agent-toggle-log")
                    .debug_selector(|| "agent-toggle-log".into())
                    .ghost()
                    .justify_start()
                    .accessibility_label(if open {
                        "收起工具调用记录"
                    } else {
                        "展开工具调用记录"
                    })
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .py_1()
                    .text_size(px(MIN_UI_FONT_SIZE))
                    .text_color(colors.muted)
                    .cursor_pointer()
                    .child(icon(if open {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    }))
                    .child(icon("wrench"))
                    .child(format!("调用了 {} 次工具", session.tools.len()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.agent.show_tools = !this.agent.show_tools;
                        cx.notify();
                    })),
            );
            if open {
                for (name, result) in &session.tools {
                    log = log.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .ml_2()
                            .pl_3()
                            .border_l_2()
                            .border_color(colors.border)
                            .text_size(px(MIN_UI_FONT_SIZE))
                            .child(div().font_weight(FontWeight::MEDIUM).child(name.clone()))
                            .child(div().text_color(colors.muted).child(excerpt(result, 240))),
                    );
                }
            }
            panel = panel.child(log);
        }
        if !session.sources.is_empty() {
            let mut chips = div().flex().flex_wrap().gap_1p5();
            for (i, source) in session.sources.iter().enumerate() {
                let name = source
                    .path
                    .file_stem()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| source.path.display().to_string());
                let tip = format!(
                    "{}{}",
                    source.path.display(),
                    if source.unsaved {
                        "（编辑器快照）"
                    } else {
                        ""
                    }
                );
                let source = source.clone();
                chips = chips.child(
                    Button::new(("agent-source", i))
                        .outline()
                        .xsmall()
                        .icon(icon("file-text"))
                        .label(format!("{} · {name}", source.id))
                        .tooltip(tip)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.agent_source(source.clone(), w, cx)
                        })),
                );
            }
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .text_size(px(MIN_UI_FONT_SIZE))
                            .text_color(colors.muted)
                            .child(format!("引用来源 · {}", session.sources.len())),
                    )
                    .child(chips),
            );
        }
        for (i, proposal) in session.proposals.iter().enumerate() {
            panel = panel.child(self.agent_proposal(i, proposal, colors, cx));
        }
        if !self.agent.error.is_empty() {
            let ok = self.agent.error == PROBE_OK;
            panel = panel.child(
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .pl_3()
                    .pr_1()
                    .py_1()
                    .rounded(px(10.))
                    .bg(colors.surface)
                    .border_1()
                    .border_color(colors.border)
                    .child(div().pt_1p5().child(
                        icon(if ok { "circle-check" } else { "circle-alert" }).text_color(if ok {
                            colors.accent
                        } else {
                            colors.danger
                        }),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .py_1()
                            .child(self.agent.error.clone()),
                    )
                    .child(
                        Button::new("agent-dismiss-error")
                            .ghost()
                            .xsmall()
                            .icon(icon("x"))
                            .tooltip("关闭")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.agent.error.clear();
                                cx.notify();
                            })),
                    ),
            );
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .text_sm()
            .whitespace_normal()
            .text_color(colors.foreground)
            .bg(colors.background)
            .child(self.agent_header(colors, cx))
            .child(panel)
            .child(self.agent_composer(colors, cx))
            .into_any_element()
    }
}
const DIFF_LINES: usize = 8;
fn pill(text: impl Into<SharedString>, fg: Rgba, bg: Rgba) -> Div {
    div()
        .flex_shrink_0()
        .px_2()
        .py_0p5()
        .rounded_full()
        .text_size(px(MIN_UI_FONT_SIZE))
        .text_color(fg)
        .bg(bg)
        .child(text.into())
}
fn citation_markdown(text: &str, sources: &[Source]) -> String {
    use markdown_parser::mdast::Node;
    static CITATION: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\[(S[0-9]+(?:-[0-9]+)?)\]").unwrap());
    if sources.is_empty() || !CITATION.is_match(text) {
        return text.to_owned();
    }
    let Ok(root) = markdown_parser::to_mdast(text, &inkstone_core::syntax::options()) else {
        return text.to_owned();
    };
    // Insert destinations only into ordinary prose, preserving code and authored links.
    let mut stack = vec![&root];
    let mut output = String::new();
    let mut cursor = 0;
    while let Some(node) = stack.pop() {
        match node {
            Node::Text(t) => {
                let Some(position) = &t.position else {
                    continue;
                };
                let start = position.start.offset;
                for captures in CITATION.captures_iter(&text[start..position.end.offset]) {
                    let id = &captures[1];
                    let token = captures.get(0).unwrap();
                    let escaped = text[..start + token.start()]
                        .bytes()
                        .rev()
                        .take_while(|b| *b == b'\\')
                        .count()
                        % 2
                        == 1;
                    if !escaped && sources.iter().any(|s| s.id == id) {
                        let end = start + token.end();
                        output.push_str(&text[cursor..end]);
                        output.push_str(&format!("(inkstone-citation:{id})"));
                        cursor = end;
                    }
                }
            }
            Node::Link(_) | Node::LinkReference(_) => (),
            _ => {
                if let Some(children) = node.children() {
                    stack.extend(children.iter().rev());
                }
            }
        }
    }
    output.push_str(&text[cursor..]);
    output
}

fn task_usage(requests: &[Option<serde_json::Value>]) -> (Vec<(&'static str, u64)>, String) {
    let mut totals: Vec<(&str, u64)> = Vec::new();
    let mut reported = 0;
    for usage in requests.iter().flatten() {
        let stats = usage_stats(usage);
        if stats.is_empty() {
            continue;
        }
        reported += 1;
        for (label, value) in stats {
            if let Some((_, total)) = totals.iter_mut().find(|(key, _)| *key == label) {
                *total = total.saturating_add(value);
            } else {
                totals.push((label, value));
            }
        }
    }
    let label = if reported == 0 {
        format!("{} 次请求 · 用量未知", requests.len())
    } else {
        format!("已报告用量 {reported}/{} 次", requests.len())
    };
    (totals, label)
}

/// Reads token counts from either Responses or Chat Completions usage objects.
fn usage_stats(usage: &serde_json::Value) -> Vec<(&'static str, u64)> {
    let field = |paths: &[&str]| {
        paths
            .iter()
            .find_map(|path| usage.pointer(path).and_then(serde_json::Value::as_u64))
    };
    let input = field(&["/input_tokens", "/prompt_tokens"]);
    let output = field(&["/output_tokens", "/completion_tokens"]);
    [
        ("输入", input),
        (
            "缓存",
            field(&[
                "/input_tokens_details/cached_tokens",
                "/prompt_tokens_details/cached_tokens",
            ]),
        ),
        ("输出", output),
        (
            "推理",
            field(&[
                "/output_tokens_details/reasoning_tokens",
                "/completion_tokens_details/reasoning_tokens",
            ]),
        ),
        (
            "合计",
            field(&["/total_tokens"]).or(input.zip(output).map(|(a, b)| a.saturating_add(b))),
        ),
    ]
    .into_iter()
    .filter_map(|(label, n)| n.filter(|&n| n > 0 || label == "输出").map(|n| (label, n)))
    .collect()
}
fn compact_tokens(n: u64) -> String {
    let scaled = |n: u64, unit: f64, suffix: &str| {
        let value = n as f64 / unit;
        if value < 10. {
            format!("{:.1}{suffix}", value).replace(".0", "")
        } else {
            format!("{:.0}{suffix}", value)
        }
    };
    match n {
        0..1_000 => n.to_string(),
        1_000..999_500 => scaled(n, 1e3, "K"),
        _ => scaled(n, 1e6, "M"),
    }
}
fn excerpt(text: &str, limit: usize) -> String {
    let text = text.trim();
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.into(),
    }
}
fn state_label(state: &RunState) -> &'static str {
    match state {
        RunState::Preparing => "准备中",
        RunState::Requesting => "正在生成",
        RunState::Reading => "读取资料",
        RunState::AwaitingReview => "等待审阅",
        RunState::Applying => "正在应用",
        RunState::Completed => "已完成",
        RunState::Failed => "失败或部分失败",
        RunState::Cancelled => "已停止",
        RunState::Interrupted => "上次任务中断",
        RunState::Limited => "已达执行上限，可继续",
    }
}
fn report_text(report: &ApplyReport) -> String {
    report
        .files
        .iter()
        .map(|(path, status)| {
            format!(
                "{}：{}",
                path.display(),
                match status {
                    ApplyStatus::Written { .. } => "已写入".into(),
                    ApplyStatus::Failed(error) => error.clone(),
                    ApplyStatus::NotExecuted => "未执行".into(),
                }
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use inkstone_core::changes::{Change, ChangeSet};
    fn proposal(before: &str, after: &str) -> Proposal {
        Proposal {
            previews: vec![],
            changes: ChangeSet {
                changes: vec![Change {
                    path: "a.md".into(),
                    before: Some(before.into()),
                    after: after.into(),
                    reason: "润色".into(),
                }],
                sources: vec![],
            },
            status: ProposalStatus::Pending,
            report: None,
        }
    }
    #[gpui::test]
    fn inline_citation_selects_evidence_after_loading_note(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("notes");
        std::fs::create_dir(&root).unwrap();
        let vault = Vault::open(&root, dir.path().join("history")).unwrap();
        let text = "前文。证据。";
        vault.create("b.md".as_ref(), text).unwrap();
        let source = Source {
            id: "S123-1".into(),
            path: "b.md".into(),
            hash: inkstone_agent::tools::hash(text),
            range: 9..15,
            parsed_pdf: false,
            unsaved: false,
        };
        let markup = citation_markdown(
            "[S123-1][S123-1] `[S123-1]` [S999]",
            std::slice::from_ref(&source),
        );
        assert_eq!(
            markup,
            "[S123-1](inkstone-citation:S123-1)[S123-1](inkstone-citation:S123-1) `[S123-1]` [S999]"
        );
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| {
                w.startup_pending = false;
                w.vault = Some(vault);
                w.add_tab("a.md".into(), Some("A".into()), false, window, cx);
                w.open_agent(0, window, cx);
                w.agent.session_mut().sources.push(source.clone());
                w.agent.session_mut().messages.push(Message {
                    role: "assistant".into(),
                    text: "[S123-1]".into(),
                    requests: vec![],
                });
            })
            .unwrap();
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.simulate_resize(size(px(1100.), px(800.)));
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let body = visual.debug_bounds("agent-reply-body-0").unwrap();
        visual.simulate_click(body.origin + point(px(8.), px(8.)), Modifiers::default());
        visual.run_until_parked();
        handle
            .update(&mut visual, |w, window, cx| {
                let pane = w.current_pane().unwrap();
                assert_eq!(pane.read(cx).current_path, source.path);
                let editor = pane.read(cx).editor.clone();
                assert_eq!(editor.read(cx).selected_range(), source.range);
                editor.update(cx, |s, cx| s.replace_all("新的版本", window, cx));
                w.agent_source(source, window, cx);
                assert!(w.agent.error.contains("来源已变化"));
            })
            .unwrap();
    }
    #[gpui::test]
    fn agent_review_preserves_new_edits_and_applies_through_editor(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("notes");
        std::fs::create_dir(&root).unwrap();
        let vault = Vault::open(&root, dir.path().join("history")).unwrap();
        vault.create("a.md".as_ref(), "old").unwrap();
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| {
                w.startup_pending = false;
                w.vault = Some(vault.clone());
                w.poll_agent(window, cx);
                w.add_tab("a.md".into(), Some("old".into()), false, window, cx);
                w.agent.session_mut().proposals.push(proposal("old", "new"));
                let editor = w.tabs[0].save.editor.clone();
                editor.update(cx, |s, cx| s.replace_all("user typing", window, cx));
                w.document_changed(editor.clone(), window, cx);
                w.agent_apply(0, window, cx);
                assert_eq!(editor.read(cx).value().as_ref(), "user typing");
                assert_eq!(
                    w.agent.session().proposals[0].status,
                    ProposalStatus::Pending
                );
                w.agent
                    .session_mut()
                    .proposals
                    .push(proposal("user typing", "reviewed"));
                w.agent_apply(1, window, cx);
                assert_eq!(editor.read(cx).value().as_ref(), "reviewed");
                assert_eq!(vault.read("a.md".as_ref()).unwrap().as_deref(), Some("old"));
                editor.update(cx, |s, cx| s.undo(&gpui_component::input::Undo, window, cx));
                assert_eq!(editor.read(cx).value().as_ref(), "user typing");
                // Duplicate acceptance is inert, even after additional edits.
                editor.update(cx, |s, cx| s.replace_all("new user edit", window, cx));
                w.agent_apply(1, window, cx);
                assert_eq!(editor.read(cx).value().as_ref(), "new user edit");
            })
            .unwrap();
    }
    #[gpui::test]
    fn agent_uses_pdf_path_for_preview_and_parsed_editor(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        std::fs::create_dir(&root).unwrap();
        let vault = Vault::open(&root, dir.path().join("history")).unwrap();
        let paper = PathBuf::from("paper.PDF");
        std::fs::write(
            root.join(&paper),
            include_bytes!("../../tests/fixtures/two-pages.pdf"),
        )
        .unwrap();
        let parsed = inkstone_core::properties::parsed_markdown(&paper);
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| {
                w.startup_pending = false;
                w.vault = Some(vault);
                w.open_note(paper.clone(), window, cx);
                assert_eq!(w.agent_current_path(cx).as_ref(), Some(&paper));
                assert!(w.agent_snapshot(window, cx).unwrap().is_none());
                w.add_tab(
                    parsed.clone(),
                    Some("parsed text".into()),
                    false,
                    window,
                    cx,
                );
                assert_eq!(w.agent_current_path(cx).as_ref(), Some(&paper));
                assert_eq!(w.agent_snapshot(window, cx).unwrap().unwrap().0, parsed);
            })
            .unwrap();
    }
    #[gpui::test]
    fn agent_uses_focused_split_selection(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| {
                w.startup_pending = false;
                w.add_tab("a.md".into(), Some("中文选区".into()), false, window, cx);
                w.split_active(false, window, cx);
                w.focus_secondary(cx);
                let editor = w.views.split.as_ref().unwrap().pane.read(cx).editor.clone();
                editor.update(cx, |s, cx| s.set_selected_range(0..6, cx));
                let (_, text, range) = w.agent_snapshot(window, cx).unwrap().unwrap();
                assert_eq!(&text[range], "中文");
            })
            .unwrap();
    }
    #[gpui::test]
    fn agent_panel_renders_and_commands_keep_selection(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| {
                w.startup_pending = false;
                w.add_tab("a.md".into(), Some("中文选区".into()), false, window, cx);
                w.tabs[0]
                    .save
                    .editor
                    .update(cx, |s, cx| s.set_selected_range(0..6, cx));
                w.execute_command(113, window, cx);
                assert_eq!(w.ui.right_mode, 5);
                assert_eq!(w.tabs[0].save.editor.read(cx).selected_range(), 0..6);
                assert!(w.agent.prompt.read(cx).value().contains("润色"));
                w.open_agent_settings(window, cx);
                assert!(w.ui.settings);
                assert_eq!(w.ui.settings_tab, 10);
                w.agent
                    .secrets
                    .insert(inkstone_agent::web::SECRET_ID.into(), "web-test-key".into());
                w.agent.fill_fields(window, cx);
                assert_eq!(w.agent.fields[7].read(cx).value().as_str(), "web-test-key");
            })
            .unwrap();
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.simulate_resize(size(px(1100.), px(800.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));
    }
    #[gpui::test]
    fn complete_review_reads_changes_past_preview_limits_and_switches_files(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| {
                let after = "A".repeat(140_000) + &"\nline".repeat(420) + "\nlast change";
                let mut p = proposal("old", &after);
                let mut other = p.changes.changes[0].clone();
                other.path = "other.md".into();
                other.after = "different file".into();
                p.changes.changes.push(other);
                w.agent.session_mut().proposals.push(p);
                w.open_proposal_file(0, 0, window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                let lines = w.agent.review.as_ref().unwrap().lines.as_ref().unwrap();
                assert!(lines.len() > 400 && lines.iter().any(|line| line == "+last change"));
                w.open_proposal_file(0, 1, window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                let review = w.agent.review.as_ref().unwrap();
                assert!(
                    review
                        .lines
                        .as_ref()
                        .unwrap()
                        .iter()
                        .any(|line| line == "+different file")
                );
                w.close_overlays(window, cx);
                assert!(w.agent.review.is_none());
            })
            .unwrap();
    }

    #[gpui::test]
    fn agent_proposal_actions_fit_inside_card_with_long_conversation(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| {
                w.startup_pending = false;
                w.add_tab("a.md".into(), Some("old\n".into()), false, window, cx);
                w.open_agent(0, window, cx);
                let session = w.agent.session_mut();
                session.messages.push(Message {
                    requests: vec![],
                    role: "assistant".into(),
                    text: "这是较长的修改说明。\n\n".repeat(50),
                });
                let mut pending = proposal("old\n", &"new\n".repeat(220));
                pending.previews = pending.changes.previews();
                session.proposals.push(pending);
            })
            .unwrap();
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.simulate_resize(size(px(1100.), px(600.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        handle
            .update(&mut visual, |w, _, cx| {
                w.agent.scroll.scroll_to_bottom();
                cx.notify();
            })
            .unwrap();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let card = visual.debug_bounds("agent-proposal-0").unwrap();
        let actions = visual.debug_bounds("agent-proposal-actions-0").unwrap();
        assert!(
            actions.top() >= card.top() && actions.bottom() <= card.bottom(),
            "proposal actions {actions:?} clipped by card {card:?}"
        );
        let open = visual.debug_bounds("agent-full-review-0").unwrap().center();
        visual.simulate_click(open, Modifiers::default());
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let dialog = visual.debug_bounds("modal-body").unwrap();
        assert!(dialog.size.width > card.size.width);
        let next = visual.debug_bounds("review-next").unwrap().center();
        visual.simulate_click(next, Modifiers::default());
        handle
            .update(&mut visual, |w, _, _| {
                assert_eq!(w.agent.review.as_ref().unwrap().page, 1);
                assert_eq!(
                    w.agent.session().proposals[0].status,
                    ProposalStatus::Pending
                );
            })
            .unwrap();
    }
    #[gpui::test]
    fn agent_composer_sends_on_enter_and_keeps_shift_enter_newline(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("notes");
        std::fs::create_dir(&root).unwrap();
        let vault = Vault::open(&root, dir.path().join("history")).unwrap();
        let handle = cx.add_window(Workspace::new);
        let prompt = handle
            .update(cx, |w, window, cx| {
                w.startup_pending = false;
                w.vault = Some(vault);
                w.poll_agent(window, cx);
                w.open_agent(0, window, cx);
                // An invalid model stops the send before any request is made.
                w.agent.settings.models[0].model.clear();
                w.agent.prompt.clone()
            })
            .unwrap();
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.simulate_resize(size(px(1100.), px(800.)));
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.focus(&prompt.focus_handle(cx), cx);
        });
        visual.simulate_input("问题");
        visual.simulate_keystrokes("shift-enter");
        visual.simulate_input("补充");
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();
        prompt.read_with(&visual, |s, _| assert_eq!(s.value(), "问题\n补充"));
        handle
            .update(&mut visual, |w, _, _| {
                assert_eq!(w.agent.error, "请填写模型名称")
            })
            .unwrap();
    }
    #[gpui::test]
    fn agent_panel_renders_conversation_and_reuses_empty_session(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| {
                w.startup_pending = false;
                w.add_tab("a.md".into(), Some("old\n".into()), false, window, cx);
                w.open_agent(0, window, cx);
                w.agent_new_session(window, cx);
                assert_eq!(w.agent.sessions.len(), 1);
                let session = w.agent.session_mut();
                session.title = "整理笔记".into();
                session.messages.push(Message {
                    requests: vec![],
                    role: "user".into(),
                    text: "总结".into(),
                });
                session.messages.push(Message {
                    requests: vec![],
                    role: "assistant".into(),
                    text: "## 要点\n- 一 [1]".into(),
                });
                session.tools.push(("read".into(), "x".repeat(1000)));
                session.sources.push(Source {
                    id: "1".into(),
                    path: "a.md".into(),
                    hash: String::new(),
                    range: 0..1,
                    parsed_pdf: false,
                    unsaved: true,
                });
                let mut pending = proposal("old\n", "new\n");
                pending.previews = pending.changes.previews();
                session.proposals.push(pending);
                session.usage =
                    Some(serde_json::json!({"input_tokens": 1_200, "output_tokens": 80}));
                w.agent.show_tools = true;
                w.agent.error = PROBE_OK.into();
                w.agent.scope = 1;
                w.agent_new_session(window, cx);
                assert_eq!((w.agent.sessions.len(), w.agent.selected), (2, 1));
                w.agent_select_session(0, cx);
                assert_eq!(w.agent.session().title, "整理笔记");
            })
            .unwrap();
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.simulate_resize(size(px(1100.), px(800.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        for expanded in [false, true] {
            let toggle = visual.debug_bounds("agent-toggle-log").unwrap().center();
            visual.simulate_mouse_move(toggle, None, Modifiers::default());
            visual.update(|window, cx| window.draw(cx).clear(cx));
            visual.simulate_click(toggle, Modifiers::default());
            visual.update(|window, cx| window.draw(cx).clear(cx));
            handle
                .update(&mut visual, |w, _, _| {
                    assert_eq!(w.agent.show_tools, expanded);
                })
                .unwrap();
        }
        handle
            .update(&mut visual, |w, _, cx| {
                w.agent_delete_session(cx);
                assert_eq!(w.agent.sessions.len(), 1);
                assert!(w.agent.session().messages.is_empty());
            })
            .unwrap();
    }
    #[test]
    fn usage_reads_both_api_shapes_compactly() {
        let responses = serde_json::json!({
            "input_tokens": 12_345,
            "input_tokens_details": {"cached_tokens": 0},
            "output_tokens": 980,
            "output_tokens_details": {"reasoning_tokens": 512},
            "total_tokens": 13_325
        });
        assert_eq!(
            usage_stats(&responses),
            [
                ("输入", 12_345),
                ("输出", 980),
                ("推理", 512),
                ("合计", 13_325)
            ]
        );
        let chat = serde_json::json!({"prompt_tokens": 2_000, "completion_tokens": 0});
        assert_eq!(
            usage_stats(&chat),
            [("输入", 2_000), ("输出", 0), ("合计", 2_000)]
        );
        assert!(usage_stats(&serde_json::json!({"output_tokens": null})).is_empty());
        let (totals, coverage) = task_usage(&[Some(responses), None, Some(chat)]);
        assert_eq!(coverage, "已报告用量 2/3 次");
        assert!(totals.contains(&("合计", 15_325)));
        assert!(task_usage(&[None]).1.contains("未知"));
        let labels: Vec<_> = [999, 1_000, 1_250, 12_345, 999_499, 999_500, 1_050_000]
            .map(compact_tokens)
            .into();
        assert_eq!(labels, ["999", "1K", "1.2K", "12K", "999K", "1M", "1.1M"]);
    }
    #[test]
    fn excerpt_truncates_on_char_boundaries() {
        assert_eq!(excerpt("  中文内容  ", 2), "中文…");
        assert_eq!(excerpt("短", 4), "短");
    }
}
