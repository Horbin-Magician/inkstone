//! Per-vault review checkpoints live in local app data, outside the notebook.
use super::{Proposal, Status};
use anyhow::{Context, Result};
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
};

fn reviews_path(dir: &Path, vault: &Path) -> PathBuf {
    dir.join("reviews").join(format!(
        "{}.json",
        inkstone_tools::hash(&vault.to_string_lossy())
    ))
}

fn load_reviews(dir: &Path, vault: &Path) -> Result<Vec<Proposal>> {
    let bytes = match std::fs::read(reviews_path(dir, vault)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e.into()),
    };
    let mut proposals: Vec<Proposal> =
        serde_json::from_slice(&bytes).context("审阅记录损坏，未覆盖原文件")?;
    for proposal in &mut proposals {
        if proposal.status == Status::Applying {
            proposal.status = Status::Interrupted;
        }
    }
    Ok(proposals)
}

fn write<T: serde::Serialize + ?Sized>(path: &Path, value: &T) -> Result<()> {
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
        file.write_all(&serde_json::to_vec(value)?)?;
        file.sync_all()?;
        std::fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}
/// Serializes and writes on one worker. Pending snapshots coalesce per vault,
/// so switching vaults cannot discard the previous vault's last checkpoint.
pub struct Writer {
    shared: std::sync::Arc<(std::sync::Mutex<PendingWrites>, std::sync::Condvar)>,
    thread: Option<std::thread::JoinHandle<()>>,
    pub errors: std::sync::mpsc::Receiver<String>,
}
type Snapshot = Vec<Arc<Proposal>>;
pub type Checkpoint = mpsc::Receiver<Result<(), String>>;
struct WriteRequest {
    snapshot: Snapshot,
    ack: mpsc::Sender<Result<(), String>>,
}
#[derive(Default)]
struct PendingWrites {
    queued: BTreeMap<PathBuf, WriteRequest>,
    writing: BTreeMap<PathBuf, Snapshot>,
    failed: BTreeMap<PathBuf, Snapshot>,
    stopping: bool,
}
impl Default for Writer {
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
                    let proposals: Vec<_> = request.snapshot.iter().map(Arc::as_ref).collect();
                    let result =
                        write(&path, &proposals).map_err(|e| format!("审阅记录保存失败：{e}"));
                    let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
                    state.writing.remove(&path);
                    if let Err(error) = &result {
                        let _ = tx.send(error.clone());
                        state.failed.insert(path, request.snapshot);
                    } else {
                        state.failed.remove(&path);
                    }
                    let _ = request.ack.send(result);
                }
            }
        });
        Self {
            shared,
            thread: Some(thread),
            errors,
        }
    }
}
impl Writer {
    /// The acknowledgement is specific to this version. A superseded request
    /// disconnects its receiver, so it can never authorize a document write.
    pub fn checkpoint(&self, dir: &Path, vault: &Path, snapshot: Snapshot) -> Checkpoint {
        let (ack, receiver) = mpsc::channel();
        let (lock, signal) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .queued
            .insert(reviews_path(dir, vault), WriteRequest { snapshot, ack });
        signal.notify_one();
        receiver
    }
    /// Prefer a newer in-memory version over stale disk state on rapid switches.
    pub fn load(&self, dir: &Path, vault: &Path) -> Result<Snapshot> {
        let path = reviews_path(dir, vault);
        let state = self.shared.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(request) = state.queued.get(&path) {
            return Ok(request.snapshot.clone());
        }
        if let Some(snapshot) = state.writing.get(&path) {
            return Ok(snapshot.clone());
        }
        if let Some(snapshot) = state.failed.get(&path) {
            let snapshot = snapshot.clone();
            drop(state);
            self.checkpoint(dir, vault, snapshot.clone());
            return Ok(snapshot);
        }
        drop(state);
        Ok(load_reviews(dir, vault)?
            .into_iter()
            .map(Arc::new)
            .collect())
    }
}
impl Drop for Writer {
    fn drop(&mut self) {
        let (lock, signal) = &*self.shared;
        lock.lock().unwrap_or_else(|e| e.into_inner()).stopping = true;
        signal.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::review::tests::proposal;

    #[test]
    fn writer_flushes_each_vault_and_never_replays_interrupted_edits() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (Path::new("a"), Path::new("b"));
        {
            let writer = Writer::default();
            for i in 0..10 {
                let mut item = proposal("old", &i.to_string());
                item.status = Status::Applying;
                writer.checkpoint(dir.path(), a, vec![Arc::new(item)]);
                writer.checkpoint(dir.path(), b, vec![Arc::new(proposal("old", "b"))]);
            }
        }
        let items = load_reviews(dir.path(), a).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].changes.changes[0].after, "9");
        assert_eq!(items[0].status, Status::Interrupted);
        assert_eq!(
            load_reviews(dir.path(), b).unwrap()[0].status,
            Status::Pending
        );
        std::fs::write(reviews_path(dir.path(), b), b"invalid json").unwrap();
        assert!(load_reviews(dir.path(), b).is_err());
    }

    #[test]
    fn failed_checkpoint_retries_only_the_affected_vault() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (Path::new("a"), Path::new("b"));
        let writer = Writer::default();
        let path = reviews_path(dir.path(), a);
        std::fs::create_dir_all(&path).unwrap();
        let ack = writer.checkpoint(dir.path(), a, vec![Arc::new(proposal("old", "new"))]);
        assert!(ack.recv().unwrap().is_err());
        assert!(writer.errors.try_recv().is_ok());
        assert!(writer.load(dir.path(), b).unwrap().is_empty());
        std::fs::remove_dir(path).unwrap();
        assert_eq!(writer.load(dir.path(), a).unwrap().len(), 1);
        drop(writer);
        assert_eq!(load_reviews(dir.path(), a).unwrap().len(), 1);
    }
}
