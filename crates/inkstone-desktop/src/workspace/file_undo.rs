//! Session-local history of completed filesystem operations. Only an exclusive
//! worker may consume the latest entry, and only after the inverse succeeds.
use super::*;
use inkstone_core::vault::{FileRevision, TrashEntry};
use std::collections::VecDeque;
use std::path::Path;

const HISTORY_LIMIT: usize = 50;

#[derive(Clone)]
pub(super) enum FileUndo {
    Move {
        original: PathBuf,
        current: PathBuf,
        folder: bool,
        revision: FileRevision,
    },
    Restore(TrashEntry),
}

#[derive(Default)]
pub(super) struct FileHistory(VecDeque<FileUndo>);

impl FileHistory {
    pub(super) fn push(&mut self, entry: FileUndo) {
        if self.0.len() == HISTORY_LIMIT {
            self.0.pop_front();
        }
        self.0.push_back(entry);
    }

    // An atomic save replaces the inode. Carry the new revision through all
    // prior moves of this object, including nested folder moves and path reuse.
    pub(super) fn replaced(&mut self, before: &FileRevision, after: &FileRevision) {
        for item in &mut self.0 {
            if let FileUndo::Move { revision, .. } = item
                && revision == before
            {
                *revision = after.clone();
            }
        }
    }

    pub(super) fn restored(&mut self, stored: &Path) {
        self.0
            .retain(|item| !matches!(item, FileUndo::Restore(entry) if entry.stored == stored));
    }

    pub(super) fn label(&self) -> Option<String> {
        Some(match self.0.back()? {
            FileUndo::Move {
                original, current, ..
            } => {
                let action = if original.parent() == current.parent() {
                    "重命名"
                } else {
                    "移动"
                };
                format!(
                    "撤回{action}：{} → {}",
                    current.display(),
                    original.display()
                )
            }
            FileUndo::Restore(entry) => format!("撤回删除：{}", entry.original.display()),
        })
    }

    pub(super) fn complete_undo(&mut self) {
        self.0.pop_back();
    }
}

impl Workspace {
    pub(super) fn undo_file_operation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading
            || self.modal_is_open()
            || self.ui.tree_name.is_some()
            || !self.file_operation_ready(cx)
        {
            return;
        }
        let Some(entry) = self.file_history.0.back().cloned() else {
            self.notifications.publish("没有可撤回的文件操作。".into());
            cx.notify();
            return;
        };
        self.flush_document_views(window, cx);
        let (target, folder) = match &entry {
            FileUndo::Move {
                original, folder, ..
            } => (original, *folder),
            FileUndo::Restore(entry) => (&entry.original, entry.directory),
        };
        // A new unsaved document may reserve the original path even before it
        // exists on disk. Never join unrelated document owners during undo.
        if self
            .tabs
            .iter()
            .any(|tab| tab.path == *target || (folder && tab.path.starts_with(target)))
        {
            self.notifications
                .publish(format!("原路径已在使用，无法撤回：{}", target.display()));
            cx.notify();
            return;
        }
        match entry {
            FileUndo::Move {
                original,
                current,
                folder,
                revision,
            } => {
                self.change_tree_path(current, Some(original), folder, Some(revision), window, cx);
            }
            FileUndo::Restore(entry) => self.restore_entry(entry, true, window, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use std::fs;

    fn workspace(cx: &mut TestAppContext) -> (tempfile::TempDir, Vault, WindowHandle<Workspace>) {
        cx.update(gpui_kit::init);
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("vault");
        fs::create_dir_all(root.join("folder")).unwrap();
        fs::write(root.join("a.md"), "first").unwrap();
        let vault = Vault::open(&root, temp.path().join("recovery")).unwrap();
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, _, cx| {
                w.vault = Some(vault.clone());
                w.index = Arc::new(Index::build(&vault).unwrap());
                w.files = w.index.note_paths();
                w.ui.folders = vault.folders().unwrap();
                w.ui.prefs.left_open = true;
                w.sync_index_ui(cx);
            })
            .unwrap();
        (temp, vault, handle)
    }

    #[gpui::test]
    fn rename_and_delete_undo_in_order_without_clobbering_a_new_file(cx: &mut TestAppContext) {
        let (_temp, vault, handle) = workspace(cx);
        let path = Path::new("folder/b.md");
        handle
            .update(cx, |w, window, cx| {
                w.add_tab("a.md".into(), Some("first".into()), false, window, cx);
                w.manage_named_note(w.tabs[0].id, false, "folder/b.md".into(), window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                w.manage_note(true, window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        assert!(!vault.root.join(path).exists());
        fs::write(vault.root.join(path), "second").unwrap();
        handle
            .update(cx, |w, window, cx| w.execute_command(118, window, cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(vault.read(path).unwrap().unwrap(), "second");
        let other = vault.trash_file(path).unwrap();
        handle
            .update(cx, |w, window, cx| {
                assert_eq!(w.file_history.0.len(), 2);
                w.undo_file_operation(window, cx);
                w.undo_file_operation(window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(vault.read(path).unwrap().unwrap(), "first");
        assert!(other.exists());
        handle
            .update(cx, |w, window, cx| {
                assert!(w.files.contains(&path.to_owned()));
                assert_eq!(w.file_history.0.len(), 1);
                w.undo_file_operation(window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(vault.read(Path::new("a.md")).unwrap().unwrap(), "first");
        assert!(!vault.root.join(path).exists());
        handle
            .update(cx, |w, _, _| assert!(w.file_history.0.is_empty()))
            .unwrap();
    }

    #[gpui::test]
    fn folder_and_attachment_moves_preserve_sidecars_and_reject_replacements(
        cx: &mut TestAppContext,
    ) {
        let (_temp, vault, handle) = workspace(cx);
        let source = vault.root.join("folder/image.png");
        let dest = vault.root.join("folder/new.png");
        fs::write(&source, b"file").unwrap();
        fs::write(inkstone_core::properties::sidecar(&source), "rating: 3").unwrap();
        handle
            .update(cx, |w, window, cx| {
                w.manage_tree_path(
                    "folder/image.png".into(),
                    Some("folder/new.png".into()),
                    false,
                    window,
                    cx,
                );
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                w.manage_folder("folder".into(), Some("new".into()), window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| w.undo_file_operation(window, cx))
            .unwrap();
        cx.run_until_parked();
        let outside = vault.root.join("other.png");
        fs::rename(&dest, &outside).unwrap();
        fs::write(&dest, b"file").unwrap();
        handle
            .update(cx, |w, window, cx| w.undo_file_operation(window, cx))
            .unwrap();
        cx.run_until_parked();
        assert!(!source.exists());
        fs::remove_file(&dest).unwrap();
        fs::rename(outside, &dest).unwrap();
        handle
            .update(cx, |w, window, cx| w.undo_file_operation(window, cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(fs::read(&source).unwrap(), b"file");
        assert_eq!(
            fs::read_to_string(inkstone_core::properties::sidecar(&source)).unwrap(),
            "rating: 3"
        );
    }

    #[gpui::test]
    fn editor_undo_stays_local_and_tree_undo_follows_saved_moves(cx: &mut TestAppContext) {
        let (_temp, vault, handle) = workspace(cx);
        let undo = crate::shortcuts::command_default("ctrl-z");
        cx.update(|cx| cx.bind_keys([KeyBinding::new(&undo, gpui_component::input::Undo, None)]));
        let editor = handle
            .update(cx, |w, window, cx| {
                w.add_tab("a.md".into(), Some("first".into()), false, window, cx);
                w.manage_named_note(w.tabs[0].id, false, "b.md".into(), window, cx);
                w.tabs[0].save.editor.clone()
            })
            .unwrap();
        cx.run_until_parked();
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.simulate_resize(size(px(1100.), px(800.)));
        visual.update(|window, cx| {
            editor.update(cx, |s, cx| {
                s.focus(window, cx);
                s.set_selected_range(5..5, cx);
            });
            window.draw(cx).clear(cx);
        });
        visual.simulate_keystrokes("x");
        visual.simulate_keystrokes(&undo);
        editor.read_with(&visual, |s, _| assert_eq!(s.value(), "first"));
        visual.simulate_keystrokes("y");
        handle
            .update(&mut visual, |w, window, cx| {
                w.undo_file_operation(window, cx);
                assert!(!w.file_writes.operation_active());
                assert_eq!(w.file_history.0.len(), 1);
                w.save_current(window, cx);
            })
            .unwrap();
        visual.run_until_parked();
        assert_eq!(vault.read(Path::new("b.md")).unwrap().unwrap(), "firsty");
        handle
            .update(&mut visual, |w, window, cx| {
                w.tree.update(cx, |tree, cx| tree.focus(window, cx));
            })
            .unwrap();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        visual.simulate_keystrokes(&undo);
        visual.run_until_parked();
        handle
            .update(&mut visual, |w, _, _| {
                assert_eq!(
                    w.tabs[0].path,
                    Path::new("a.md"),
                    "{}",
                    w.notifications.text()
                );
                assert_eq!(*w.tabs[0].save.path.borrow(), Path::new("a.md"));
                assert!(w.file_history.0.is_empty());
            })
            .unwrap();
        assert_eq!(vault.read(Path::new("a.md")).unwrap().unwrap(), "firsty");
    }

    #[gpui::test]
    fn file_shortcut_reverses_automatic_link_updates(cx: &mut TestAppContext) {
        let (_temp, vault, handle) = workspace(cx);
        fs::write(vault.root.join("source.md"), "[[a]]").unwrap();
        handle
            .update(cx, |w, window, cx| {
                w.ui.prefs.always_update_links = true;
                w.add_tab("a.md".into(), Some("first".into()), false, window, cx);
                w.manage_named_note(w.tabs[0].id, false, "b.md".into(), window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        let source = Path::new("source.md");
        assert_eq!(vault.read(source).unwrap().unwrap(), "[[/b]]");
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.update(|window, cx| window.draw(cx).clear(cx));
        visual.simulate_keystrokes(&crate::shortcuts::command_default("ctrl-alt-z"));
        visual.run_until_parked();
        assert_eq!(vault.read(source).unwrap().unwrap(), "[[/a]]");
        assert!(vault.root.join("a.md").exists());
    }
}
