//! File-backed ratings shared by the folder table and property editor.
use super::{attachment_properties::AttachmentProperties, *};
use inkstone_core::properties::{self, RATING};
use std::path::Path;

fn rated_text(source: &str, units: u8, migrate: bool) -> anyhow::Result<String> {
    let exists = properties::parse(source).iter().any(|p| p.name == RATING);
    if migrate && exists {
        return Ok(source.to_owned());
    }
    let value = (f32::from(units) / 2.).to_string();
    properties::edit(source, exists.then_some(RATING), RATING, &value).map_err(anyhow::Error::msg)
}

enum Saved {
    Note(String),
    Attachment(AttachmentProperties),
}

fn write_rating(vault: &Vault, path: &Path, units: u8, migrate: bool) -> anyhow::Result<Saved> {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
    {
        let before = vault
            .read(path)?
            .ok_or_else(|| anyhow::anyhow!("找不到笔记。"))?;
        let text = rated_text(&before, units, migrate)?;
        if text != before {
            vault.save(path, Some(&before), &text)?;
        }
        Ok(Saved::Note(text))
    } else {
        let mut attachment = AttachmentProperties::open(&vault.file_path(path)?);
        let source = attachment
            .text()
            .ok_or_else(|| anyhow::anyhow!("无法读取附件属性。"))?;
        let text = rated_text(source, units, migrate)?;
        if text != source {
            attachment.save(text)?;
        }
        Ok(Saved::Attachment(attachment))
    }
}

pub(super) fn migrate(
    vault: &Vault,
    prefs: &mut inkstone_core::preferences::Preferences,
    warning: &mut Option<String>,
) {
    prefs.file_ratings.retain(|path, units| {
        if let Err(error) = write_rating(vault, path, *units, true) {
            warning
                .get_or_insert_with(String::new)
                .push_str(&format!(" 评级迁移失败（{}）：{error}", path.display()));
            true
        } else {
            false
        }
    });
}

impl Workspace {
    pub(super) fn set_file_rating(
        &mut self,
        path: &Path,
        units: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.loading && !self.file_writes.operation_active(),
            "文件操作进行中，请稍后重试。"
        );
        self.flush_document_views(window, cx);
        if let Some(tab) = self
            .tabs
            .iter()
            .find(|tab| tab.path == path && tab.preview.is_none())
        {
            anyhow::ensure!(
                !self.has_pending_input(tab.id, window, cx) && !tab.save.persistence.has_conflict(),
                "请先完成输入并处理笔记冲突。"
            );
            let editor = tab.save.editor.clone();
            let text = rated_text(&editor.read(cx).value(), units, false)?;
            editor.update(cx, |state, cx| state.replace_all(text, window, cx));
            self.document_changed(editor, window, cx);
            self.save_pending(window, cx);
        } else {
            let vault = self
                .vault
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("请先打开笔记库。"))?;
            match write_rating(vault, path, units, false)? {
                Saved::Note(text) => self.note_indexed_change(path.to_owned(), text, window, cx),
                Saved::Attachment(properties) => {
                    for tab in self.tabs.iter_mut().filter(|tab| tab.path == path) {
                        tab.attachment_properties = Some(properties.clone());
                    }
                    self.folder_metadata.invalidate_properties();
                }
            }
        }
        if self.ui.prefs.file_ratings.remove(path).is_some() {
            self.persist_workspace(cx);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use std::fs;

    #[gpui::test]
    fn default_rating_edits_as_a_number_and_preserves_open_drafts(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| {
                let path = Path::new("note.md");
                w.add_tab(path.into(), Some("草稿".into()), false, window, cx);
                w.edit_property(RATING, "0", window, cx);
                assert!(w.ui.property_original.is_none());
                for invalid in ["0.25", "5.5", "-1"] {
                    w.ui.property_value
                        .update(cx, |s, cx| s.set_value(invalid, window, cx));
                    w.save_property(window, cx);
                    assert!(w.ui.property_row.is_some());
                    assert!(!w.ui.property_error.is_empty());
                }
                w.ui.property_value
                    .update(cx, |s, cx| s.set_value("2.5", window, cx));
                w.save_property(window, cx);
                assert!(w.ui.property_row.is_none());
                let editor = w.current_pane().unwrap().read(cx).editor.clone();
                assert_eq!(
                    editor.read(cx).value().as_ref(),
                    "---\nrating: 2.5\n---\n草稿"
                );
                w.set_file_rating(path, 9, window, cx).unwrap();
                assert_eq!(
                    editor.read(cx).value().as_ref(),
                    "---\nrating: 4.5\n---\n草稿"
                );
            })
            .unwrap();
    }

    #[gpui::test]
    fn property_stars_support_half_steps_and_keyboard_before_saving(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(star_picker::init);
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| {
                w.add_tab("note.md".into(), Some("正文".into()), false, window, cx);
                w.edit_property(RATING, "0", window, cx);
            })
            .unwrap();
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let bounds = visual.debug_bounds("property-stars").unwrap();
        visual.simulate_click(
            point(bounds.left() + px(58.), bounds.center().y),
            Modifiers::default(),
        );
        for (key, expected) in [
            (None, "2.5"),
            (Some("right"), "3"),
            (Some("end"), "5"),
            (Some("home"), "0"),
            (Some("up"), "0.5"),
        ] {
            if let Some(key) = key {
                visual.simulate_keystrokes(key);
            }
            visual.run_until_parked();
            handle
                .update(&mut visual, |w, _, cx| {
                    assert_eq!(w.ui.property_value.read(cx).value().as_ref(), expected);
                    assert_eq!(
                        w.current_pane()
                            .unwrap()
                            .read(cx)
                            .editor
                            .read(cx)
                            .value()
                            .as_ref(),
                        "正文"
                    );
                })
                .unwrap();
        }
        let half_star = point(bounds.left() + px(6.), bounds.center().y);
        for expected in ["0", "0.5"] {
            visual.simulate_click(half_star, Modifiers::default());
            visual.run_until_parked();
            handle
                .update(&mut visual, |w, _, cx| {
                    assert_eq!(w.ui.property_value.read(cx).value().as_ref(), expected);
                })
                .unwrap();
        }
        handle
            .update(&mut visual, |w, window, cx| {
                w.save_property(window, cx);
                assert!(
                    w.current_pane()
                        .unwrap()
                        .read(cx)
                        .editor
                        .read(cx)
                        .value()
                        .contains("rating: 0.5")
                );
            })
            .unwrap();
    }

    #[test]
    fn migration_preserves_existing_properties_and_keeps_failed_entries() {
        let root = tempfile::tempdir().unwrap();
        let recovery = tempfile::tempdir().unwrap();
        let vault = Vault::open(root.path(), recovery.path()).unwrap();
        fs::write(root.path().join("a.md"), "---\nrating: 4\n---\n正文").unwrap();
        fs::write(root.path().join("b.pdf"), "PDF").unwrap();
        let mut prefs = inkstone_core::preferences::Preferences::default();
        for path in ["a.md", "b.pdf", "missing.md"] {
            prefs.file_ratings.insert(path.into(), 3);
        }
        let mut warning = None;
        migrate(&vault, &mut prefs, &mut warning);
        assert!(warning.unwrap().contains("missing.md"));
        assert_eq!(prefs.file_ratings.len(), 1);
        assert_eq!(
            vault.read(Path::new("a.md")).unwrap().unwrap(),
            "---\nrating: 4\n---\n正文"
        );
        assert_eq!(
            AttachmentProperties::open(&root.path().join("b.pdf")).text(),
            Some("---\nrating: 1.5\n---\n")
        );
    }
}
