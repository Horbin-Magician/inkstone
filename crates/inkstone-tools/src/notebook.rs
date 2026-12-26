//! Scoped notebook snapshots and edit proposals. Only the workspace may apply edits.
mod proposals;
use crate::{
    Call,
    request::{Edit, Replacement},
};

#[cfg(test)]
mod tests;

use anyhow::{Context, Result, bail, ensure};
use inkstone_core::{
    changes::{Change, ChangeSet},
    index::Index,
    properties::{self, parsed_markdown},
    vault::{Vault, is_markdown, is_pdf},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{ErrorKind, Read},
    ops::Range,
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Scope {
    Notes(Vec<PathBuf>),
    Folder(PathBuf),
    Vault,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Source {
    pub id: String,
    pub path: PathBuf,
    pub hash: String,
    pub range: Range<usize>,
    pub from_editor: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub parsed_pdf: bool,
}
pub fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}
pub fn relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path.components().all(|part| {
            let Component::Normal(name) = part else {
                return false;
            };
            let name = name.to_string_lossy();
            !name.starts_with('.') && !name.contains(['\\', ':', '\0'])
        })
}
fn is_excluded(path: &Path, excluded: &[PathBuf]) -> bool {
    let lower = PathBuf::from(path.to_string_lossy().to_lowercase());
    excluded
        .iter()
        .any(|p| lower.starts_with(p.to_string_lossy().to_lowercase()))
}
impl Scope {
    pub fn allows(&self, path: &Path, excluded: &[PathBuf]) -> bool {
        relative(path)
            && (is_pdf(path) || is_markdown(path))
            && !is_excluded(path, excluded)
            && match self {
                Self::Notes(paths) => paths.iter().any(|p| p == path),
                Self::Folder(folder) => relative(folder) && path.starts_with(folder),
                Self::Vault => true,
            }
    }
}
const MAX_NOTE_BYTES: usize = 4 * 1024 * 1024;

fn read_indexable_note(vault: &Vault, path: &Path) -> Result<Option<String>> {
    let path = match vault.file_path(path) {
        Err(inkstone_core::vault::VaultError::Io(e)) if e.kind() == ErrorKind::NotFound => {
            return Ok(None);
        }
        result => result?,
    };
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let size = file.metadata()?.len();
    if size > MAX_NOTE_BYTES as u64 {
        return Ok(None);
    }
    // Bound the actual read as well: the opened file can grow after metadata().
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(MAX_NOTE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_NOTE_BYTES {
        return Ok(None);
    }
    Ok(Some(String::from_utf8(bytes).map_err(|_| {
        inkstone_core::vault::VaultError::InvalidUtf8
    })?))
}

fn read_pdf_text(path: &Path, cancel: &AtomicBool) -> Result<String> {
    let document = lopdf::Document::load(path).context("无法读取 PDF")?;
    let mut headings = BTreeMap::<usize, Vec<_>>::new();
    if let Ok(outline) = document.get_toc() {
        for entry in outline.toc {
            headings.entry(entry.page).or_default().push(entry);
        }
    }
    let mut text = String::new();
    for page in document.get_pages().keys() {
        ensure!(!cancel.load(Ordering::Relaxed), "共享已停止");
        if let Some(entries) = headings.get(&(*page as usize)) {
            for entry in entries {
                text.push_str(&"#".repeat(entry.level.clamp(1, 6)));
                text.push(' ');
                text.push_str(&entry.title);
                text.push('\n');
            }
        }
        text.push_str(&document.extract_text(&[*page])?);
        text.push('\n');
        anyhow::ensure!(text.len() <= MAX_NOTE_BYTES, "PDF 正文过大");
    }
    anyhow::ensure!(
        !text.trim().is_empty(),
        "PDF 没有可提取的文本，请先生成解析附件"
    );
    Ok(text)
}

/// Full Markdown text stays on the desktop to reconstruct a proposal around
/// the selection. The PDF reader supplies only its selected text.
pub struct EditorSnapshot {
    pub path: PathBuf,
    pub text: String,
    pub selection: Option<Range<usize>>,
}

pub struct Snapshot {
    vault: Vault,
    scope: Scope,
    excluded: Vec<PathBuf>,
    index: Index,
    editor: Option<EditorSnapshot>,
    parsed_pdfs: BTreeSet<PathBuf>,
    pdf_errors: BTreeMap<PathBuf, String>,
    pdf_properties: BTreeMap<PathBuf, String>,
}

impl Snapshot {
    /// Capture once per explicit grant, off the UI thread. Later tab switches
    /// or selections must never widen this grant.
    pub fn capture(
        vault: Vault,
        mut scope: Scope,
        excluded: Vec<PathBuf>,
        mut editor: Option<EditorSnapshot>,
        cache: &Index,
        cancel: &AtomicBool,
    ) -> Result<Arc<Self>> {
        ensure!(
            excluded.iter().all(|p| relative(p)),
            "排除项须为库内相对路径"
        );
        match &mut scope {
            Scope::Notes(paths) => {
                paths.sort();
                paths.dedup();
                ensure!(
                    !paths.is_empty()
                        && paths
                            .iter()
                            .all(|p| relative(p) && (is_pdf(p) || is_markdown(p))),
                    "请提供有效的笔记或 PDF 路径"
                );
            }
            Scope::Folder(path) => {
                ensure!(
                    relative(path) && vault.folder_path(path)?.is_dir(),
                    "请提供有效的库内文件夹"
                );
            }
            Scope::Vault => (),
        }
        let reader_selection = editor.as_ref().is_some_and(|e| is_pdf(&e.path));
        if let Some(e) = &mut editor {
            if let Some(pdf) = properties::parsed_pdf_source(&e.path) {
                ensure!(!is_excluded(&e.path, &excluded), "解析附件已排除");
                vault.path(&e.path)?;
                e.path = pdf;
            } else if reader_selection {
                ensure!(e.selection.is_some(), "PDF 阅读器快照须指定选区");
            }
            ensure!(scope.allows(&e.path, &excluded), "当前文件不在共享范围内");
            if let Some(range) = &e.selection {
                ensure!(
                    !range.is_empty() && e.text.get(range.clone()).is_some(),
                    "选区已失效"
                );
                ensure!(
                    matches!(&scope, Scope::Notes(paths) if paths.len()==1),
                    "共享选区时只能指定当前文件"
                );
            }
        }
        let paths = match &scope {
            Scope::Notes(paths) => paths.clone(),
            _ => vault.scan_files()?,
        };
        let mut updates = Vec::new();
        let mut parsed_pdfs = BTreeSet::new();
        let mut pdf_errors = BTreeMap::new();
        let mut pdf_properties = BTreeMap::new();
        for path in paths {
            ensure!(!cancel.load(Ordering::Relaxed), "共享已停止");
            if !scope.allows(&path, &excluded) {
                continue;
            }
            let active = editor.as_ref().filter(|e| e.path == path);
            let text = if is_pdf(&path) {
                let pdf = match vault.file_path(&path) {
                    Ok(file) => file,
                    Err(inkstone_core::vault::VaultError::Io(e))
                        if e.kind() == ErrorKind::NotFound =>
                    {
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                };
                let meta = properties::sidecar(&path);
                if active.is_none_or(|e| e.selection.is_none())
                    && !is_excluded(&meta, &excluded)
                    && let Some(yaml) = read_indexable_note(&vault, &meta)?
                {
                    pdf_properties.insert(path.clone(), yaml);
                }
                let parsed = parsed_markdown(&path);
                let body = (|| -> Result<String> {
                    if let Some(e) = active {
                        if !reader_selection {
                            parsed_pdfs.insert(path.clone());
                        }
                        return e.visible();
                    }
                    if !is_excluded(&parsed, &excluded) && vault.path(&parsed)?.try_exists()? {
                        parsed_pdfs.insert(path.clone());
                        return read_indexable_note(&vault, &parsed)?
                            .context("解析附件不存在或过大");
                    }
                    read_pdf_text(&pdf, cancel)
                })();
                body.unwrap_or_else(|error| {
                    pdf_errors.insert(path.clone(), error.to_string());
                    String::new()
                })
            } else if let Some(e) = active {
                vault.path(&path)?;
                e.visible()?
            } else {
                let Some(text) = read_indexable_note(&vault, &path)? else {
                    continue;
                };
                text
            };
            updates.push((path, text));
        }
        ensure!(!cancel.load(Ordering::Relaxed), "共享已停止");
        let index = cache.scoped_snapshot(updates);
        Ok(Arc::new(Self {
            vault,
            scope,
            excluded,
            index,
            editor,
            parsed_pdfs,
            pdf_errors,
            pdf_properties,
        }))
    }

    pub fn note_count(&self) -> usize {
        self.index.notes.len()
    }

    pub fn session(self: &Arc<Self>, prefix: String) -> ToolHost {
        ToolHost {
            view: self.clone(),
            prefix,
            sources: Vec::new(),
            reads: BTreeMap::new(),
        }
    }

    fn editor_for(&self, path: &Path) -> Option<&EditorSnapshot> {
        self.editor.as_ref().filter(|e| e.path == path)
    }

    fn check(&self, path: &Path) -> Result<()> {
        ensure!(
            self.scope.allows(path, &self.excluded),
            "路径不在共享范围内"
        );
        if is_pdf(path) {
            self.vault.file_path(path)?;
        } else {
            self.vault.path(path)?;
        }
        Ok(())
    }

    fn context(&self) -> Value {
        let current = self
            .editor
            .as_ref()
            .map(|e| &e.path)
            .or_else(|| match &self.scope {
                Scope::Notes(notes)
                    if notes.len() == 1 && self.index.notes.contains_key(&notes[0]) =>
                {
                    Some(&notes[0])
                }
                _ => None,
            });
        let scope = match &self.scope {
            Scope::Notes(_) if self.editor.as_ref().is_some_and(|e| e.selection.is_some()) => {
                "selection"
            }
            Scope::Notes(_) => "notes",
            Scope::Folder(_) => "folder",
            Scope::Vault => "vault",
        };
        let folder = if let Scope::Folder(folder) = &self.scope {
            Some(folder)
        } else {
            None
        };
        json!({"scope":scope,"folder":folder,"current_path":current,"total":self.note_count(),"snapshot":true})
    }
}

impl EditorSnapshot {
    fn visible(&self) -> Result<String> {
        let text = match &self.selection {
            Some(range) => &self.text[range.clone()],
            None => self.text.as_str(),
        };
        ensure!(
            text.len() <= MAX_NOTE_BYTES,
            "共享内容超过 4 MiB，请缩小选区"
        );
        Ok(text.to_string())
    }
}

/// Neither the full proposal nor internal citation anchors cross the IPC
/// boundary. The desktop decides which actions are still admissible.
pub enum Outcome {
    Data(Value),
    Open(PathBuf),
    Reveal(Source),
    Proposal {
        changes: ChangeSet,
        sources: Vec<Source>,
        previews: Vec<String>,
    },
    Status(String),
}

/// Read receipts and source ids are private to one client connection.
pub struct ToolHost {
    view: Arc<Snapshot>,
    prefix: String,
    sources: Vec<Source>,
    reads: BTreeMap<PathBuf, Vec<usize>>,
}

fn page(offset: Option<usize>, limit: Option<usize>) -> Result<(usize, usize)> {
    let (offset, limit) = (offset.unwrap_or(0), limit.unwrap_or(20));
    ensure!(
        offset <= 1_000_000 && (1..=50).contains(&limit),
        "offset 超过上限或 limit 不在 1 到 50 之间"
    );
    Ok((offset, limit))
}

impl ToolHost {
    fn cite(&mut self, path: &Path, range: Range<usize>) -> Result<Value> {
        ensure!(
            self.sources.len() < 8192,
            "本连接的来源已达上限，请重新共享"
        );
        self.view.check(path)?;
        let note = self.view.index.notes.get(path).context("笔记不存在")?;
        let editor = self.view.editor_for(path);
        let start = editor
            .and_then(|e| e.selection.as_ref())
            .map_or(0, |r| r.start);
        let id = format!("S{}-{}", self.prefix, self.sources.len() + 1);
        let parsed_pdf = self.view.parsed_pdfs.contains(path);
        let from_editor = editor.is_some();
        let anchor = Source {
            id: id.clone(),
            path: path.to_owned(),
            hash: hash(editor.map_or(&note.text, |e| &e.text)),
            range: start + range.start..start + range.end,
            from_editor,
            parsed_pdf,
        };
        self.sources.push(anchor);
        // The content hash and absolute offsets can also identify unshared text.
        Ok(
            json!({"id":id,"path":path,"range":range,"from_editor":from_editor,"parsed_pdf":parsed_pdf}),
        )
    }

    pub fn execute(&mut self, call: Call) -> Result<Outcome> {
        let view = &self.view;
        let data = match call {
            Call::Context(_) => view.context(),
            Call::List(p) => {
                let (offset, limit) = page(p.offset, p.limit)?;
                let paths: Vec<_> = view.index.notes.keys().skip(offset).take(limit).collect();
                json!({"paths":paths,"next_offset":offset+paths.len(),"total":view.note_count()})
            }
            Call::Search(p) => {
                let (offset, limit) = page(p.offset, p.limit)?;
                ensure!(
                    !p.query.trim().is_empty() && p.query.len() <= 4096,
                    "请输入 1 到 4096 字节的查询内容"
                );
                let hits = view
                    .index
                    .search_limited(&p.query, false, Default::default(), false, offset + limit)
                    .map_err(anyhow::Error::msg)?;
                let titles: Vec<_> = view
                    .index
                    .filenames(&p.query)
                    .into_iter()
                    .take(10)
                    .map(|h| h.path)
                    .collect();
                let mut matches = vec![];
                for hit in hits.into_iter().skip(offset).take(limit) {
                    let source = self.cite(&hit.path, hit.offset..hit.match_end)?;
                    matches.push(json!({"source":source,"excerpt":hit.excerpt}));
                }
                json!({"matches":matches,"titles":titles,"next_offset":offset+matches.len()})
            }
            Call::Read(p) => {
                view.check(&p.path)?;
                if let Some(error) = view.pdf_errors.get(&p.path) {
                    bail!("{error}");
                }
                let note = view
                    .index
                    .notes
                    .get(&p.path)
                    .context("笔记不存在或过大")?
                    .clone();
                let start = p.start.unwrap_or_default();
                ensure!(note.text.is_char_boundary(start), "无效的 UTF-8 起点");
                let mut end = (start + 12000)
                    .min(note.text.len())
                    .min(p.end.unwrap_or(usize::MAX));
                ensure!(end >= start, "无效的读取范围");
                while !note.text.is_char_boundary(end) {
                    end -= 1;
                }
                ensure!(
                    start == end && end == note.text.len() || end > start,
                    "读取范围不包含完整字符"
                );
                let source = self.cite(&p.path, start..end)?;
                self.reads
                    .entry(p.path)
                    .or_default()
                    .push(self.sources.len() - 1);
                json!({"source":source,"text":&note.text[start..end],"next_start":end,"total_bytes":note.text.len()})
            }
            Call::Outline(p) => {
                let (offset, limit) = page(p.offset, p.limit)?;
                view.check(&p.path)?;
                if let Some(error) = view.pdf_errors.get(&p.path) {
                    bail!("{error}");
                }
                let note = view.index.notes.get(&p.path).context("笔记不存在或过大")?;
                let headings: Vec<_> = note
                    .parsed
                    .headings
                    .iter()
                    .skip(offset)
                    .take(limit)
                    .collect();
                json!({"headings":headings,"next_offset":offset+headings.len(),"total":note.parsed.headings.len()})
            }
            Call::Links(p) => {
                let (offset, limit) = page(p.offset, p.limit)?;
                view.check(&p.path)?;
                ensure!(view.index.notes.contains_key(&p.path), "笔记不存在或过大");
                let links: Vec<_> = view
                    .index
                    .outgoing(&p.path)
                    .into_iter()
                    .filter(|path| view.index.notes.contains_key(path))
                    .skip(offset)
                    .take(limit)
                    .collect();
                let backlinks: Vec<_> = view
                    .index
                    .backlinks(&p.path)
                    .into_iter()
                    .filter(|path| view.index.notes.contains_key(path))
                    .skip(offset)
                    .take(limit)
                    .collect();
                json!({"links":links,"backlinks":backlinks})
            }
            Call::Properties(p) => {
                let (offset, limit) = page(p.offset, p.limit)?;
                view.check(&p.path)?;
                ensure!(
                    view.editor_for(&p.path)
                        .is_none_or(|e| e.selection.is_none()),
                    "共享选区时无法读取文件属性"
                );
                let note = view.index.notes.get(&p.path).context("笔记不存在或过大")?;
                let text = if is_pdf(&p.path) {
                    view.pdf_properties.get(&p.path).map_or("", String::as_str)
                } else {
                    &note.text
                };
                let values = properties::parse(text);
                let total = values.len();
                let fields: Vec<_> = values
                    .into_iter()
                    .skip(offset)
                    .take(limit)
                    .map(|item| {
                        let value = serde_json::from_str::<Value>(&item.value)
                            .unwrap_or(Value::String(item.value));
                        json!({"name":item.name,"value":value})
                    })
                    .collect();
                json!({"properties":fields,"total":total,"next_offset":offset+fields.len()})
            }
            Call::Open(p) => {
                view.check(&p.path)?;
                ensure!(view.index.notes.contains_key(&p.path), "文件不在快照中");
                return Ok(Outcome::Open(p.path));
            }
            Call::Reveal(p) => {
                let source = self
                    .sources
                    .iter()
                    .find(|s| s.id == p.source)
                    .context("来源不属于当前连接")?;
                view.check(&source.path)?;
                return Ok(Outcome::Reveal(source.clone()));
            }
            Call::Status(p) => return Ok(Outcome::Status(p.proposal_id)),
            Call::Create(edit) => {
                return self.propose(std::iter::once(edit), |edit| self.full_edit(edit, true));
            }
            Call::Changes(batch) => {
                return self.propose(batch.changes.into_iter(), |edit| {
                    self.full_edit(edit, false)
                });
            }
            Call::Replace(batch) => {
                return self.propose(batch.changes.into_iter(), |edit| self.replace(edit));
            }
        };
        Ok(Outcome::Data(data))
    }
}
