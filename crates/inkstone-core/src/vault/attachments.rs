//! Attachment inventory and recoverable cleanup of suspected unused files.
use super::*;
use crate::{
    index,
    rendering::{self, Reference},
};
use std::collections::{BTreeMap, BTreeSet, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Image,
    Pdf,
    Media,
    Other,
}
impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Image => "图片",
            Self::Pdf => "PDF",
            Self::Media => "音视频",
            Self::Other => "其他",
        }
    }
}
#[derive(Clone, Debug)]
pub struct Attachment {
    pub path: PathBuf,
    pub bytes: u64,
    pub modified: SystemTime,
    pub kind: Kind,
    pub references: Vec<PathBuf>,
}
#[derive(Default)]
pub struct Inventory {
    pub entries: Vec<Attachment>,
    pub unreadable: usize,
}
pub fn kind(path: &Path) -> Kind {
    match path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
        .as_str()
    {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "avif" | "tif" | "tiff"
        | "ico" => Kind::Image,
        "pdf" => Kind::Pdf,
        "mp3" | "wav" | "ogg" | "m4a" | "mp4" | "webm" | "mov" | "flac" => Kind::Media,
        _ => Kind::Other,
    }
}
pub fn scan(vault: &Vault, drafts: &BTreeMap<PathBuf, String>) -> Result<Inventory, VaultError> {
    for path in drafts.keys() {
        Vault::validate_relative(path)?;
    }
    let files = vault.scan_files()?;
    let resolver = rendering::AssetResolver::new(&files);
    let mut uses: BTreeMap<PathBuf, BTreeSet<PathBuf>> = BTreeMap::new();
    let mut collect_references = |path: &Path, text: &str| {
        let parsed = index::parse(text);
        let refs = parsed
            .links
            .iter()
            .map(|link| (link.target.as_str(), true))
            .chain(
                parsed
                    .markdown_references
                    .iter()
                    .map(|(_, url)| (url.as_str(), false)),
            )
            .chain(
                parsed
                    .html_destinations
                    .iter()
                    .map(|(_, url)| (url.as_str(), false)),
            );
        let mut seen = HashSet::new();
        for (target, wiki) in refs.filter(|reference| seen.insert(*reference)) {
            if let Some(full) = resolver.resolve(
                &vault.root,
                &Reference {
                    from: path.to_owned(),
                    target: target.to_owned(),
                    wiki,
                },
            ) && let Ok(relative) = full.strip_prefix(&vault.root)
            {
                uses.entry(relative.into())
                    .or_default()
                    .insert(path.to_owned());
            }
        }
    };
    let mut pending_drafts: BTreeMap<_, _> = drafts.iter().collect();
    let mut unreadable = 0;
    let mut entries = vec![];
    for path in &files {
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("md"))
        {
            let disk = match vault.read(path) {
                Ok(text) => text,
                Err(_) => {
                    unreadable += 1;
                    None
                }
            };
            if let Some(text) = &disk {
                collect_references(path, text);
            }
            if let Some(draft) = pending_drafts.remove(path)
                && Some(draft) != disk.as_ref()
            {
                collect_references(path, draft);
            }
            continue;
        }
        let full = vault.regular_file_path(path)?;
        let meta = fs::symlink_metadata(full)?;
        if !meta.is_file() || is_reparse(&meta) {
            continue;
        }
        entries.push(Attachment {
            path: path.clone(),
            bytes: meta.len(),
            modified: meta.modified()?,
            kind: kind(path),
            references: Vec::new(),
        });
    }
    for (path, draft) in pending_drafts {
        collect_references(path, draft);
    }
    for entry in &mut entries {
        if let Some(references) = uses.remove(&entry.path) {
            entry.references.extend(references);
        }
    }
    entries.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    Ok(Inventory {
        entries,
        unreadable,
    })
}
/// Re-scan before moving; the whole captured file remains recoverable in owned trash.
pub fn trash_unused(
    vault: &Vault,
    expected: &Attachment,
    drafts: &BTreeMap<PathBuf, String>,
) -> Result<PathBuf, VaultError> {
    let current = scan(vault, drafts)?;
    if current.unreadable > 0 {
        return Err(io::Error::other("存在无法读取的笔记，不能可靠判断附件引用").into());
    }
    validate_unused(
        current.entries.iter().find(|e| e.path == expected.path),
        expected,
    )?;
    move_unused(vault, expected)
}

#[derive(Default, Debug)]
pub struct CleanupResult {
    pub trashed: Vec<PathBuf>,
    pub errors: Vec<(PathBuf, String)>,
}

/// Validate the complete preview before moving anything. Scan once per batch,
/// rather than once per image, and retain disk references as well as draft ones.
/// Individual move failures are reported without losing successful results.
pub fn trash_unused_images(
    vault: &Vault,
    expected: &[Attachment],
    drafts: &BTreeMap<PathBuf, String>,
) -> Result<CleanupResult, VaultError> {
    if expected.is_empty() {
        return Ok(CleanupResult::default());
    }
    let current = scan(vault, drafts)?;
    if current.unreadable > 0 {
        return Err(io::Error::other("存在无法读取的笔记，不能可靠判断图片引用").into());
    }
    let by_path: BTreeMap<_, _> = current.entries.iter().map(|e| (&e.path, e)).collect();
    let mut seen = BTreeSet::new();
    for entry in expected {
        if kind(&entry.path) != Kind::Image || !seen.insert(&entry.path) {
            return Err(io::Error::other("清理列表包含非图片或重复路径，请刷新").into());
        }
        validate_unused(by_path.get(&entry.path).copied(), entry)
            .map_err(|error| io::Error::other(format!("{}：{error}", entry.path.display())))?;
    }
    let mut result = CleanupResult::default();
    for entry in expected {
        match move_unused(vault, entry) {
            Ok(_) => result.trashed.push(entry.path.clone()),
            Err(error) => result.errors.push((entry.path.clone(), error.to_string())),
        }
    }
    Ok(result)
}

fn validate_unused(current: Option<&Attachment>, expected: &Attachment) -> Result<(), VaultError> {
    let current = current.ok_or_else(|| io::Error::other("附件已移动或消失，请刷新"))?;
    if !current.references.is_empty() {
        return Err(io::Error::other("附件已被笔记引用，已取消清理").into());
    }
    if current.bytes != expected.bytes || current.modified != expected.modified {
        return Err(io::Error::other("附件在预览后已变化，请刷新").into());
    }
    Ok(())
}

fn move_unused(vault: &Vault, expected: &Attachment) -> Result<PathBuf, VaultError> {
    let source = vault.regular_file_path(&expected.path)?;
    let meta = fs::symlink_metadata(&source)?;
    if !meta.is_file()
        || is_reparse(&meta)
        || meta.len() != expected.bytes
        || meta.modified()? != expected.modified
    {
        return Err(io::Error::other("附件在清理前已变化").into());
    }
    let entry = vault.create_trash_entry(&expected.path)?;
    write_new_synced(&entry.join("payload-name.json"), b"\"content\"")?;
    let dest = entry.join("content");
    move_with_properties(&source, &dest)?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_batch_only_moves_previewed_images_and_can_restore_them() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("vault")).unwrap();
        let vault = Vault::open(root.path().join("vault"), root.path().join("recovery")).unwrap();
        for name in [
            "unused.png",
            "scan.TIFF",
            "icon.ico",
            "used.jpg",
            "book.pdf",
        ] {
            fs::write(vault.root.join(name), name).unwrap();
        }
        fs::write(vault.root.join("note.md"), "![used](used.jpg)").unwrap();
        let candidates: Vec<_> = scan(&vault, &BTreeMap::new())
            .unwrap()
            .entries
            .into_iter()
            .filter(|e| e.kind == Kind::Image && e.references.is_empty())
            .collect();
        assert_eq!(candidates.len(), 3);
        // Files appearing after preview are never silently added to cleanup.
        fs::write(vault.root.join("new.png"), "new").unwrap();
        let result = trash_unused_images(&vault, &candidates, &BTreeMap::new()).unwrap();
        assert_eq!(result.trashed.len(), 3);
        assert!(result.errors.is_empty());
        for name in ["used.jpg", "book.pdf", "new.png"] {
            assert!(vault.root.join(name).exists());
        }
        for entry in vault.trash_entries().unwrap() {
            vault.restore_trash(&entry).unwrap();
        }
        for entry in candidates {
            assert_eq!(
                fs::read_to_string(vault.root.join(&entry.path)).unwrap(),
                entry.path.to_str().unwrap()
            );
        }
    }

    #[test]
    fn image_batch_rejects_stale_referenced_unreadable_and_invalid_previews_before_moving() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("vault")).unwrap();
        let vault = Vault::open(root.path().join("vault"), root.path().join("recovery")).unwrap();
        for name in ["a.png", "b.png", "other.pdf"] {
            fs::write(vault.root.join(name), "image").unwrap();
        }
        let inventory = scan(&vault, &BTreeMap::new()).unwrap();
        let images: Vec<_> = inventory
            .entries
            .iter()
            .filter(|e| e.kind == Kind::Image)
            .cloned()
            .collect();
        let assert_untouched = || {
            assert!(vault.root.join("a.png").exists());
            assert!(vault.root.join("b.png").exists());
            assert!(vault.trash_entries().unwrap().is_empty());
        };
        let drafts = BTreeMap::from([("note.md".into(), "![[b.png]]".into())]);
        assert!(trash_unused_images(&vault, &images, &drafts).is_err());
        assert_untouched();
        fs::write(vault.root.join("note.md"), "![disk](b.png)").unwrap();
        let drafts = BTreeMap::from([("note.md".into(), "reference removed but not saved".into())]);
        assert!(trash_unused_images(&vault, &images, &drafts).is_err());
        assert_untouched();
        fs::write(vault.root.join("note.md"), [255]).unwrap();
        assert!(trash_unused_images(&vault, &images, &drafts).is_err());
        assert_untouched();
        fs::remove_file(vault.root.join("note.md")).unwrap();
        assert!(trash_unused_images(&vault, &inventory.entries, &BTreeMap::new()).is_err());
        assert!(
            trash_unused_images(
                &vault,
                &[images[0].clone(), images[0].clone()],
                &BTreeMap::new()
            )
            .is_err()
        );
        assert_untouched();
        fs::write(vault.root.join("b.png"), "changed image").unwrap();
        assert!(trash_unused_images(&vault, &images, &BTreeMap::new()).is_err());
        assert_untouched();
    }

    #[test]
    fn repeated_targets_keep_wiki_and_markdown_resolution_distinct() {
        let root = std::env::temp_dir().join(format!("inkstone-attachment-repeat-{}", unique_id()));
        fs::create_dir_all(root.join("vault")).unwrap();
        let vault = Vault::open(root.join("vault"), root.join("recovery")).unwrap();
        for name in ["image a.png", "image%20a.png"] {
            fs::write(vault.root.join(name), b"fixture").unwrap();
        }
        let source =
            "![[image%20a.png]]\n\n![image](image%20a.png)\n\n<img src=\"image%20a.png\">\n\n";
        fs::write(vault.root.join("source.md"), source.repeat(20)).unwrap();
        let inventory = scan(&vault, &BTreeMap::new()).unwrap();
        assert_eq!(inventory.entries.len(), 2);
        for entry in inventory.entries {
            assert_eq!(entry.references, vec![PathBuf::from("source.md")]);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn attachment_names_cannot_collide_with_trash_metadata() {
        let root = std::env::temp_dir().join(format!("inkstone-attachments-{}", unique_id()));
        fs::create_dir_all(root.join("vault")).unwrap();
        let vault = Vault::open(root.join("vault"), root.join("recovery")).unwrap();
        for name in ["original-path.json", "payload-name.json", "content"] {
            fs::write(vault.root.join(name), b"original attachment").unwrap();
            let entry = scan(&vault, &BTreeMap::new())
                .unwrap()
                .entries
                .into_iter()
                .find(|e| e.path == Path::new(name))
                .unwrap();
            trash_unused(&vault, &entry, &BTreeMap::new()).unwrap();
            let trashed = vault
                .trash_entries()
                .unwrap()
                .into_iter()
                .find(|e| e.original == Path::new(name))
                .unwrap();
            vault.restore_trash(&trashed).unwrap();
            assert_eq!(
                fs::read(vault.root.join(name)).unwrap(),
                b"original attachment"
            );
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn decoded_destinations_and_drafts_remain_protected() {
        let root =
            std::env::temp_dir().join(format!("inkstone-attachment-escapes-{}", unique_id()));
        fs::create_dir_all(root.join("vault")).unwrap();
        let vault = Vault::open(root.join("vault"), root.join("recovery")).unwrap();
        for name in ["a(b).png", "a&b.png", "unused.png"] {
            fs::write(vault.root.join(name), b"fixture").unwrap();
        }
        let source = "![escaped](a\\(b\\).png)\n![entity](a&amp;b.png)\n\n[unused-definition]: a(b).png\n\n`![code](unused.png)`\n\n%% ![comment](unused.png) %%";
        fs::write(vault.root.join("source.md"), source).unwrap();
        let inventory = scan(&vault, &BTreeMap::new()).unwrap();
        for entry in &inventory.entries {
            if entry.path == Path::new("unused.png") {
                assert!(entry.references.is_empty());
            } else {
                assert_eq!(entry.references, vec![PathBuf::from("source.md")]);
                assert!(trash_unused(&vault, entry, &BTreeMap::new()).is_err());
            }
        }
        let drafts = BTreeMap::from([("source.md".into(), "![draft](unused.png)".into())]);
        let changed = scan(&vault, &drafts).unwrap();
        for entry in &changed.entries {
            assert_eq!(entry.references, vec![PathBuf::from("source.md")]);
            assert!(trash_unused(&vault, entry, &drafts).is_err());
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn inventory_counts_markdown_wiki_html_and_unsaved_references() {
        let root = std::env::temp_dir().join(format!("inkstone-attachments-{}", unique_id()));
        fs::create_dir_all(root.join("vault/附件")).unwrap();
        let vault = Vault::open(root.join("vault"), root.join("recovery")).unwrap();
        for p in ["图片 a.png", "参考.pdf", "unused.bin"] {
            fs::write(vault.root.join("附件").join(p), [0, 255, 1]).unwrap();
        }
        fs::write(
            vault.root.join("a.md"),
            "![[附件/图片 a.png]]\n\n[资料][pdf]\n\n[pdf]: 附件/参考.pdf\n",
        )
        .unwrap();
        fs::write(vault.root.join("b.md"), "<img src=\"附件/图片%20a.png\">\n").unwrap();
        let inventory = scan(&vault, &BTreeMap::new()).unwrap();
        assert_eq!(inventory.entries.len(), 3);
        let image = inventory
            .entries
            .iter()
            .find(|e| e.kind == Kind::Image)
            .unwrap();
        assert_eq!(image.references.len(), 2);
        assert!(trash_unused(&vault, image, &BTreeMap::new()).is_err());
        let unused = inventory
            .entries
            .iter()
            .find(|e| e.references.is_empty())
            .unwrap();
        let drafts = BTreeMap::from([("a.md".into(), "[新增](附件/unused.bin)".into())]);
        assert!(trash_unused(&vault, unused, &drafts).is_err());
        let original = fs::read(vault.root.join(&unused.path)).unwrap();
        trash_unused(&vault, unused, &BTreeMap::new()).unwrap();
        assert!(!vault.root.join(&unused.path).exists());
        let entry = vault.trash_entries().unwrap().pop().unwrap();
        vault.restore_trash(&entry).unwrap();
        assert_eq!(fs::read(vault.root.join(&unused.path)).unwrap(), original);
        fs::write(vault.root.join(&unused.path), "changed length").unwrap();
        assert!(trash_unused(&vault, unused, &BTreeMap::new()).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn unreadable_notes_block_cleanup_and_trash_restore_never_overwrites() {
        let root = std::env::temp_dir().join(format!("inkstone-attachments-{}", unique_id()));
        fs::create_dir_all(root.join("vault")).unwrap();
        let vault = Vault::open(root.join("vault"), root.join("recovery")).unwrap();
        fs::write(vault.root.join("x.pdf"), "PDF").unwrap();
        let entry = scan(&vault, &BTreeMap::new())
            .unwrap()
            .entries
            .pop()
            .unwrap();
        fs::write(vault.root.join("bad.md"), [255]).unwrap();
        assert!(trash_unused(&vault, &entry, &BTreeMap::new()).is_err());
        let drafts = BTreeMap::from([("bad.md".into(), "readable draft".into())]);
        assert!(trash_unused(&vault, &entry, &drafts).is_err());
        fs::write(vault.root.join("bad.md"), "ok").unwrap();
        trash_unused(&vault, &entry, &BTreeMap::new()).unwrap();
        fs::write(vault.root.join("x.pdf"), "new").unwrap();
        assert!(
            vault
                .restore_trash(&vault.trash_entries().unwrap()[0])
                .is_err()
        );
        assert_eq!(fs::read_to_string(vault.root.join("x.pdf")).unwrap(), "new");
        fs::remove_dir_all(root).unwrap();
    }
}
