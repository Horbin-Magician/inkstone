//! Local app-data persistence. Credentials never enter conversations or the vault.
use crate::{provider::ModelConfig, runtime::RunState, tools::Source};
use anyhow::{Context, Result, bail};
use inkstone_core::changes::{ApplyReport, ChangeSet};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
};

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Settings {
    pub models: Vec<ModelConfig>,
    pub selected: usize,
    pub excluded: Vec<std::path::PathBuf>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Message {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<Option<serde_json::Value>>,
    pub role: String,
    pub text: String,
}
/// Keep the persisted text compatible with existing vaults. Unknown statuses
/// (including completed per-file summaries) are never eligible for replay.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum ProposalStatus {
    Pending,
    Applying,
    InEditor,
    Rejected,
    Interrupted,
    Summary(String),
}
impl From<String> for ProposalStatus {
    fn from(value: String) -> Self {
        match value.as_str() {
            "等待审阅" => Self::Pending,
            "正在应用" => Self::Applying,
            "已应用到编辑器，可撤销；遵循原有保存设置" => Self::InEditor,
            "已拒绝" => Self::Rejected,
            "应用中断；请查看文件及版本历史，不可直接重放" => {
                Self::Interrupted
            }
            _ => Self::Summary(value),
        }
    }
}
impl From<ProposalStatus> for String {
    fn from(status: ProposalStatus) -> Self {
        match status {
            ProposalStatus::Pending => "等待审阅".into(),
            ProposalStatus::Applying => "正在应用".into(),
            ProposalStatus::InEditor => "已应用到编辑器，可撤销；遵循原有保存设置".into(),
            ProposalStatus::Rejected => "已拒绝".into(),
            ProposalStatus::Interrupted => "应用中断；请查看文件及版本历史，不可直接重放".into(),
            ProposalStatus::Summary(text) => text,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Proposal {
    #[serde(default)]
    pub previews: Vec<String>,
    pub changes: ChangeSet,
    pub status: ProposalStatus,
    pub report: Option<ApplyReport>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub title: String,
    pub state: RunState,
    pub messages: Vec<Message>,
    pub sources: Vec<Source>,
    pub proposals: Vec<Proposal>,
    pub tools: Vec<(String, String)>,
    pub usage: Option<serde_json::Value>,
    #[serde(default)]
    history_window: HistoryWindow,
}
impl Default for Session {
    fn default() -> Self {
        let id = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        Self {
            id,
            title: "新会话".into(),
            state: RunState::Completed,
            messages: vec![],
            sources: vec![],
            proposals: vec![],
            tools: vec![],
            usage: None,
            history_window: HistoryWindow::default(),
        }
    }
}
// Persist both the permission boundary and its position: reopening a session must
// neither discard its current history nor resurrect messages from a wider scope.
#[derive(Clone, Default, Serialize, Deserialize)]
struct HistoryWindow {
    key: Option<String>,
    start: usize,
}
impl Session {
    pub fn history_messages(
        &mut self,
        scope: &crate::Scope,
        excluded: &[std::path::PathBuf],
        selection: Option<(&Path, std::ops::Range<usize>, &str)>,
    ) -> Vec<serde_json::Value> {
        let mut scope = scope.clone();
        if let crate::Scope::Notes(paths) = &mut scope {
            paths.sort();
            paths.dedup();
        }
        let mut excluded = excluded.to_vec();
        excluded.sort();
        excluded.dedup();
        // Full-document length and active tabs are not permission boundaries.
        // Selected text participates so a different selection at the same offsets
        // cannot accidentally reuse content from the preceding selection.
        let selection = selection.map(|(path, range, text)| {
            let digest = crate::tools::hash(text.get(range.clone()).unwrap_or_default());
            (path, range, digest)
        });
        let key = format!("{scope:?}:{excluded:?}:{selection:?}");
        if self.history_window.key.as_ref() != Some(&key) {
            self.history_window.key = Some(key);
            // Legacy sessions have no scope provenance; retain their UI transcript
            // but do not send potentially broader content under a narrower scope.
            self.history_window.start = self.messages.len();
        }
        self.messages[self.history_window.start.min(self.messages.len())..]
            .iter()
            .filter(|m| m.role != "assistant" || !m.text.trim().is_empty())
            .map(|m| serde_json::json!({"role":m.role,"content":m.text}))
            .collect()
    }
}
pub fn read<T: serde::de::DeserializeOwned + Default>(path: &Path) -> Result<T> {
    match std::fs::read(path) {
        Ok(bytes) => {
            Ok(serde_json::from_slice(&bytes).context("Agent 配置或会话损坏，未覆盖原文件")?)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e.into()),
    }
}
pub fn write<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<()> {
    let parent = path.parent().context("无效保存路径")?;
    std::fs::create_dir_all(parent)?;
    let temporary = path.with_extension(format!(
        "{}-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let result = (|| -> Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        file.write_all(&serde_json::to_vec_pretty(value)?)?;
        file.sync_all()?;
        std::fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}
pub fn load_sessions(dir: &Path, vault: &Path) -> Result<Vec<Session>> {
    let mut sessions: Vec<Session> = read(&sessions_path(dir, vault))?;
    for session in &mut sessions {
        if matches!(
            session.state,
            RunState::Preparing | RunState::Requesting | RunState::Reading | RunState::Applying
        ) {
            session.state = RunState::Interrupted;
        }
        for proposal in &mut session.proposals {
            if proposal.status == ProposalStatus::Applying {
                proposal.status = ProposalStatus::Interrupted;
            }
        }
    }
    Ok(sessions)
}
pub fn sessions_path(dir: &Path, vault: &Path) -> std::path::PathBuf {
    dir.join("agent").join(format!(
        "{}.json",
        crate::tools::hash(&vault.to_string_lossy())
    ))
}
pub fn save_sessions(dir: &Path, vault: &Path, sessions: &[Session]) -> Result<()> {
    write(&sessions_path(dir, vault), sessions)
}
pub fn load_secrets(dir: &Path) -> Result<BTreeMap<String, String>> {
    read(&dir.join("agent-secrets.json"))
}
pub fn save_secrets(dir: &Path, secrets: &BTreeMap<String, String>) -> Result<()> {
    write(&dir.join("agent-secrets.json"), secrets)
}
pub fn check_exclusions(paths: &[std::path::PathBuf]) -> Result<()> {
    if paths.iter().any(|p| {
        p.is_absolute()
            || p.components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
    }) {
        bail!("排除目录须为库内相对路径");
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn message(role: &str, text: &str) -> Message {
        Message {
            requests: vec![],
            role: role.into(),
            text: text.into(),
        }
    }
    #[test]
    fn history_survives_reopening_and_keeps_narrowed_boundary() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Path::new("vault");
        let mut session = Session::default();
        session.history_messages(&crate::Scope::Vault, &[], None);
        session.messages.push(message("assistant", "broad content"));
        let narrow = crate::Scope::Notes(vec!["a.md".into()]);
        assert!(session.history_messages(&narrow, &[], None).is_empty());
        session.messages.push(message("user", "continue"));
        session
            .messages
            .push(message("assistant", "allowed content"));
        let expected = session.history_messages(&narrow, &[], None);
        save_sessions(dir.path(), vault, &[session, Session::default()]).unwrap();
        let mut sessions = load_sessions(dir.path(), vault).unwrap();
        sessions[1].history_messages(&crate::Scope::Vault, &[], None);
        assert_eq!(sessions[0].history_messages(&narrow, &[], None), expected);
        assert_eq!(expected.len(), 2);
        assert!(
            sessions[0]
                .history_messages(&narrow, &["private".into()], None)
                .is_empty()
        );
    }
    #[test]
    fn history_tracks_permissions_instead_of_document_length_or_path_order() {
        let mut session = Session::default();
        let notes = crate::Scope::Notes(vec!["a.md".into(), "b.md".into()]);
        session.history_messages(&notes, &[], None);
        session
            .messages
            .push(message("assistant", "previous answer"));
        let reordered = crate::Scope::Notes(vec!["b.md".into(), "a.md".into(), "a.md".into()]);
        assert_eq!(session.history_messages(&reordered, &[], None).len(), 1);
        let selected = Some((Path::new("a.md"), 0..3, "one rest"));
        assert!(
            session
                .history_messages(&notes, &[], selected.clone())
                .is_empty()
        );
        session
            .messages
            .push(message("assistant", "selection answer"));
        assert_eq!(session.history_messages(&notes, &[], selected).len(), 1);
        assert!(
            session
                .history_messages(&notes, &[], Some((Path::new("a.md"), 0..3, "two rest")))
                .is_empty()
        );
    }
    #[test]
    fn failed_and_cancelled_turns_do_not_send_empty_assistant_placeholders() {
        for state in [RunState::Failed, RunState::Cancelled, RunState::Interrupted] {
            let mut session = Session::default();
            session.history_messages(&crate::Scope::Vault, &[], None);
            session.messages.push(message("user", "request"));
            session.messages.push(message("assistant", ""));
            session.state = state;
            let mut reopened: Session =
                serde_json::from_slice(&serde_json::to_vec(&session).unwrap()).unwrap();
            assert_eq!(
                reopened.history_messages(&crate::Scope::Vault, &[], None),
                vec![serde_json::json!({"role":"user", "content":"request"})]
            );
        }
    }
    #[test]
    fn legacy_sessions_keep_transcript_without_resending_unknown_scope() {
        let mut value = serde_json::to_value(Session::default()).unwrap();
        value.as_object_mut().unwrap().remove("history_window");
        value["messages"] = serde_json::json!([{"role":"assistant","text":"unknown scope"}]);
        let mut session: Session = serde_json::from_value(value).unwrap();
        assert!(
            session
                .history_messages(&crate::Scope::Notes(vec!["a.md".into()]), &[], None)
                .is_empty()
        );
        assert_eq!(session.messages.len(), 1);
    }
    #[test]
    fn failed_checkpoint_survives_switch_and_retries_only_its_own_vault() {
        let dir = tempfile::tempdir().unwrap();
        let a = Path::new("a");
        let b = Path::new("b");
        let writer = SessionWriter::default();
        let target = sessions_path(dir.path(), a);
        std::fs::create_dir_all(&target).unwrap();
        let session = Session {
            title: "unsaved".into(),
            ..Default::default()
        };
        let ack = writer.checkpoint(dir.path(), a, vec![Arc::new(session)]);
        assert!(ack.recv().unwrap().is_err());
        writer
            .checkpoint(dir.path(), b, vec![Arc::new(Session::default())])
            .recv()
            .unwrap()
            .unwrap();
        assert!(writer.flush().is_err());
        std::fs::remove_dir(&target).unwrap();
        assert_eq!(writer.load(dir.path(), a).unwrap()[0].title, "unsaved");
        writer.flush().unwrap();
        assert_eq!(load_sessions(dir.path(), a).unwrap()[0].title, "unsaved");
        assert_ne!(load_sessions(dir.path(), b).unwrap()[0].title, "unsaved");
    }
    #[test]
    fn writer_coalesces_without_losing_other_vaults_and_flushes_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        {
            let writer = SessionWriter::default();
            for i in 0..10 {
                writer.queue(
                    dir.path(),
                    Path::new("a"),
                    vec![Session {
                        title: i.to_string(),
                        ..Default::default()
                    }],
                );
            }
            writer.queue(dir.path(), Path::new("b"), vec![Session::default()]);
        }
        assert_eq!(
            load_sessions(dir.path(), Path::new("a")).unwrap()[0].title,
            "9"
        );
        assert_eq!(load_sessions(dir.path(), Path::new("b")).unwrap().len(), 1);
    }
    #[test]
    fn proposal_states_round_trip_legacy_and_unknown_values() {
        for label in [
            "等待审阅",
            "正在应用",
            "已拒绝",
            "已写入 2/3 篇",
            "future-state",
        ] {
            let status: ProposalStatus = serde_json::from_value(serde_json::json!(label)).unwrap();
            assert_eq!(status == ProposalStatus::Pending, label == "等待审阅");
            assert_eq!(serde_json::to_value(status).unwrap(), label);
        }
    }
    #[test]
    fn sessions_isolated_and_interrupted_without_replay() {
        let dir = tempfile::tempdir().unwrap();
        let session = Session {
            state: RunState::Applying,
            ..Default::default()
        };
        save_sessions(dir.path(), Path::new("a"), &[session]).unwrap();
        assert_eq!(
            load_sessions(dir.path(), Path::new("a")).unwrap()[0].state,
            RunState::Interrupted
        );
        assert!(
            load_sessions(dir.path(), Path::new("b"))
                .unwrap()
                .is_empty()
        );
    }
}

/// Serializes and writes on one worker. Pending snapshots coalesce per vault,
/// so switching vaults cannot discard the previous vault's last checkpoint.
pub struct SessionWriter {
    shared: std::sync::Arc<(std::sync::Mutex<PendingWrites>, std::sync::Condvar)>,
    thread: Option<std::thread::JoinHandle<()>>,
    pub errors: std::sync::mpsc::Receiver<String>,
}
type Snapshot = Vec<Arc<Session>>;
pub type Checkpoint = mpsc::Receiver<Result<(), String>>;
struct WriteRequest {
    snapshot: Snapshot,
    ack: mpsc::Sender<Result<(), String>>,
}
#[derive(Default)]
struct PendingWrites {
    queued: BTreeMap<PathBuf, WriteRequest>,
    writing: BTreeMap<PathBuf, Snapshot>,
    failed: BTreeMap<PathBuf, (Snapshot, String)>,
    stopping: bool,
}
impl Default for SessionWriter {
    fn default() -> Self {
        let shared = std::sync::Arc::new((
            std::sync::Mutex::new(PendingWrites::default()),
            std::sync::Condvar::new(),
        ));
        let worker = shared.clone();
        let (tx, errors) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            loop {
                let (lock, signal) = &*worker;
                let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
                while state.queued.is_empty() && !state.stopping {
                    state = signal.wait(state).unwrap_or_else(|e| e.into_inner());
                }
                if state.queued.is_empty() && state.stopping {
                    break;
                }
                let requests = std::mem::take(&mut state.queued);
                for (path, request) in &requests {
                    state.writing.insert(path.clone(), request.snapshot.clone());
                }
                drop(state);
                for (path, request) in requests {
                    let sessions: Vec<_> = request.snapshot.iter().map(Arc::as_ref).collect();
                    let result = write(&path, &sessions).map_err(|e| format!("会话保存失败：{e}"));
                    let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
                    state.writing.remove(&path);
                    if let Err(error) = &result {
                        let _ = tx.send(error.clone());
                        state.failed.insert(path, (request.snapshot, error.clone()));
                    } else {
                        state.failed.remove(&path);
                    }
                    let _ = request.ack.send(result);
                }
                signal.notify_all();
            }
        });
        Self {
            shared,
            thread: Some(thread),
            errors,
        }
    }
}
impl SessionWriter {
    pub fn queue(&self, dir: &Path, vault: &Path, sessions: Vec<Session>) {
        self.checkpoint(dir, vault, sessions.into_iter().map(Arc::new).collect());
    }
    /// The acknowledgement is specific to this version. A superseded request
    /// disconnects its receiver, so it can never authorize a document write.
    pub fn checkpoint(&self, dir: &Path, vault: &Path, snapshot: Snapshot) -> Checkpoint {
        let (ack, receiver) = mpsc::channel();
        let (lock, signal) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .queued
            .insert(sessions_path(dir, vault), WriteRequest { snapshot, ack });
        signal.notify_all();
        receiver
    }
    /// Prefer a newer in-memory version over stale disk state on rapid switches.
    pub fn load(&self, dir: &Path, vault: &Path) -> Result<Snapshot> {
        let path = sessions_path(dir, vault);
        let state = self.shared.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(request) = state.queued.get(&path) {
            return Ok(request.snapshot.clone());
        }
        if let Some(snapshot) = state.writing.get(&path) {
            return Ok(snapshot.clone());
        }
        if let Some((snapshot, _)) = state.failed.get(&path) {
            let snapshot = snapshot.clone();
            drop(state);
            self.checkpoint(dir, vault, snapshot.clone());
            return Ok(snapshot);
        }
        drop(state);
        Ok(load_sessions(dir, vault)?
            .into_iter()
            .map(Arc::new)
            .collect())
    }
    pub fn flush(&self) -> Result<()> {
        let (lock, signal) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !state.writing.is_empty() || !state.queued.is_empty() {
            state = signal.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        if let Some((_, error)) = state.failed.values().next() {
            bail!("{error}");
        }
        Ok(())
    }
}
impl Drop for SessionWriter {
    fn drop(&mut self) {
        let (lock, signal) = &*self.shared;
        lock.lock().unwrap_or_else(|e| e.into_inner()).stopping = true;
        signal.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
