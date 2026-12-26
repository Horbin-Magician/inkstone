//! A client supplies only replacement text. Baselines and file identities
//! always come from the authorized, immutable snapshot.
use super::*;

impl ToolHost {
    fn fully_read(&self, path: &Path) -> bool {
        let Some(note) = self.view.index.notes.get(path) else {
            return false;
        };
        let Some(reads) = self.reads.get(path) else {
            return false;
        };
        let mut ranges: Vec<_> = reads.iter().map(|&i| &self.sources[i].range).collect();
        ranges.sort_by_key(|r| r.start);
        let start = self
            .view
            .editor_for(path)
            .and_then(|e| e.selection.as_ref())
            .map_or(0, |r| r.start);
        let mut end = start;
        for range in ranges {
            if range.start > end {
                return false;
            }
            end = end.max(range.end);
        }
        end >= start + note.text.len()
    }

    pub(super) fn full_edit(
        &self,
        edit: Edit,
        create_only: bool,
    ) -> Result<(Change, Option<Source>)> {
        let Edit {
            path,
            content,
            reason,
        } = edit;
        self.view.check(&path)?;
        ensure!(!is_pdf(&path), "PDF 仅供查阅");
        let (before, after) = if let Some(note) = self.view.index.notes.get(&path) {
            ensure!(!create_only, "目标笔记已存在，请选择其他路径");
            ensure!(
                self.fully_read(&path),
                "必须先完整读取目标笔记或选区（使用 next_start 继续读取）"
            );
            match self.view.editor_for(&path) {
                Some(EditorSnapshot {
                    selection: Some(range),
                    text,
                    ..
                }) => {
                    let mut full = text.clone();
                    full.replace_range(range.clone(), &content);
                    (Some(text.clone()), full)
                }
                _ => (Some(note.text.clone()), content),
            }
        } else {
            ensure!(
                self.view.editor_for(&path).is_none()
                    && !self.view.vault.path(&path)?.try_exists()?,
                "目标文件已存在或未读取"
            );
            (None, content)
        };
        let source = self
            .reads
            .get(&path)
            .and_then(|ids| {
                ids.iter()
                    .map(|&i| &self.sources[i])
                    .min_by_key(|s| s.range.start)
            })
            .cloned();
        Ok((
            Change {
                path,
                before,
                after,
                reason: reason.unwrap_or_else(|| "笔记修改提案".into()),
            },
            source,
        ))
    }

    pub(super) fn replace(&self, edit: Replacement) -> Result<(Change, Option<Source>)> {
        let Replacement {
            path,
            source,
            original,
            replacement,
            reason,
        } = edit;
        self.view.check(&path)?;
        ensure!(!is_pdf(&path), "PDF 仅供查阅");
        ensure!(!original.is_empty(), "缺少待替换原文");
        let anchor = self
            .reads
            .get(&path)
            .into_iter()
            .flatten()
            .map(|&i| &self.sources[i])
            .find(|s| s.id == source)
            .context("必须使用本连接 read_note 返回的来源")?;
        let text = if let Some(e) = self.view.editor_for(&path) {
            &e.text
        } else {
            &self.view.index.notes.get(&path).context("笔记不存在")?.text
        };
        let excerpt = text.get(anchor.range.clone()).context("无效的来源范围")?;
        let at = excerpt.find(&original).context("来源中找不到原文")?;
        ensure!(
            excerpt.rfind(&original) == Some(at),
            "来源中原文不唯一，请提供更长原文或缩小读取范围"
        );
        let at = at + anchor.range.start;
        let mut after = text.clone();
        after.replace_range(at..at + original.len(), &replacement);
        Ok((
            Change {
                path,
                before: Some(text.clone()),
                after,
                reason,
            },
            Some(anchor.clone()),
        ))
    }

    pub(super) fn propose<T>(
        &self,
        edits: impl ExactSizeIterator<Item = T>,
        build: impl Fn(T) -> Result<(Change, Option<Source>)>,
    ) -> Result<Outcome> {
        ensure!(
            (1..=100).contains(&edits.len()),
            "每组提案须包含 1 到 100 篇笔记"
        );
        let mut paths = BTreeSet::new();
        let mut changes = ChangeSet::default();
        let mut sources = Vec::new();
        let mut before = 0;
        let mut after = 0;
        for edit in edits {
            let (change, source) = build(edit)?;
            let key = change
                .path
                .components()
                .map(|p| p.as_os_str().to_string_lossy().to_lowercase())
                .collect::<PathBuf>();
            ensure!(paths.insert(key), "同一组提案不能重复修改同一路径");
            ensure!(change.after.len() <= 1024 * 1024, "单篇提案超过 1 MiB");
            ensure!(change.reason.len() <= 2048, "修改原因超过 2048 字节");
            before += change.before.as_ref().map_or(0, String::len);
            after += change.after.len();
            ensure!(
                after <= 4 * 1024 * 1024 && before <= 16 * 1024 * 1024,
                "提案过大，请拆分为多个审阅组"
            );
            if let Some(source) = source {
                changes.sources.push(source.id.clone());
                sources.push(source);
            }
            changes.changes.push(change);
        }
        let previews = changes.previews();
        Ok(Outcome::Proposal {
            changes,
            sources,
            previews,
        })
    }
}
