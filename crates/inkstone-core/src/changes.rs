//! Conditional writes against exact snapshots.
use crate::vault::Vault;
use std::{collections::BTreeSet, path::PathBuf};

#[derive(Clone, Debug)]
pub struct Change {
    pub path: PathBuf,
    /// None means create exclusively; Some is the exact reviewed baseline.
    pub before: Option<String>,
    pub after: String,
}
#[derive(Clone, Debug, Default)]
pub struct ChangeSet {
    pub changes: Vec<Change>,
}
#[derive(Clone, Debug)]
pub enum ApplyStatus {
    Written,
    Conflict,
    Failed,
    NotExecuted,
}
#[derive(Clone, Debug, Default)]
pub struct ApplyReport {
    pub files: Vec<(PathBuf, ApplyStatus)>,
}
impl ChangeSet {
    /// Return the affected entry without exposing local filesystem details.
    pub fn validate(&self, vault: &Vault) -> Result<(), (usize, ApplyStatus)> {
        if self.changes.is_empty() || self.changes.len() > 100 {
            return Err((0, ApplyStatus::Failed));
        }
        let mut paths = BTreeSet::new();
        let mut bytes = 0usize;
        for (index, change) in self.changes.iter().enumerate() {
            let key = change.path.to_string_lossy().to_lowercase();
            bytes = bytes.saturating_add(change.after.len());
            if !paths.insert(key) || bytes > 4 * 1024 * 1024 {
                return Err((index, ApplyStatus::Failed));
            }
            let current = vault
                .read(&change.path)
                .map_err(|_| (index, ApplyStatus::Failed))?;
            if current != change.before {
                return Err((index, ApplyStatus::Conflict));
            }
        }
        Ok(())
    }
    /// Checks the complete set before starting, then checks each baseline again at
    /// the Vault write boundary. Stops on first failure; never rolls back new edits.
    pub fn apply(&self, vault: &Vault, cancelled: impl Fn() -> bool) -> ApplyReport {
        let mut report = ApplyReport {
            files: self
                .changes
                .iter()
                .map(|c| (c.path.clone(), ApplyStatus::NotExecuted))
                .collect(),
        };
        if let Err((index, failure)) = self.validate(vault) {
            if let Some(entry) = report.files.get_mut(index) {
                entry.1 = failure;
            }
            return report;
        }
        for (change, (_, status)) in self.changes.iter().zip(&mut report.files) {
            if cancelled() {
                break;
            }
            let result = match &change.before {
                Some(before) => vault.save(&change.path, Some(before), &change.after),
                None => vault.create(&change.path, &change.after),
            };
            match result {
                Ok(_) => *status = ApplyStatus::Written,
                Err(_) => {
                    *status = ApplyStatus::Failed;
                    break;
                }
            }
        }
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("notes")).unwrap();
        let vault = Vault::open(dir.path().join("notes"), dir.path().join("history")).unwrap();
        (dir, vault)
    }
    fn create(path: &str) -> Change {
        Change {
            path: path.into(),
            before: None,
            after: "新内容😀".into(),
        }
    }
    #[test]
    fn all_baselines_checked_before_any_write() {
        let (_dir, vault) = fixture();
        vault.create("b.md".as_ref(), "existing").unwrap();
        let set = ChangeSet {
            changes: vec![create("a.md"), create("b.md")],
        };
        let report = set.apply(&vault, || false);
        assert!(matches!(report.files[0].1, ApplyStatus::NotExecuted));
        assert!(matches!(report.files[1].1, ApplyStatus::Conflict));
        assert_eq!(vault.read("a.md".as_ref()).unwrap(), None);
        assert_eq!(
            vault.read("b.md".as_ref()).unwrap().as_deref(),
            Some("existing")
        );
    }
    #[test]
    fn cancellation_preserves_completed_write_and_replay_is_rejected() {
        let (_dir, vault) = fixture();
        let set = ChangeSet {
            changes: vec![create("a.md"), create("b.md")],
        };
        let report = set.apply(&vault, || vault.read("a.md".as_ref()).unwrap().is_some());
        assert!(matches!(report.files[0].1, ApplyStatus::Written));
        assert!(matches!(report.files[1].1, ApplyStatus::NotExecuted));
        assert!(set.validate(&vault).is_err());
    }
    #[test]
    fn stops_on_write_failure_and_keeps_completed_history() {
        let (_dir, vault) = fixture();
        let set = ChangeSet {
            changes: vec![create("a.md"), create("b.md"), create("c.md")],
        };
        let report = set.apply(&vault, || {
            if vault.read("a.md".as_ref()).unwrap().is_some() {
                std::fs::create_dir_all(vault.root.join("b.md")).unwrap();
            }
            false
        });
        assert!(matches!(report.files[0].1, ApplyStatus::Written));
        assert!(matches!(report.files[1].1, ApplyStatus::Failed));
        assert!(matches!(report.files[2].1, ApplyStatus::NotExecuted));
        assert!(vault.read("c.md".as_ref()).unwrap().is_none());
    }
    #[test]
    fn rejects_paths_and_case_collisions() {
        let (_dir, vault) = fixture();
        for changes in [
            vec![create("../escape.md")],
            vec![create("a.md"), create("A.md")],
        ] {
            assert!(ChangeSet { changes }.validate(&vault).is_err());
        }
    }
}
