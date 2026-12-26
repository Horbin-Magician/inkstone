//! Local MCP sharing is opt-in. One explicit grant freezes the scope, the
//! focused editor's text and its selection until the user stops sharing.
use super::*;
use inkstone_mcp::{Approval, Disconnect, Event, Events, Reply, Responder, Server};
use inkstone_tools::{Call, EditorSnapshot, Outcome, Scope, Snapshot, ToolHost};
use serde_json::json;
use std::{
    collections::{BTreeMap, VecDeque},
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

mod panel;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Current,
    Notes,
    Folder,
    Vault,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    path: PathBuf,
    selection: Option<Range<usize>>,
    reader_page: Option<i32>,
}

impl Target {
    fn label(&self) -> String {
        if let Some(page) = self.reader_page {
            format!("仅选区 · {}（第 {} 页）", self.path.display(), page + 1)
        } else if let Some(range) = &self.selection {
            format!("仅选区 · {}（{} 字节）", self.path.display(), range.len())
        } else {
            format!("全文与属性 · {}", self.path.display())
        }
    }
}

struct Preparation {
    cancel: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Drop for Preparation {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

struct Client {
    name: String,
    approve: Option<Approval>,
    disconnect: Disconnect,
    // A request temporarily moves the session to a background thread.
    host: Option<ToolHost>,
    prefix: String,
    proposal_count: u64,
}

struct Grant {
    _server: Server,
    _events: Task<()>,
    snapshot: Arc<Snapshot>,
    label: String,
    clients: BTreeMap<u64, Client>,
    recent: VecDeque<String>,
    show_recent: bool,
}

pub(super) struct State {
    mode: Mode,
    paths: Entity<InputState>,
    exclusions: Entity<InputState>,
    error: String,
    preparing: Option<Preparation>,
    grant: Option<Grant>,
    revision: u64,
}

impl State {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        Self {
            mode: Mode::Current,
            paths: cx.new(|cx| InputState::new(window, cx).placeholder("库内相对路径")),
            exclusions: cx
                .new(|cx| InputState::new(window, cx).placeholder("排除路径（可选，逗号分隔）")),
            error: String::new(),
            preparing: None,
            grant: None,
            revision: 0,
        }
    }

    pub(super) fn status_label(&self) -> Option<&'static str> {
        if self.preparing.is_some() {
            return Some("准备共享");
        }
        self.grant.as_ref().map(|g| {
            if g.clients.values().any(|c| c.approve.is_some()) {
                "MCP 待确认"
            } else {
                "MCP 共享中"
            }
        })
    }

    pub(super) fn stop(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.preparing = None;
        self.grant = None;
        self.error.clear();
    }

    fn approve(&mut self, id: u64) {
        let Some(grant) = self.grant.as_mut() else {
            return;
        };
        let Some(client) = grant.clients.get_mut(&id) else {
            return;
        };
        let Some(approve) = client.approve.take() else {
            return;
        };
        if approve.send(true).is_ok() {
            client.host = Some(grant.snapshot.session(client.prefix.clone()));
        } else {
            grant.clients.remove(&id);
        }
    }

    fn disconnect(&mut self, id: u64) {
        if let Some(client) = self
            .grant
            .as_mut()
            .and_then(|grant| grant.clients.remove(&id))
        {
            if let Some(approve) = client.approve {
                let _ = approve.send(false);
            }
            let _ = client.disconnect.send(());
        }
    }
}

struct Request {
    scope: Scope,
    editor: Option<EditorSnapshot>,
    excluded: Vec<PathBuf>,
    label: String,
}

fn paths(input: &str) -> Vec<PathBuf> {
    input
        .split([',', '，'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .collect()
}

impl Workspace {
    fn sharing_pdf(&self) -> Option<(&PathBuf, &Entity<pdf_preview::Reader>)> {
        let tab = self.tabs.get(self.main_tab()?)?;
        match tab.preview.as_ref()? {
            TabPreview::Pdf(reader) => Some((&tab.path, reader)),
            _ => None,
        }
    }

    fn sharing_target(&self, cx: &App) -> Result<Target, &'static str> {
        let unavailable = "请先打开笔记或 PDF";
        if self.showing_folder_list() {
            return Err(unavailable);
        }
        if let Some(pane) = self.current_pane() {
            let pane = pane.read(cx);
            let path = &pane.current_path;
            if !is_markdown(path) {
                return Err(unavailable);
            }
            let editor = pane.editor.read(cx);
            if editor.has_multiple_selections() {
                return Err("共享当前内容时，请只保留一个连续选区或一个光标。");
            }
            let range = editor.selected_range();
            return Ok(Target {
                path: inkstone_core::properties::parsed_pdf_source(path)
                    .unwrap_or_else(|| path.clone()),
                selection: (!range.is_empty()).then_some(range),
                reader_page: None,
            });
        }
        let (path, reader) = self.sharing_pdf().ok_or(unavailable)?;
        let (reader_page, selection) = reader.read(cx).selected_span().unzip();
        Ok(Target {
            path: path.clone(),
            selection,
            reader_page,
        })
    }

    fn sharing_request(
        &mut self,
        expected: Option<&Target>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Request, String> {
        if self.standalone && self.sharing.mode != Mode::Current {
            return Err("独立文件窗口只能共享当前文件或选区".into());
        }
        let input = self.sharing.paths.read(cx).value();
        let excluded = paths(&self.sharing.exclusions.read(cx).value());
        let (scope, editor, label) = match self.sharing.mode {
            Mode::Current => {
                self.flush_document_views(window, cx);
                let target = self.sharing_target(cx)?;
                if Some(&target) != expected {
                    return Err("当前文件或选区已变化，请确认后重新共享".into());
                }
                let editor = if let Some(pane) = self.current_pane() {
                    let path = pane.read(cx).current_path.clone();
                    let input = pane.read(cx).editor.clone();
                    if input.read(cx).is_composing()
                        || self
                            .tabs
                            .iter()
                            .filter(|tab| tab.path == path)
                            .any(|tab| self.has_pending_input(tab.id, window, cx))
                    {
                        return Err("请先完成中文组词再共享".into());
                    }
                    Some(EditorSnapshot {
                        path,
                        text: input.read(cx).value().to_string(),
                        selection: target.selection.clone(),
                    })
                } else if target.reader_page.is_some() {
                    // The selected page may have left the reader's cache.
                    // Never fall back to sharing the whole PDF in that case.
                    let text = self
                        .sharing_pdf()
                        .and_then(|(_, reader)| reader.read(cx).selected_text())
                        .ok_or("无法读取该页，请回到原页重新选择")?;
                    Some(EditorSnapshot {
                        path: target.path.clone(),
                        text: text.to_owned(),
                        selection: Some(0..text.len()),
                    })
                } else {
                    None
                };
                (
                    Scope::Notes(vec![target.path.clone()]),
                    editor,
                    target.label(),
                )
            }
            Mode::Folder => (
                Scope::Folder(input.trim().into()),
                None,
                format!("文件夹 · {}", input.trim()),
            ),
            Mode::Notes => {
                let files = paths(&input);
                (
                    Scope::Notes(files),
                    None,
                    format!("指定文件 · {}", input.trim()),
                )
            }
            Mode::Vault => (Scope::Vault, None, "整个笔记库".into()),
        };
        let label = if excluded.is_empty() {
            label
        } else {
            format!("{label}\n排除 {}", self.sharing.exclusions.read(cx).value())
        };
        Ok(Request {
            scope,
            editor,
            excluded,
            label,
        })
    }

    fn begin_sharing(
        &mut self,
        expected: Option<&Target>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.poll_reviews(cx);
        if self.loading || self.sharing.status_label().is_some() {
            return;
        }
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let request = match self.sharing_request(expected, window, cx) {
            Ok(request) => request,
            Err(error) => {
                self.sharing.error = error;
                cx.notify();
                return;
            }
        };
        #[cfg(not(test))]
        let Some(dir) = inkstone_mcp::app_dir() else {
            self.sharing.error = "无法确定本机应用数据目录，未开启共享".into();
            cx.notify();
            return;
        };
        #[cfg(test)]
        let dir = app_dir().join(inkstone_tools::hash(&vault.root.to_string_lossy()));
        let cache = self.index.clone();
        let generation = self.generation;
        self.sharing.stop();
        let revision = self.sharing.revision;
        let cancel = Arc::new(AtomicBool::new(false));
        let cancelled = cancel.clone();
        let task = cx.background_executor().spawn(async move {
            let snapshot = Snapshot::capture(
                vault,
                request.scope,
                request.excluded,
                request.editor,
                &cache,
                &cancelled,
            )
            .map_err(|e| e.to_string())?;
            if cancelled.load(Ordering::Relaxed) {
                return Err("共享已停止".to_string());
            }
            let (server, events) =
                Server::start(&dir).map_err(|e| format!("无法开启本地共享：{e}"))?;
            Ok((snapshot, server, events))
        });
        let finish = cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.generation != generation || this.sharing.revision != revision {
                    return;
                }
                this.sharing.preparing = None;
                match result {
                    Ok((snapshot, server, events)) => {
                        let task = this.listen_for_clients(events, window, cx);
                        this.sharing.grant = Some(Grant {
                            _server: server,
                            _events: task,
                            snapshot,
                            label: request.label,
                            clients: BTreeMap::new(),
                            recent: VecDeque::new(),
                            show_recent: false,
                        });
                    }
                    Err(error) => this.sharing.error = error,
                }
                cx.notify();
            });
        });
        self.sharing.preparing = Some(Preparation {
            cancel,
            _task: finish,
        });
        cx.notify();
    }

    fn listen_for_clients(
        &self,
        mut events: Events,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let generation = self.generation;
        let revision = self.sharing.revision;
        cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = events.recv().await {
                if !this
                    .update_in(cx, |this, window, cx| {
                        if this.generation != generation || this.sharing.revision != revision {
                            return false;
                        }
                        this.sharing_event(event, window, cx);
                        true
                    })
                    .unwrap_or(false)
                {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                if this.generation == generation && this.sharing.revision == revision {
                    this.sharing.stop();
                    this.sharing.error = "本地连接已中断，请重新开启共享".into();
                    cx.notify();
                }
            });
        })
    }

    fn sharing_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        let Some(grant) = self.sharing.grant.as_mut() else {
            return;
        };
        match event {
            Event::Connect {
                id,
                client,
                approve,
                disconnect,
            } => {
                let time = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos();
                let prefix = format!("{time:x}-{id}");
                grant.clients.insert(
                    id,
                    Client {
                        name: client,
                        approve: Some(approve),
                        disconnect,
                        host: None,
                        prefix,
                        proposal_count: 0,
                    },
                );
                self.notifications
                    .publish("有新的 MCP 连接请求，请在「设置 → MCP」确认。".into());
            }
            Event::Closed(id) => {
                grant.clients.remove(&id);
            }
            Event::Request { id, call, reply } => self.run_shared_tool(id, call, reply, window, cx),
        }
        cx.notify();
    }

    fn run_shared_tool(
        &mut self,
        id: u64,
        call: Call,
        reply: Responder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut host) = self
            .sharing
            .grant
            .as_mut()
            .and_then(|g| g.clients.get_mut(&id))
            .and_then(|c| c.host.take())
        else {
            let _ = reply.send(Err("未获墨砚授权".into()));
            return;
        };
        let name = call.name();
        let generation = self.generation;
        let revision = self.sharing.revision;
        let task = cx.background_executor().spawn(async move {
            let result = host.execute(call).map_err(|e| e.to_string());
            (host, result)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (host, result) = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // A stopped grant, a closed connection or a switched vault must
                // discard even a tool that already finished in the background.
                if reply.is_closed()
                    || this.generation != generation
                    || this.sharing.revision != revision
                {
                    return;
                }
                let Some(grant) = this.sharing.grant.as_mut() else {
                    return;
                };
                let Some(client) = grant.clients.get_mut(&id) else {
                    return;
                };
                client.host = Some(host);
                let label = client.name.clone();
                let response =
                    result.and_then(|outcome| this.deliver_shared_tool(id, outcome, window, cx));
                if let Some(grant) = this.sharing.grant.as_mut() {
                    let state = if response.is_ok() { "完成" } else { "失败" };
                    grant
                        .recent
                        .push_front(format!("{label} · {name} · {state}"));
                    grant.recent.truncate(12);
                }
                let _ = reply.send(response);
                cx.notify();
            });
        })
        .detach();
    }

    fn deliver_shared_tool(
        &mut self,
        id: u64,
        outcome: Outcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let client = self
            .sharing
            .grant
            .as_mut()
            .and_then(|g| g.clients.get_mut(&id))
            .ok_or("连接已关闭")?;
        match outcome {
            Outcome::Data(data) => Ok(data),
            Outcome::Open(path) => {
                if self.modal_is_open() {
                    return Err("请先关闭墨砚中的对话框".into());
                }
                self.open_note(path, window, cx);
                Ok(json!({"status":"opening"}))
            }
            Outcome::Reveal(source) => {
                if self.modal_is_open() {
                    return Err("请先关闭墨砚中的对话框".into());
                }
                self.reveal_source(source, window, cx);
                Ok(json!({"status":"opening"}))
            }
            Outcome::Proposal {
                changes,
                sources,
                previews,
            } => {
                client.proposal_count += 1;
                let proposal_id = format!("{}-{}", client.prefix, client.proposal_count);
                let files = changes.changes.len();
                self.reviews.stage(
                    proposal_id.clone(),
                    client.name.clone(),
                    changes,
                    sources,
                    previews,
                )?;
                self.notifications.publish(format!(
                    "收到 {files} 篇笔记的修改提案，请在右侧栏「修改审阅」中查看。"
                ));
                Ok(json!({"proposal_id":proposal_id,"status":"pending","files":files}))
            }
            Outcome::Status(proposal_id) => {
                if !proposal_id.starts_with(&format!("{}-", client.prefix)) {
                    return Err("只能查询本连接的提案".into());
                }
                self.reviews.status(&proposal_id)
            }
        }
    }
}
