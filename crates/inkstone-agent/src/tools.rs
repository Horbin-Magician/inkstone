use anyhow::{Context, Result, bail};
use inkstone_core::{
    changes::{Change, ChangeSet},
    index::Index,
    properties::parsed_markdown,
    vault::Vault,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{ErrorKind, Read},
    ops::Range,
    path::{Component, Path, PathBuf},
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
    pub unsaved: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub parsed_pdf: bool,
}
pub fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}
fn relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path.components().all(|part| {
            let Component::Normal(name) = part else {
                return false;
            };
            let name = name.to_string_lossy();
            !name.starts_with('.') && !name.contains(['\\', ':'])
        })
}
fn is_pdf(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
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
            && (is_pdf(path)
                || path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("md")))
            && !is_excluded(path, excluded)
            && match self {
                Self::Notes(paths) => paths.iter().any(|p| p == path),
                Self::Folder(folder) => {
                    (folder.as_os_str().is_empty() || relative(folder)) && path.starts_with(folder)
                }
                Self::Vault => true,
            }
    }
}
const MAX_NOTE_BYTES: usize = 4 * 1024 * 1024;

fn read_indexable_note(vault: &Vault, path: &Path) -> Result<Option<String>> {
    let file = match std::fs::File::open(vault.path(path)?) {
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

fn read_pdf_text(path: &Path) -> Result<String> {
    let document = lopdf::Document::load(path).context("无法读取 PDF")?;
    let mut headings = BTreeMap::<usize, Vec<_>>::new();
    if let Ok(outline) = document.get_toc() {
        for entry in outline.toc {
            headings.entry(entry.page).or_default().push(entry);
        }
    }
    let mut text = String::new();
    for page in document.get_pages().keys() {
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

/// Immutable per-run snapshot. All tool paths pass scope and Vault validation.
pub struct ToolHost {
    pub web: crate::web::WebTools,
    pub vault: Vault,
    pub scope: Scope,
    pub excluded: Vec<PathBuf>,
    pub index: Index,
    pub sources: Vec<Source>,
    pub source_prefix: String,
    pub proposals: Vec<ChangeSet>,
    overrides: BTreeMap<PathBuf, (String, Range<usize>)>,
    parsed_pdfs: BTreeSet<PathBuf>,
    pdf_errors: BTreeMap<PathBuf, String>,
    read_ranges: BTreeMap<PathBuf, Vec<Range<usize>>>,
}
impl ToolHost {
    pub fn new(
        vault: Vault,
        scope: Scope,
        excluded: Vec<PathBuf>,
        snapshot: Option<(PathBuf, String, Range<usize>)>,
    ) -> Result<Self> {
        match &scope {
            Scope::Notes(paths) if paths.is_empty() || paths.iter().any(|p| !relative(p)) => {
                bail!("请提供有效的库内笔记路径")
            }
            Scope::Folder(path) if !relative(path) => {
                bail!("请提供库内文件夹路径；根目录请使用全库范围")
            }
            _ => (),
        }
        let mut index = Index::default();
        let mut overrides = BTreeMap::new();
        if let Some((path, text, range)) = snapshot {
            if text.get(range.clone()).is_none() {
                bail!("选区已失效");
            }
            let path = if let Some(pdf) = inkstone_core::properties::parsed_pdf_source(&path) {
                anyhow::ensure!(
                    !is_excluded(&path, &excluded),
                    "解析附件不在本次任务允许范围内"
                );
                vault.path(&path)?;
                pdf
            } else {
                anyhow::ensure!(!is_pdf(&path), "PDF 快照应来自解析附件");
                path
            };
            overrides.insert(path, (text, range));
        }
        let paths = match &scope {
            Scope::Notes(paths) => paths.clone(),
            _ => vault.scan_files()?,
        };
        let mut updates = Vec::with_capacity(paths.len());
        let mut parsed_pdfs = BTreeSet::new();
        let mut pdf_errors = BTreeMap::new();
        for path in paths {
            if !scope.allows(&path, &excluded) {
                continue;
            }
            let pdf = if is_pdf(&path) {
                match vault.file_path(&path) {
                    Ok(file) => Some(file),
                    Err(inkstone_core::vault::VaultError::Io(e))
                        if e.kind() == ErrorKind::NotFound =>
                    {
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                }
            } else {
                None
            };
            let text = if let Some((text, range)) = overrides.get(&path) {
                if pdf.is_some() {
                    parsed_pdfs.insert(path.clone());
                }
                if range.len() > MAX_NOTE_BYTES {
                    continue;
                }
                text[range.clone()].to_owned()
            } else if let Some(pdf) = pdf {
                let parsed = parsed_markdown(&path);
                let body = (|| -> Result<String> {
                    if !is_excluded(&parsed, &excluded) && vault.path(&parsed)?.try_exists()? {
                        parsed_pdfs.insert(path.clone());
                        return read_indexable_note(&vault, &parsed)?
                            .context("解析附件不存在或过大");
                    }
                    read_pdf_text(&pdf)
                })();
                body.unwrap_or_else(|error| {
                    pdf_errors.insert(path.clone(), error.to_string());
                    String::new()
                })
            } else {
                let Some(text) = read_indexable_note(&vault, &path)? else {
                    continue;
                };
                text
            };
            updates.push((path, text));
        }
        index.update_many(updates);
        Ok(Self {
            web: Default::default(),
            vault,
            scope,
            excluded,
            index,
            sources: vec![],
            source_prefix: String::new(),
            proposals: vec![],
            overrides,
            parsed_pdfs,
            pdf_errors,
            read_ranges: BTreeMap::new(),
        })
    }
    fn fully_read(&self, path: &Path) -> bool {
        let Some(note) = self.index.notes.get(path) else {
            return false;
        };
        let Some(ranges) = self.read_ranges.get(path) else {
            return false;
        };
        let mut ranges = ranges.clone();
        ranges.sort_by_key(|r| r.start);
        let mut end = 0;
        for range in ranges {
            if range.start > end {
                return false;
            }
            end = end.max(range.end);
        }
        end >= note.text.len()
    }
    fn local_replacement(&self, path: &Path, edit: &Value) -> Result<(Option<String>, String)> {
        let id = edit["source"].as_str().context("缺少读取来源")?;
        let source = self
            .sources
            .iter()
            .find(|s| s.id == id && s.path == path)
            .context("来源不属于本轮目标笔记")?;
        let original = edit["original"]
            .as_str()
            .filter(|s| !s.is_empty())
            .context("缺少待替换原文")?;
        let replacement = edit["replacement"].as_str().context("缺少替换文本")?;
        let (text, base) = match self.overrides.get(path) {
            Some((text, selection)) => (text.as_str(), selection.start),
            None => (
                self.index
                    .notes
                    .get(path)
                    .context("笔记不存在")?
                    .text
                    .as_str(),
                0,
            ),
        };
        let range = source.range.clone();
        let covered = self.read_ranges.get(path).is_some_and(|reads| {
            reads
                .iter()
                .any(|r| base + r.start <= range.start && range.end <= base + r.end)
        });
        anyhow::ensure!(covered, "必须先读取目标段落");
        let excerpt = text.get(range.clone()).context("无效的来源范围")?;
        let start = excerpt.find(original).context("来源中找不到原文")?;
        anyhow::ensure!(
            excerpt.rfind(original) == Some(start),
            "来源中原文不唯一，请提供更长原文或缩小读取范围"
        );
        let mut after = text.to_owned();
        let start = range.start + start;
        after.replace_range(start..start + original.len(), replacement);
        Ok((Some(text.to_owned()), after))
    }

    fn check(&self, path: &Path) -> Result<()> {
        if !self.scope.allows(path, &self.excluded) {
            bail!("路径不在本次任务允许范围内");
        }
        if is_pdf(path) {
            self.vault.file_path(path)?;
        } else {
            self.vault.path(path)?;
        }
        Ok(())
    }
    fn cite(&mut self, path: &Path, range: Range<usize>) -> Result<Source> {
        self.check(path)?;
        let note = self.index.notes.get(path).context("笔记不存在")?;
        let (text, range, unsaved) = if let Some((text, selection)) = self.overrides.get(path) {
            (
                text.as_str(),
                range.start + selection.start..range.end + selection.start,
                true,
            )
        } else {
            (note.text.as_str(), range, false)
        };
        let source = Source {
            id: format!("S{}{}", self.source_prefix, self.sources.len() + 1),
            path: path.into(),
            hash: hash(text),
            range,
            unsaved,
            parsed_pdf: self.parsed_pdfs.contains(path),
        };
        self.sources.push(source.clone());
        Ok(source)
    }
    pub async fn call_async(
        &mut self,
        name: &str,
        args: Value,
        cancel: &crate::runtime::Cancel,
    ) -> Result<Value> {
        match name {
            "search_web" | "read_webpage" => self.web.call(name, args, cancel).await,
            _ => self.call(name, args),
        }
    }
    pub fn call(&mut self, name: &str, args: Value) -> Result<Value> {
        let offset = args["offset"].as_u64().unwrap_or(0).min(1_000_000) as usize;
        let limit = args["limit"].as_u64().unwrap_or(20).clamp(1, 50) as usize;
        match name {
            "list_notes" => {
                let paths: Vec<_> = self.index.notes.keys().skip(offset).take(limit).collect();
                Ok(
                    json!({"paths":paths,"next_offset":offset + paths.len(),"total":self.index.notes.len()}),
                )
            }
            "search_notes" => {
                let query = args["query"].as_str().context("缺少 query")?;
                let hits = self
                    .index
                    .search_limited(query, false, Default::default(), false, offset + limit)
                    .map_err(anyhow::Error::msg)?;
                let mut result = vec![];
                for hit in hits.into_iter().skip(offset).take(limit) {
                    let source = self.cite(&hit.path, hit.offset..hit.match_end)?;
                    result.push(json!({"source":source,"excerpt":hit.excerpt}));
                }
                let titles: Vec<_> = self
                    .index
                    .filenames(query)
                    .into_iter()
                    .take(10)
                    .map(|h| h.path)
                    .collect();
                Ok(json!({"matches":result,"titles":titles,"next_offset":offset + result.len()}))
            }
            "read_note" | "outline" | "links" => {
                let path = PathBuf::from(args["path"].as_str().context("缺少 path")?);
                self.check(&path)?;
                if let Some(error) = self.pdf_errors.get(&path) {
                    bail!("{error}");
                }
                let note = self
                    .index
                    .notes
                    .get(&path)
                    .context("笔记不存在或过大")?
                    .clone();
                if name == "outline" {
                    return Ok(
                        json!({"headings":note.parsed.headings.iter().skip(offset).take(limit).collect::<Vec<_>>()}),
                    );
                }
                if name == "links" {
                    let links: Vec<_> = self
                        .index
                        .outgoing(&path)
                        .into_iter()
                        .filter(|target| self.scope.allows(target, &self.excluded))
                        .skip(offset)
                        .take(limit)
                        .collect();
                    return Ok(
                        json!({"links":links,"backlinks":self.index.backlinks(&path).into_iter().filter(|p| self.scope.allows(p, &self.excluded)).skip(offset).take(limit).collect::<Vec<_>>()}),
                    );
                }
                let start = args["start"]
                    .as_u64()
                    .unwrap_or(0)
                    .min(note.text.len() as u64) as usize;
                let mut end = (start + 12000).min(note.text.len());
                if let Some(value) = args["end"].as_u64() {
                    end = end.min(value as usize);
                }
                if end < start || !note.text.is_char_boundary(start) {
                    bail!("无效的 UTF-8 源码范围");
                }
                while !note.text.is_char_boundary(end) {
                    end -= 1;
                }
                let source = self.cite(&path, start..end)?;
                self.read_ranges.entry(path).or_default().push(start..end);
                Ok(
                    json!({"source":source,"text":&note.text[start..end],"next_start":end,"total_bytes":note.text.len()}),
                )
            }
            "create_note" | "propose_changes" | "propose_replacements" => {
                let edits = if name == "create_note" {
                    std::slice::from_ref(&args)
                } else {
                    args["changes"]
                        .as_array()
                        .context("缺少 changes")?
                        .as_slice()
                };
                if edits.is_empty() || edits.len() > 100 {
                    bail!("一次最多提出 100 篇修改");
                }
                if self
                    .proposals
                    .iter()
                    .map(|s| s.changes.len())
                    .sum::<usize>()
                    + edits.len()
                    > 100
                {
                    bail!("本次任务最多提出 100 篇修改，请拆分任务");
                }
                let mut set = ChangeSet::default();
                let mut paths = BTreeSet::new();
                for edit in edits {
                    let path = PathBuf::from(edit["path"].as_str().context("缺少 path")?);
                    anyhow::ensure!(!is_pdf(&path), "PDF 仅供查阅");
                    self.check(&path)?;
                    if self.proposals.iter().flat_map(|s| &s.changes).any(|c| {
                        c.path.to_string_lossy().to_lowercase()
                            == path.to_string_lossy().to_lowercase()
                    }) {
                        bail!("本轮已为该路径提出修改，请勿重复提案");
                    }
                    if !paths.insert(path.to_string_lossy().to_lowercase()) {
                        bail!("方案中路径重复");
                    }
                    let (before, after) = if name == "propose_replacements" {
                        self.local_replacement(&path, edit)?
                    } else {
                        let mut after = edit["content"]
                            .as_str()
                            .context("缺少完整 content")?
                            .to_owned();
                        let before = if name == "create_note" {
                            if self.overrides.contains_key(&path)
                                || self.index.notes.contains_key(&path)
                                || self.vault.path(&path)?.try_exists()?
                            {
                                bail!("目标笔记已存在，请选择其他路径");
                            }
                            None
                        } else if let Some((text, range)) = self.overrides.get(&path) {
                            if !self.fully_read(&path) {
                                bail!("必须先完整读取目标笔记（使用 next_start 继续读取）");
                            }
                            let mut full = text.clone();
                            full.replace_range(range.clone(), &after);
                            after = full;
                            Some(text.clone())
                        } else if let Some(note) = self.index.notes.get(&path) {
                            if !self.fully_read(&path) {
                                bail!("必须先完整读取目标笔记（使用 next_start 继续读取）");
                            }
                            Some(note.text.clone())
                        } else {
                            if self.vault.path(&path)?.try_exists()? {
                                bail!("目标文件存在但未读取");
                            }
                            None
                        };
                        (before, after)
                    };
                    if after.len() > 1024 * 1024 {
                        bail!("单篇提案超过 1 MiB");
                    }
                    set.changes.push(Change {
                        path,
                        before,
                        after,
                        reason: edit["reason"].as_str().unwrap_or("Agent 修改提案").into(),
                    });
                }
                // One proposal is one dependency group: accepting it cannot omit a
                // newly-created note referenced by another change in the same group.
                set.sources = self.sources.iter().map(|s| s.id.clone()).collect();
                let bytes: usize = self
                    .proposals
                    .iter()
                    .chain(std::iter::once(&set))
                    .flat_map(|s| &s.changes)
                    .map(|c| c.after.len())
                    .sum();
                if bytes > 4 * 1024 * 1024 {
                    bail!("本次修改超过 4 MiB，请拆分任务");
                }
                self.proposals.push(set);
                Ok(json!({"proposal":self.proposals.len(),"status":"等待用户审阅，尚未修改文件"}))
            }
            _ => bail!("未知工具"),
        }
    }
}
pub fn definitions() -> Vec<Value> {
    let entries = [
        (
            "search_web",
            "使用 DeepSeek 搜索公开网页，返回标题、URL、摘要和发布日期。query 支持 site:、lang:、after:、before:。需要配置 DeepSeek 联网密钥。不要发送笔记原文或敏感资料，只发送完成任务所需的关键词。",
            json!({"query":{"type":"string","minLength":1,"maxLength":128},"count":{"type":"integer","minimum":1,"maximum":10}}),
            vec!["query"],
        ),
        (
            "read_webpage",
            "使用 DeepSeek 抓取公开网页的 Markdown 正文。start/limit 是 Unicode 字符偏移/数量（不是字节）；单次默认 12000、最多 20000 字符。next_start 非空时继续读取。网页 URL 用于引用，不能替代 read_note 的笔记读取来源。",
            json!({"url":{"type":"string","maxLength":8192},"start":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":20000}}),
            vec!["url"],
        ),
        (
            "list_notes",
            "分页列出授权范围内的 Markdown 笔记和 PDF。PDF 以原文件路径列出，优先读取解析附件，其次读取 PDF 自身。",
            json!({"offset":{"type":"integer"},"limit":{"type":"integer"}}),
            vec![],
        ),
        (
            "search_notes",
            "按正文或文件名检索笔记，可用不同关键词继续查找",
            json!({"query":{"type":"string"},"offset":{"type":"integer"},"limit":{"type":"integer"}}),
            vec!["query"],
        ),
        (
            "read_note",
            "读取笔记 UTF-8 字节范围，单次最多 12000 字节，继续使用 next_start",
            json!({"path":{"type":"string"},"start":{"type":"integer"},"end":{"type":"integer"}}),
            vec!["path"],
        ),
        (
            "outline",
            "分页查看大纲",
            json!({"path":{"type":"string"},"offset":{"type":"integer"},"limit":{"type":"integer"}}),
            vec!["path"],
        ),
        (
            "links",
            "分页查看双链及反链",
            json!({"path":{"type":"string"},"offset":{"type":"integer"},"limit":{"type":"integer"}}),
            vec!["path"],
        ),
        (
            "create_note",
            "提出新建 Markdown 笔记供用户审阅。path 为授权范围内尚不存在的库内相对路径（含 .md），content 为完整正文。用户接受后才创建。",
            json!({"path":{"type":"string"},"content":{"type":"string"}}),
            vec!["path", "content"],
        ),
        (
            "propose_replacements",
            "局部修改优先使用。每篇提供 read_note 来源编号、其中唯一的非空原文和替换文本；无需读取整篇。仅生成审阅提案。",
            json!({"changes":{"type":"array","items":{"type":"object","properties":{"path":{"type":"string"},"source":{"type":"string"},"original":{"type":"string"},"replacement":{"type":"string"},"reason":{"type":"string"}},"required":["path","source","original","replacement","reason"],"additionalProperties":false}}}),
            vec!["changes"],
        ),
        (
            "propose_changes",
            "提出一组相互依赖的修改供用户审阅，绝不会写入文件。content 为完整新正文；当前选区则仅为新选区内容。先读后改；独立修改分别提案。",
            json!({"changes":{"type":"array","items":{"type":"object","properties":{"path":{"type":"string"},"content":{"type":"string"},"reason":{"type":"string"}},"required":["path","content","reason"],"additionalProperties":false}}}),
            vec!["changes"],
        ),
    ];
    entries.into_iter().map(|(name, description, properties, required)| json!({"type":"function","function":{"name":name,"description":description,"parameters":{"type":"object","properties":properties,"required":required,"additionalProperties":false}}})).collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pdf_tools_prefer_parsed_markdown_and_fall_back_to_the_original() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        std::fs::create_dir(&root).unwrap();
        let vault = Vault::open(&root, dir.path().join("history")).unwrap();
        let pdf = Path::new("paper.PDF");
        std::fs::write(
            root.join(pdf),
            include_bytes!("../../inkstone-desktop/tests/fixtures/two-pages.pdf"),
        )
        .unwrap();
        std::fs::write(root.join("note.md"), "[paper](paper.PDF)").unwrap();
        let mut host = ToolHost::new(vault.clone(), Scope::Vault, vec![], None).unwrap();
        let read = host.call("read_note", json!({"path":pdf})).unwrap();
        assert!(read["text"].as_str().unwrap().contains("INKSTONE notes"));
        assert!(!host.sources[0].parsed_pdf);
        assert!(
            !host.call("outline", json!({"path":pdf})).unwrap()["headings"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            host.call("links", json!({"path":pdf})).unwrap()["backlinks"],
            json!(["note.md"])
        );
        assert!(
            host.call(
                "propose_changes",
                json!({"changes":[{"path":pdf,"content":"new"}]})
            )
            .is_err()
        );
        let parsed = parsed_markdown(pdf);
        std::fs::write(root.join(&parsed), "# 解析标题\n[[note]]").unwrap();
        let mut host = ToolHost::new(vault, Scope::Vault, vec![], None).unwrap();
        assert_eq!(
            host.call("list_notes", json!({})).unwrap()["paths"],
            json!(["note.md", pdf])
        );
        assert_eq!(
            host.call("read_note", json!({"path":pdf})).unwrap()["text"],
            "# 解析标题\n[[note]]"
        );
        assert!(host.sources[0].parsed_pdf);
        assert_eq!(
            host.call("links", json!({"path":pdf})).unwrap()["links"],
            json!(["note.md"])
        );
        assert_eq!(
            host.call("search_notes", json!({"query":"解析标题"}))
                .unwrap()["matches"][0]["source"]["path"],
            json!(pdf)
        );
        assert_eq!(
            host.call("search_notes", json!({"query":"INKSTONE notes"}))
                .unwrap()["matches"],
            json!([])
        );
        assert!(host.call("read_note", json!({"path":parsed})).is_err());
    }

    #[test]
    fn parsed_pdf_selection_limits_search_and_citation_ranges() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        std::fs::create_dir(&root).unwrap();
        let vault = Vault::open(&root, dir.path().join("history")).unwrap();
        let pdf = Path::new("paper.pdf");
        std::fs::write(root.join(pdf), b"unused").unwrap();
        let text = "包含未选内容。选区";
        let selected = text.find("选区").unwrap()..text.len();
        let mut host = ToolHost::new(
            vault,
            Scope::Notes(vec![pdf.into()]),
            vec![],
            Some((parsed_markdown(pdf), text.into(), selected.clone())),
        )
        .unwrap();
        let read = host.call("read_note", json!({"path":pdf})).unwrap();
        assert_eq!(read["text"], "选区");
        assert_eq!(host.sources[0].range, selected);
        assert_eq!(host.sources[0].hash, hash(text));
        assert!(host.sources[0].parsed_pdf && host.sources[0].unsaved);
        assert_eq!(
            host.call("search_notes", json!({"query":"未选内容"}))
                .unwrap()["matches"],
            json!([])
        );
    }

    #[test]
    fn oversized_notes_are_skipped_before_decoding_and_cannot_be_proposed_as_new() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        std::fs::create_dir(&root).unwrap();
        let vault = Vault::open(&root, dir.path().join("history")).unwrap();
        let large = Path::new("large.md");
        std::fs::write(root.join(large), [0xff]).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(root.join(large))
            .unwrap()
            .set_len(MAX_NOTE_BYTES as u64 + 1)
            .unwrap();
        std::fs::write(root.join("small.md"), "可读取").unwrap();
        let mut host = ToolHost::new(vault.clone(), Scope::Vault, vec![], None).unwrap();
        assert_eq!(host.index.note_paths(), [PathBuf::from("small.md")]);
        let proposal = json!({"changes":[{"path": large, "content":"new"}]});
        assert!(host.call("propose_changes", proposal).is_err());
        assert!(host.proposals.is_empty());
        std::fs::write(root.join(large), vec![b'a'; MAX_NOTE_BYTES]).unwrap();
        assert_eq!(
            read_indexable_note(&vault, large).unwrap().unwrap().len(),
            MAX_NOTE_BYTES
        );
        std::fs::write(root.join(large), [0xff]).unwrap();
        assert!(read_indexable_note(&vault, large).is_err());
    }

    #[test]
    fn notes_scope_distinguishes_missing_and_empty_files_and_rechecks_creation() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        std::fs::create_dir(&root).unwrap();
        let vault = Vault::open(&root, dir.path().join("history")).unwrap();
        vault.create(Path::new("empty.md"), "").unwrap();
        let mut host = ToolHost::new(
            vault.clone(),
            Scope::Notes(vec!["new.md".into(), "empty.md".into()]),
            vec![],
            None,
        )
        .unwrap();
        assert!(host.call("read_note", json!({"path":"new.md"})).is_err());
        assert_eq!(
            host.call("read_note", json!({"path":"empty.md"})).unwrap()["text"],
            ""
        );
        host.call(
            "propose_changes",
            json!({"changes":[
                {"path":"new.md","content":"new note"},
                {"path":"empty.md","content":"updated empty note"}
            ]}),
        )
        .unwrap();
        let proposal = &host.proposals[0];
        assert_eq!(proposal.changes[0].before, None);
        assert_eq!(proposal.changes[1].before.as_deref(), Some(""));
        proposal.validate(&vault).unwrap();
        assert_eq!(vault.read(Path::new("new.md")).unwrap(), None);
        vault
            .create(Path::new("new.md"), "external content")
            .unwrap();
        assert!(proposal.validate(&vault).is_err());
        proposal.apply(&vault, || false);
        assert_eq!(
            vault.read(Path::new("new.md")).unwrap().as_deref(),
            Some("external content")
        );
        assert_eq!(
            vault.read(Path::new("empty.md")).unwrap().as_deref(),
            Some("")
        );
    }
    #[test]
    fn notes_scope_new_note_proposal_applies_without_overwriting_other_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        std::fs::create_dir(&root).unwrap();
        let vault = Vault::open(&root, dir.path().join("history")).unwrap();
        let mut host = ToolHost::new(
            vault.clone(),
            Scope::Notes(vec!["new.md".into()]),
            vec![],
            None,
        )
        .unwrap();
        assert!(
            host.call(
                "propose_changes",
                json!({"changes":[{"path":"other.md","content":"outside"}]})
            )
            .is_err()
        );
        host.call(
            "propose_changes",
            json!({"changes":[{"path":"new.md","content":"new note"}]}),
        )
        .unwrap();
        host.proposals[0].validate(&vault).unwrap();
        host.proposals[0].apply(&vault, || false);
        assert_eq!(
            vault.read(Path::new("new.md")).unwrap().as_deref(),
            Some("new note")
        );
        assert_eq!(vault.read(Path::new("other.md")).unwrap(), None);
    }
    #[test]
    fn create_note_only_proposes_new_paths_in_scope() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        std::fs::create_dir(&root).unwrap();
        let vault = Vault::open(&root, dir.path().join("history")).unwrap();
        vault.create(Path::new("计划/已有.md"), "").unwrap();
        let mut host = ToolHost::new(
            vault.clone(),
            Scope::Folder("计划".into()),
            vec!["计划/私人".into()],
            None,
        )
        .unwrap();
        host.call("read_note", json!({"path":"计划/已有.md"}))
            .unwrap();
        for path in ["计划/已有.md", "其他.md", "计划/私人/a.md", "计划/a.pdf"] {
            assert!(
                host.call("create_note", json!({"path":path,"content":"正文"}))
                    .is_err()
            );
        }
        let path = Path::new("计划/下周.md");
        let args = json!({"path":path,"content":"# 下周"});
        host.call("create_note", args.clone()).unwrap();
        assert!(host.call("create_note", args).is_err());
        assert_eq!(host.proposals.len(), 1);
        assert_eq!(host.proposals[0].changes[0].before, None);
        assert_eq!(vault.read(path).unwrap(), None);
        host.proposals[0].apply(&vault, || false);
        assert_eq!(vault.read(path).unwrap().as_deref(), Some("# 下周"));
    }
    #[test]
    fn scope_blocks_escape_and_exclusions() {
        let s = Scope::Folder("work".into());
        for path in [
            "../work/a.md",
            "/work/a.md",
            "work/../a.md",
            "work/private/a.md",
            "work/.secret.md",
            "work/a.txt",
        ] {
            assert!(!s.allows(Path::new(path), &["work/private".into()]));
        }
        assert!(s.allows(Path::new("work/a.md"), &[]));
    }
    #[test]
    fn agent_reads_nested_notes_using_native_directory_entries() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        let folder = PathBuf::from("项目").join("记录");
        let note = folder.join("周报.md");
        std::fs::create_dir_all(root.join(&folder)).unwrap();
        std::fs::write(root.join(&note), "进展").unwrap();
        let vault = Vault::open(&root, dir.path().join("history")).unwrap();
        for scope in [
            Scope::Vault,
            Scope::Folder(folder),
            Scope::Notes(vec![note.clone()]),
        ] {
            let mut host = ToolHost::new(vault.clone(), scope, vec![], None).unwrap();
            assert_eq!(
                host.call("read_note", json!({"path": note})).unwrap()["text"],
                "进展"
            );
        }
    }

    #[test]
    fn selection_cannot_read_surroundings_and_proposal_never_writes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        std::fs::create_dir(&root).unwrap();
        let vault = Vault::open(&root, dir.path().join("history")).unwrap();
        vault.create(Path::new("a.md"), "secret中文tail").unwrap();
        let mut host = ToolHost::new(
            vault.clone(),
            Scope::Notes(vec!["a.md".into()]),
            vec![],
            Some(("a.md".into(), "secret中文tail".into(), 6..12)),
        )
        .unwrap();
        let read = host.call("read_note", json!({"path":"a.md"})).unwrap();
        let hits = host.call("search_notes", json!({"query":"文"})).unwrap();
        assert_eq!(
            hits["matches"][0]["source"]["range"],
            json!({"start":9,"end":12})
        );
        assert_eq!(read["text"], "中文");
        assert_eq!(read["source"]["range"]["start"], 6);
        host.call(
            "propose_changes",
            json!({"changes":[{"path":"a.md","content":"修改","reason":"test"}]}),
        )
        .unwrap();
        assert_eq!(host.proposals[0].changes[0].after, "secret修改tail");
        assert_eq!(
            vault.read(Path::new("a.md")).unwrap().unwrap(),
            "secret中文tail"
        );
        assert!(host.call("read_note", json!({"path":"../a.md"})).is_err());
    }
    #[test]
    fn replacement_uses_only_unique_text_in_read_selection() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        std::fs::create_dir(&root).unwrap();
        let vault = Vault::open(&root, dir.path().join("history")).unwrap();
        let text = "外甲乙乙丙外";
        vault.create(Path::new("a.md"), text).unwrap();
        let mut host = ToolHost::new(
            vault,
            Scope::Vault,
            vec![],
            Some(("a.md".into(), text.into(), 3..15)),
        )
        .unwrap();
        let read = host
            .call("read_note", json!({"path":"a.md","end":9}))
            .unwrap();
        let mut replace = |original: &str| {
            host.call("propose_replacements",json!({"changes":[{"path":"a.md","source":read["source"]["id"],"original":original,"replacement":"新","reason":"test"}]}))
        };
        for invalid in ["外", "丙", "乙", ""] {
            assert!(replace(invalid).is_err());
        }
        replace("甲乙").unwrap();
        assert_eq!(host.proposals[0].changes[0].after, "外新乙丙外");
        assert_eq!(
            host.vault.read(Path::new("a.md")).unwrap().as_deref(),
            Some(text)
        );
    }

    #[test]
    fn partial_read_cannot_replace_full_note() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        std::fs::create_dir(&root).unwrap();
        let vault = Vault::open(&root, dir.path().join("history")).unwrap();
        vault.create(Path::new("a.md"), &"a".repeat(13000)).unwrap();
        let mut host = ToolHost::new(vault, Scope::Vault, vec![], None).unwrap();
        host.call("read_note", json!({"path":"a.md"})).unwrap();
        let proposal = json!({"changes":[{"path":"a.md","content":"new","reason":"test"}]});
        assert!(host.call("propose_changes", proposal.clone()).is_err());
        host.call("read_note", json!({"path":"a.md","start":12000}))
            .unwrap();
        assert!(host.call("propose_changes", proposal).is_ok());
    }
    #[cfg(unix)]
    #[test]
    fn symlink_read_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(dir.path().join("outside.md"), "secret").unwrap();
        std::os::unix::fs::symlink(dir.path().join("outside.md"), root.join("alias.md")).unwrap();
        let vault = Vault::open(&root, dir.path().join("history")).unwrap();
        let mut host = ToolHost::new(vault, Scope::Vault, vec![], None).unwrap();
        assert!(host.call("read_note", json!({"path":"alias.md"})).is_err());
    }
}
