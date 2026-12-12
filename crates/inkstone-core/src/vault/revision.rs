//! Filesystem identity shared by rename recovery and session-local file undo.
use super::*;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Identity {
    volume: u64,
    file: u64,
    created: Option<SystemTime>,
}
pub(super) fn identity(path: &Path) -> Result<Identity, VaultError> {
    identify(path, &fs::symlink_metadata(path)?)
}

fn identify(_path: &Path, meta: &fs::Metadata) -> Result<Identity, VaultError> {
    if is_reparse(meta) || (!meta.is_file() && !meta.is_dir()) {
        return Err(VaultError::InvalidPath);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(Identity {
            volume: meta.dev(),
            file: meta.ino(),
            created: meta.created().ok(),
        })
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        };
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(_path)?;
        let (volume, high, low) = SaveGuard::identity(&file)?;
        Ok(Identity {
            volume: volume.into(),
            file: (u64::from(high) << 32) | u64::from(low),
            created: meta.created().ok(),
        })
    }
}

/// A directory keeps its identity as children come and go. For regular files
/// also track in-place edits without retaining or re-reading attachment bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRevision {
    identity: Identity,
    file: Option<(u64, SystemTime)>,
}

impl Vault {
    pub fn file_revision(&self, relative: &Path) -> Result<FileRevision, VaultError> {
        let path = self.regular_file_path(relative)?;
        let meta = fs::symlink_metadata(&path)?;
        let identity = identify(&path, &meta)?;
        let file = if meta.is_file() {
            Some((meta.len(), meta.modified()?))
        } else {
            None
        };
        Ok(FileRevision { identity, file })
    }

    /// Undo creation only while the original object is still unchanged.
    /// Even empty directories and untouched files remain recoverable.
    pub fn trash_created(
        &self,
        relative: &Path,
        expected: &FileRevision,
    ) -> Result<(), VaultError> {
        if self.file_revision(relative)? != *expected {
            return Err(io::Error::other("文件已修改或替换，无法撤回新建操作。").into());
        }
        if expected.file.is_none() {
            if fs::read_dir(self.folder_path(relative)?)?
                .next()
                .transpose()?
                .is_some()
            {
                return Err(io::Error::other("文件夹已包含内容，无法撤回新建操作。").into());
            }
            self.trash_folder(relative)?;
        } else {
            self.trash_file(relative)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creation_undo_rejects_edits_replacements_and_nonempty_folders() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("vault");
        fs::create_dir(&root).unwrap();
        let vault = Vault::open(&root, temp.path().join("recovery")).unwrap();
        let dir = Path::new("folder");
        vault.create_folder(dir).unwrap();
        let folder = vault.file_revision(dir).unwrap();
        let file = dir.join("image.png");
        fs::write(root.join(&file), b"original").unwrap();
        let original = vault.file_revision(&file).unwrap();
        assert!(vault.trash_created(dir, &folder).is_err());
        fs::rename(root.join(&file), root.join("moved.png")).unwrap();
        assert_eq!(
            vault.file_revision(Path::new("moved.png")).unwrap(),
            original
        );
        fs::write(root.join(&file), b"original").unwrap();
        assert!(vault.trash_created(&file, &original).is_err());
        let replacement = vault.file_revision(&file).unwrap();
        fs::write(root.join(&file), b"edited").unwrap();
        assert!(vault.trash_created(&file, &replacement).is_err());
        assert_eq!(fs::read(root.join(&file)).unwrap(), b"edited");
        let edited = vault.file_revision(&file).unwrap();
        vault.trash_created(&file, &edited).unwrap();
        vault.trash_created(dir, &folder).unwrap();
        assert!(!root.join(dir).exists());
        assert_eq!(vault.trash_entries().unwrap().len(), 2);
    }
}
