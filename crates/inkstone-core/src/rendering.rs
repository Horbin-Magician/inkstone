//! Reading presentation with source locations retained across links and transclusions.
use crate::index::{self, Index, Resolution};
use std::{
    collections::BTreeMap,
    ops::Range,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

fn has_uri_prefix(value: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| {
        value
            .get(..prefix.len())
            .is_some_and(|part| part.eq_ignore_ascii_case(prefix))
    })
}

pub fn is_external_link(value: &str) -> bool {
    has_uri_prefix(value, &["http://", "https://", "mailto:"])
}

pub fn is_remote_image(value: &str) -> bool {
    has_uri_prefix(value, &["http://", "https://", "data:"])
}

#[derive(Clone, Debug)]
pub struct Reference {
    pub from: PathBuf,
    pub target: String,
    pub wiki: bool,
}
#[derive(Clone, Debug)]
pub struct TaskTarget {
    pub rendered_start: usize,
    pub path: PathBuf,
    pub marker: Range<usize>,
    pub baseline: Arc<str>,
}
#[derive(Clone, Debug, Default)]
pub struct ReadingDocument {
    pub markdown: String,
    pub references: Vec<Reference>,
    pub tasks: Vec<TaskTarget>,
    locations: Vec<SourceMap>,
    sources: BTreeMap<PathBuf, Arc<str>>,
}
#[derive(Clone, Debug)]
struct SourceMap {
    output: Range<usize>,
    path: PathBuf,
    start: usize,
    source_end: usize,
}
impl ReadingDocument {
    /// Decorate the rendered Markdown while retaining original navigation/task offsets.
    pub fn number_headings(&mut self) {
        let snapshot = crate::syntax::Snapshot::new(&self.markdown);
        let parsed = index::parse_snapshot(&snapshot);
        let spans: BTreeMap<_, _> = crate::markdown::spans_snapshot(&snapshot)
            .into_iter()
            .filter(|s| s.kind == crate::markdown::Kind::Heading)
            .map(|s| (s.source.start, s))
            .collect();
        if parsed.headings.is_empty() {
            return;
        }
        // Number against each original article, so embeds and partial live widgets
        // cannot renumber the host article or restart midway through a section.
        let mut numbers = BTreeMap::new();
        for (path, source) in &self.sources {
            let headings = index::parse(source).headings;
            for (heading, prefix) in headings
                .iter()
                .zip(crate::heading_numbers::prefixes(&headings))
            {
                numbers.insert((path.clone(), heading.offset), prefix);
            }
        }
        let mut insertions = Vec::new();
        for heading in &parsed.headings {
            let Some(number) = self
                .origin(heading.offset)
                .and_then(|origin| numbers.get(&origin))
            else {
                continue;
            };
            if let Some(span) = spans.get(&heading.offset) {
                let (offset, prefix) = if span.content.is_empty() {
                    let hashes = self.markdown[span.source.clone()]
                        .bytes()
                        .take_while(|b| *b == b'#')
                        .count();
                    (span.source.start + hashes, format!(" {number} "))
                } else {
                    (span.content.start, format!("{number} "))
                };
                insertions.push((offset, prefix));
            }
        }
        if insertions.is_empty() {
            return;
        }
        let mut output = String::with_capacity(self.markdown.len());
        let mut previous = 0;
        let mut shifts = Vec::new();
        let mut shift = 0;
        for (offset, prefix) in &insertions {
            output.push_str(&self.markdown[previous..*offset]);
            output.push_str(prefix);
            shift += prefix.len();
            shifts.push((*offset, shift));
            previous = *offset;
        }
        output.push_str(&self.markdown[previous..]);
        let shift_at = |offset| {
            let i = shifts.partition_point(|(at, _)| *at <= offset);
            if i == 0 { 0 } else { shifts[i - 1].1 }
        };
        let mut locations = Vec::new();
        for map in &self.locations {
            let mut start = map.output.start;
            let first = insertions.partition_point(|(at, _)| *at <= start);
            let ends = insertions[first..]
                .iter()
                .map(|(at, _)| *at)
                .take_while(|at| *at < map.output.end)
                .chain(std::iter::once(map.output.end));
            for end in ends {
                let mut next = map.clone();
                if map.output.len() == map.source_end - map.start {
                    next.start += start - map.output.start;
                    next.source_end = next.start + end - start;
                }
                next.output = start + shift_at(start)..end + shift_at(start);
                locations.push(next);
                start = end;
            }
        }
        for task in &mut self.tasks {
            task.rendered_start += shift_at(task.rendered_start);
        }
        self.markdown = output;
        self.locations = locations;
    }

    /// Keep selected output spans while preserving their source and action maps.
    /// Callers supply ordered, disjoint UTF-8 ranges from parsed Markdown nodes.
    pub(crate) fn select_output(&self, ranges: &[Range<usize>]) -> Self {
        let mut result = Self {
            references: self.references.clone(),
            sources: self.sources.clone(),
            ..Default::default()
        };
        for range in ranges {
            if !result.markdown.is_empty() {
                result.markdown.push_str("\n\n");
            }
            let start = result.markdown.len();
            result.markdown.push_str(&self.markdown[range.clone()]);
            for map in &self.locations {
                let a = map.output.start.max(range.start);
                let b = map.output.end.min(range.end);
                if a >= b {
                    continue;
                }
                let mut next = map.clone();
                if map.output.len() == map.source_end - map.start {
                    next.start += a - map.output.start;
                    next.source_end = next.start + b - a;
                }
                next.output = start + a - range.start..start + b - range.start;
                result.locations.push(next);
            }
            for task in self
                .tasks
                .iter()
                .filter(|task| range.contains(&task.rendered_start))
            {
                let mut task = task.clone();
                task.rendered_start = start + task.rendered_start - range.start;
                result.tasks.push(task);
            }
        }
        result
    }

    /// Isolate a parsed code block from list/quote prefixes and indentation.
    /// The synthetic fence is presentation only; editing and selection still
    /// operate on the original candidate range in the source editor.
    pub(crate) fn code_fragment(
        path: &Path,
        source: Arc<str>,
        range: Range<usize>,
        code: &markdown_parser::mdast::Code,
    ) -> Self {
        let fence = "~".repeat(
            code.value
                .split(|c| c != '~')
                .map(str::len)
                .max()
                .unwrap_or(0)
                .max(2)
                + 1,
        );
        let language: String = code
            .lang
            .as_deref()
            .unwrap_or("")
            .chars()
            .map(|ch| {
                if ch.is_whitespace() || matches!(ch, '&' | '\\') {
                    format!("&#{};", ch as u32)
                } else {
                    ch.to_string()
                }
            })
            .collect();
        let markdown = format!("{fence}{}\n{}\n{fence}", language, code.value);
        Self {
            locations: vec![SourceMap {
                output: 0..markdown.len(),
                path: path.to_path_buf(),
                start: range.start,
                source_end: range.end,
            }],
            markdown,
            sources: BTreeMap::from([(path.to_path_buf(), source)]),
            ..Default::default()
        }
    }

    /// A syntax-validated literal graphic needs no link/footnote expansion.
    /// Retain its source mapping without scanning the whole note again.
    pub(crate) fn graphic_fragment(path: &Path, source: Arc<str>, range: Range<usize>) -> Self {
        let markdown = source[range.clone()].to_owned();
        Self {
            locations: vec![SourceMap {
                output: 0..markdown.len(),
                path: path.to_path_buf(),
                start: range.start,
                source_end: range.end,
            }],
            markdown,
            sources: BTreeMap::from([(path.to_path_buf(), source)]),
            ..Default::default()
        }
    }

    pub fn footnote_definition_targets(&self) -> Vec<(usize, PathBuf, usize)> {
        index::parse(&self.markdown)
            .footnote_definitions
            .into_iter()
            .filter_map(|(range, _)| {
                let origin = self.origin(range.start).or_else(|| {
                    self.locations
                        .iter()
                        .find(|m| range.start <= m.output.start && m.output.start < range.end)
                        .map(|m| (m.path.clone(), m.start))
                })?;
                Some((range.start, origin.0, origin.1))
            })
            .collect()
    }
    fn origin(&self, offset: usize) -> Option<(PathBuf, usize)> {
        let map = self.locations.iter().find(|m| m.output.contains(&offset))?;
        Some((
            map.path.clone(),
            if map.source_end - map.start == map.output.len() {
                map.start + offset - map.output.start
            } else {
                map.start
            },
        ))
    }

    /// Reference-order numbering, including reachable references in definitions.
    pub fn footnote_numbers(&self) -> BTreeMap<(PathBuf, usize), usize> {
        // Neither standard nor inline footnotes can exist without a literal
        // opener. Avoid reparsing every ordinary/graphic-only document merely
        // to discover that its numbering map is empty.
        if !self.markdown.contains("[^") && !self.markdown.contains("^[") {
            return BTreeMap::new();
        }
        use markdown_parser::mdast::Node;
        fn definitions<'a>(node: &'a Node, out: &mut BTreeMap<String, &'a Node>) {
            if let Node::FootnoteDefinition(n) = node {
                out.entry(n.identifier.clone()).or_insert(node);
            }
            if let Some(children) = node.children() {
                for n in children {
                    definitions(n, out);
                }
            }
        }
        fn references(node: &Node, skip_definitions: bool, out: &mut Vec<(String, usize)>) {
            if skip_definitions && matches!(node, Node::FootnoteDefinition(_)) {
                return;
            }
            if let Node::FootnoteReference(n) = node
                && let Some(p) = &n.position
            {
                out.push((n.identifier.clone(), p.start.offset));
            }
            if let Some(children) = node.children() {
                for n in children {
                    references(n, skip_definitions, out);
                }
            }
        }
        let snapshot = crate::syntax::Snapshot::new(&self.markdown);
        let Some(ast) = snapshot.ast.as_deref() else {
            return BTreeMap::new();
        };
        let mut defs = BTreeMap::new();
        definitions(ast, &mut defs);
        let mut ordered = vec![];
        references(ast, true, &mut ordered);
        let mut ids = BTreeMap::new();
        let mut queue = vec![];
        let mut cursor = 0;
        loop {
            for (id, _) in ordered.drain(..) {
                if defs.contains_key(&id) && !ids.contains_key(&id) {
                    queue.push(id.clone());
                    ids.insert(id, queue.len());
                }
            }
            if cursor >= queue.len() {
                break;
            }
            if let Some(children) = defs[&queue[cursor]].children() {
                for n in children {
                    references(n, true, &mut ordered);
                }
            }
            cursor += 1;
        }
        let mut all = vec![];
        references(ast, false, &mut all);
        all.into_iter()
            .filter_map(|(id, offset)| Some((self.origin(offset)?, *ids.get(&id)?)))
            .collect()
    }

    pub fn footnote_overrides(
        &self,
        numbers: &BTreeMap<(PathBuf, usize), usize>,
    ) -> BTreeMap<String, usize> {
        if numbers.is_empty() {
            return BTreeMap::new();
        }
        fn collect(node: &markdown_parser::mdast::Node, out: &mut Vec<(String, usize)>) {
            if let markdown_parser::mdast::Node::FootnoteReference(n) = node
                && let Some(p) = &n.position
            {
                out.push((n.identifier.clone(), p.start.offset));
            }
            if let Some(children) = node.children() {
                for n in children {
                    collect(n, out);
                }
            }
        }
        let snapshot = crate::syntax::Snapshot::new(&self.markdown);
        let mut refs = vec![];
        if let Some(ast) = snapshot.ast.as_deref() {
            collect(ast, &mut refs);
        }
        refs.into_iter()
            .filter_map(|(id, offset)| Some((id, *numbers.get(&self.origin(offset)?)?)))
            .collect()
    }
    pub fn source_matches(&self, path: &Path, text: &str) -> bool {
        self.sources.get(path).is_some_and(|s| s.as_ref() == text)
    }
    /// Retain a dependency-free fragment after an edit outside its source range.
    /// The caller must separately revalidate that it is still the same syntax kind.
    pub fn rebase_local_fragment(
        &self,
        path: &Path,
        old: &str,
        new: Arc<str>,
        before: Range<usize>,
        after: Range<usize>,
    ) -> Option<Self> {
        let raw = old.get(before.clone())?;
        // Unresolved references/footnotes can become active after an edit elsewhere.
        // They may not appear in the old rendered dependency metadata yet.
        if raw.contains(['[', ']'])
            || self.sources.len() != 1
            || !self.source_matches(path, old)
            || !self.references.is_empty()
            || !self.tasks.is_empty()
            || before.is_empty()
            || raw != new.get(after.clone())?
            || self.locations.is_empty()
            || self
                .locations
                .iter()
                .any(|m| m.path != path || m.start < before.start || m.source_end > before.end)
        {
            return None;
        }
        let mut retained = self.clone();
        for map in &mut retained.locations {
            map.start = after.start.checked_add(map.start - before.start)?;
            map.source_end = after.start.checked_add(map.source_end - before.start)?;
        }
        retained.sources.insert(path.to_owned(), new);
        Some(retained)
    }

    pub fn output_offset(&self, path: &Path, source: usize) -> Option<usize> {
        if let Some(m) = self
            .locations
            .iter()
            .find(|m| m.path == path && m.start <= source && source <= m.source_end)
        {
            return Some(if m.source_end - m.start == m.output.len() {
                m.output.start + source - m.start
            } else {
                m.output.start
            });
        }
        self.locations
            .iter()
            .filter(|m| m.path == path)
            .min_by_key(|m| m.start.abs_diff(source))
            .map(|m| m.output.start)
    }
}
/// Source-only preparation shared within one fragment batch. Contextual
/// footnote numbering and output/source maps remain private to each builder.
pub(crate) struct Prepared {
    snapshot: Arc<crate::syntax::Snapshot>,
    parsed: Arc<index::ParsedNote>,
    prefix_actions: Vec<(Range<usize>, Action)>,
    suffix_actions: Vec<(Range<usize>, Action)>,
}
impl Prepared {
    fn new(path: &Path, snapshot: Arc<crate::syntax::Snapshot>) -> Self {
        let parsed = Arc::new(index::parse_snapshot(&snapshot));
        Self::with_parsed(path, snapshot, parsed)
    }
    pub(crate) fn with_parsed(
        path: &Path,
        snapshot: Arc<crate::syntax::Snapshot>,
        parsed: Arc<index::ParsedNote>,
    ) -> Self {
        let source = &snapshot.source;
        let mut actions: Vec<_> = parsed
            .comments
            .iter()
            .map(|comment| {
                (
                    comment.range.clone(),
                    if comment.block {
                        Action::Remove
                    } else {
                        Action::Literal("<!---->".into())
                    },
                )
            })
            .collect();
        if crate::properties::parsed_pdf_source(path).is_some() {
            static SCAN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
                regex::Regex::new(r"(?m)^!\[原式 · 第 [0-9]+ 页\]\(data:image/[^;\n]+;base64,[A-Za-z0-9+/=]+\)\r?$").unwrap()
            });
            actions.extend(
                SCAN.find_iter(source)
                    .map(|scan| (scan.range(), Action::Remove)),
            );
            actions.extend(
                crate::paper_references::reference_edits(source)
                    .into_iter()
                    .map(|(span, replacement)| (span, Action::Literal(replacement.into()))),
            );
        }
        if let Some(ast) = snapshot.ast.as_deref() {
            actions.extend(reference_actions(ast));
        }
        // Full embed ranges must precede reference-image actions with the same range.
        actions.splice(
            0..0,
            parsed.markdown_embeds.iter().map(|embed| {
                (
                    embed.range.clone(),
                    Action::NoteEmbed(embed.target.clone(), embed.label.clone()),
                )
            }),
        );
        let prefix_actions = actions;
        let mut actions = Vec::new();
        for link in parsed.links.iter().cloned() {
            let bang = link
                .range
                .start
                .checked_sub(1)
                .filter(|i| source.as_bytes()[*i] == b'!');
            let embed = bang.is_some_and(|i| {
                source[..i]
                    .bytes()
                    .rev()
                    .take_while(|b| *b == b'\\')
                    .count()
                    % 2
                    == 0
            });
            let mut range = link.range.clone();
            if embed {
                range.start -= 1;
            }
            actions.push((range, Action::Wiki(link, embed)));
        }
        for (range, url) in parsed.destinations.iter().cloned() {
            actions.push((range, Action::Destination(url)));
        }
        actions.extend(
            parsed
                .html_destinations
                .iter()
                .cloned()
                .map(|(range, url)| (range, Action::Destination(url))),
        );
        for span in crate::markdown::spans_snapshot(&snapshot)
            .into_iter()
            .filter(|s| s.kind == crate::markdown::Kind::Highlight)
        {
            actions.push((span.markers[0].clone(), Action::Literal("<mark>".into())));
            actions.push((span.markers[1].clone(), Action::Literal("</mark>".into())));
        }
        for block in &parsed.blocks {
            actions.push((block.marker.clone(), Action::Remove));
        }
        Self {
            snapshot,
            parsed,
            prefix_actions,
            suffix_actions: actions,
        }
    }
}

struct Builder<'a> {
    index: &'a Index,
    output: ReadingDocument,
    maps: Vec<SourceMap>,
    sources: BTreeMap<PathBuf, Arc<str>>,
    stack: Vec<(PathBuf, Range<usize>)>,
    quote: usize,
    line_start: bool,
    embedded_bytes: usize,
    footnote_namespaces: BTreeMap<PathBuf, usize>,
    footnote_identifiers: BTreeMap<(PathBuf, String), usize>,
    included_footnotes: std::collections::BTreeSet<(PathBuf, String)>,
    footnote_indent: usize,
    snapshots: BTreeMap<PathBuf, Arc<Prepared>>,
}
#[derive(Clone)]
enum Action {
    Wiki(index::WikiLink, bool),
    NoteEmbed(String, String),
    Destination(String),
    Remove,
    Literal(String),
    InlineFootnote(crate::syntax::InlineFootnote, String),
    ReferenceImage(String, String, Option<String>),
    ReferenceLink(String, Option<String>),
}

fn reference_actions(ast: &markdown_parser::mdast::Node) -> Vec<(Range<usize>, Action)> {
    use markdown_parser::mdast::Node;
    fn definitions(node: &Node, out: &mut BTreeMap<String, (String, Option<String>)>) {
        if let Node::Definition(n) = node {
            out.entry(n.identifier.to_lowercase())
                .or_insert_with(|| (n.url.clone(), n.title.clone()));
        }
        if let Some(children) = node.children() {
            for child in children {
                definitions(child, out);
            }
        }
    }
    fn images(
        node: &Node,
        definitions: &BTreeMap<String, (String, Option<String>)>,
        out: &mut Vec<(Range<usize>, Action)>,
    ) {
        if let Node::Image(n) = node
            && let Some(p) = &n.position
            && n.alt
                .rsplit_once('|')
                .is_some_and(|(_, size)| image_dimensions(size).is_some())
        {
            out.push((
                p.start.offset..p.end.offset,
                Action::ReferenceImage(n.alt.clone(), n.url.clone(), n.title.clone()),
            ));
        }
        if let Node::ImageReference(n) = node
            && let Some(p) = &n.position
            && let Some((url, title)) = definitions.get(&n.identifier.to_lowercase())
        {
            out.push((
                p.start.offset..p.end.offset,
                Action::ReferenceImage(n.alt.clone(), url.clone(), title.clone()),
            ));
        }
        if let Node::LinkReference(n) = node
            && let Some(p) = &n.position
            && let Some(last) = n.children.last().and_then(Node::position)
            && let Some((url, title)) = definitions.get(&n.identifier.to_lowercase())
        {
            // Keep formatted label text available to other inline actions.
            out.push((
                last.end.offset..p.end.offset,
                Action::ReferenceLink(url.clone(), title.clone()),
            ));
        }
        if let Some(children) = node.children() {
            for child in children {
                images(child, definitions, out);
            }
        }
    }
    let mut defs = BTreeMap::new();
    definitions(ast, &mut defs);
    let mut actions = vec![];
    images(ast, &defs, &mut actions);
    actions
}
fn reference_title(title: Option<String>) -> String {
    title
        .map(|title| format!(" \"{}\"", title.replace('\\', "\\\\").replace('"', "\\\"")))
        .unwrap_or_default()
}

fn label(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]")
        .replace(['\r', '\n'], " ")
}
fn image_target(target: &str) -> bool {
    image_path(Path::new(target.split('#').next().unwrap_or("")))
}
pub(crate) fn image_path(path: &Path) -> bool {
    path.extension().is_some_and(|e| {
        matches!(
            e.to_string_lossy().to_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "avif"
        )
    })
}
pub(crate) fn image_dimensions(value: &str) -> Option<(u32, Option<u32>)> {
    let (width, height) = value
        .split_once('x')
        .map_or((value, None), |(w, h)| (w, Some(h)));
    let width = width
        .parse::<u32>()
        .ok()
        .filter(|w| (1..=10000).contains(w))?;
    let height = height
        .and_then(|h| h.parse::<u32>().ok())
        .filter(|h| (1..=10000).contains(h));
    Some((width, height))
}

fn image_attributes(width: u32, height: Option<u32>) -> String {
    let height = height
        .map(|h| format!(" height=\"{h}\""))
        .unwrap_or_default();
    format!("width=\"{width}\"{height}")
}

fn html_attribute(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
pub fn attachment_target(target: &str) -> bool {
    image_target(target)
        || Path::new(target.split('#').next().unwrap_or(""))
            .extension()
            .is_some_and(|e| {
                matches!(
                    e.to_string_lossy().to_lowercase().as_str(),
                    "pdf" | "mp3" | "wav" | "ogg" | "m4a" | "mp4" | "webm" | "mov" | "flac"
                )
            })
}
impl Builder<'_> {
    fn push(&mut self, text: &str, origin: Option<(&Path, usize)>) {
        let mut offset = 0;
        for part in text.split_inclusive('\n') {
            if self.line_start && self.quote > 0 {
                self.output.markdown.push_str(&"> ".repeat(self.quote));
            }
            if self.line_start && self.footnote_indent > 0 {
                self.output
                    .markdown
                    .push_str(&"    ".repeat(self.footnote_indent));
            }
            let start = self.output.markdown.len();
            self.output.markdown.push_str(part);
            if let Some((path, source)) = origin {
                self.maps.push(SourceMap {
                    output: start..self.output.markdown.len(),
                    path: path.to_path_buf(),
                    start: source + offset,
                    source_end: source + offset + part.len(),
                });
            }
            self.line_start = part.ends_with('\n');
            offset += part.len();
        }
    }
    fn reference(&mut self, from: &Path, target: String, wiki: bool) -> String {
        let id = self.output.references.len();
        self.output.references.push(Reference {
            from: from.to_path_buf(),
            target,
            wiki,
        });
        format!("inkstone-reference:{id}")
    }
    fn prepare_note(&mut self, path: &Path, source: &Arc<str>) -> Arc<Prepared> {
        if let Some(cached) = self
            .snapshots
            .get(path)
            .filter(|p| p.snapshot.source == *source)
        {
            return cached.clone();
        }
        let prepared = Arc::new(Prepared::new(
            path,
            Arc::new(crate::syntax::Snapshot::new(source)),
        ));
        self.snapshots.insert(path.to_path_buf(), prepared.clone());
        prepared
    }
    fn note_embed(&mut self, path: &Path, target: &str, title: &str, wiki: bool, uri: &str) {
        let (resolution, section) = if wiki {
            (
                self.index.resolve(path, target),
                target.split_once('#').map(|(_, s)| s.to_owned()),
            )
        } else {
            self.index.resolve_markdown(path, target)
        };
        let target = match resolution {
            Resolution::Found(p) => Some(p),
            Resolution::Missing(p) if self.sources.contains_key(&p) => Some(p),
            _ => None,
        };
        self.push("\n\n", None);
        self.quote += 1;
        self.push(&format!("[{}]({uri})\n\n", label(title)), None);
        if let Some(target) = target {
            if let Some(text) = self.sources.get(&target).cloned().or_else(|| {
                self.index
                    .notes
                    .get(&target)
                    .map(|n| Arc::<str>::from(n.text.as_str()))
            }) {
                let part = section.as_deref().map_or_else(
                    || Some(0..text.len()),
                    |fragment| {
                        let anchor = if wiki {
                            index::anchor_range
                        } else {
                            index::anchor_range_decoded
                        };
                        let prepared = self.prepare_note(&target, &text);
                        anchor(&text, &prepared.parsed, fragment)
                    },
                );
                if let Some(part) = part {
                    self.note(&target, text, part);
                } else {
                    self.push("*未找到指定的标题或块。*\n", None);
                }
            } else {
                self.push("*未找到嵌入的笔记。*\n", None);
            }
        } else {
            self.push("*未找到唯一的嵌入目标。*\n", None);
        }
        self.push("\n", None);
        self.quote -= 1;
        self.push("\n", None);
    }
    fn note(&mut self, path: &Path, source: Arc<str>, range: Range<usize>) {
        if self.stack.len() >= 8 || self.stack.iter().any(|(p, r)| p == path && *r == range) {
            self.push("*检测到循环嵌入，已停止展开。*\n", None);
            return;
        }
        if !self.stack.is_empty() {
            if self.embedded_bytes.saturating_add(range.len()) > 2_000_000 {
                self.push("*嵌入内容超过显示上限，请点击标题打开原笔记。*\n", None);
                return;
            }
            self.embedded_bytes += range.len();
        }
        self.stack.push((path.to_path_buf(), range.clone()));
        self.sources.insert(path.to_path_buf(), source.clone());
        let prepared = self.prepare_note(path, &source);
        let parsed = &prepared.parsed;
        let mut actions: Vec<_> = prepared
            .prefix_actions
            .iter()
            .filter(|(span, _)| range.start <= span.start && span.end <= range.end)
            .cloned()
            .collect();
        let mut definitions = BTreeMap::new();
        for (span, id) in &parsed.footnote_definitions {
            if definitions.contains_key(id) {
                actions.push((span.clone(), Action::Remove));
            } else {
                definitions.insert(id.clone(), span.clone());
            }
        }
        for (id, definition) in &definitions {
            if range.start <= definition.start && definition.end <= range.end {
                self.included_footnotes
                    .insert((path.to_path_buf(), id.clone()));
            }
        }
        let mut needed: Vec<_> = parsed
            .footnote_references
            .iter()
            .filter(|(r, _)| range.start <= r.start && r.end <= range.end)
            .filter(|(r, _)| {
                !parsed
                    .footnote_definitions
                    .iter()
                    .any(|(d, _)| d != &range && d.start <= r.start && r.end <= d.end)
            })
            .map(|(_, id)| id.clone())
            .collect();
        let mut seen: std::collections::BTreeSet<_> = needed.iter().cloned().collect();
        let mut i = 0;
        while i < needed.len() {
            if let Some(definition) = definitions.get(&needed[i]) {
                for (r, id) in &parsed.footnote_references {
                    if definition.start <= r.start
                        && r.end <= definition.end
                        && seen.insert(id.clone())
                    {
                        needed.push(id.clone());
                    }
                }
            }
            i += 1;
        }
        let next = self.footnote_namespaces.len();
        let namespace = *self
            .footnote_namespaces
            .entry(path.to_path_buf())
            .or_insert(next);
        for (ordinal, note) in parsed.inline_footnotes.iter().enumerate() {
            actions.push((
                note.range.clone(),
                Action::InlineFootnote(note.clone(), format!("inline-fn{namespace}-{ordinal}")),
            ));
        }
        let mut inline_definitions = vec![];
        for (span, identifier) in &parsed.footnotes {
            if definitions.contains_key(identifier) {
                let next = self.footnote_identifiers.len();
                let id = *self
                    .footnote_identifiers
                    .entry((path.to_path_buf(), identifier.clone()))
                    .or_insert(next);
                actions.push((span.clone(), Action::Literal(format!("fn{namespace}-{id}"))));
            }
        }
        actions.extend(
            prepared
                .suffix_actions
                .iter()
                .filter(|(span, _)| range.start <= span.start && span.end <= range.end)
                .cloned(),
        );
        actions.sort_by_key(|(r, _)| (r.start, std::cmp::Reverse(r.end)));
        let mut cursor = range
            .start
            .max(crate::properties::block(&source).map_or(0, |r| r.end));
        for (span, action) in actions {
            if span.start < cursor || span.end > range.end {
                continue;
            }
            self.push(&source[cursor..span.start], Some((path, cursor)));
            match action {
                Action::Destination(url) => {
                    let uri = self.reference(path, url, false);
                    self.push(&uri, None);
                }
                Action::Remove => (),
                Action::Literal(text) => self.push(&text, None),
                Action::ReferenceLink(url, title) => {
                    let uri = self.reference(path, url, false);
                    self.push(&format!("]({uri}{})", reference_title(title)), None);
                }
                Action::ReferenceImage(alt, url, title) => {
                    let uri = self.reference(path, url, false);
                    let start = self.output.markdown.len();
                    if let Some((alt, (width, height))) = alt
                        .rsplit_once('|')
                        .and_then(|(alt, size)| image_dimensions(size).map(|size| (alt, size)))
                    {
                        let title = title
                            .map(|t| format!(" title=\"{}\"", html_attribute(&t)))
                            .unwrap_or_default();
                        self.push(
                            &format!(
                                "<img src=\"{uri}\" alt=\"{}\" {}{title} />",
                                html_attribute(alt),
                                image_attributes(width, height)
                            ),
                            None,
                        );
                    } else {
                        let title = reference_title(title);
                        self.push(&format!("![{}]({uri}{title})", label(&alt)), None);
                    }
                    self.maps.push(SourceMap {
                        output: start..self.output.markdown.len(),
                        path: path.to_path_buf(),
                        start: span.start,
                        source_end: span.end,
                    });
                }
                Action::InlineFootnote(note, id) => {
                    let start = self.output.markdown.len();
                    self.push(&format!("[^{id}]"), None);
                    // Atomic generated reference: map its whole visible marker
                    // back to the original inline reference rather than inventing offsets.
                    self.maps.push(SourceMap {
                        output: start..self.output.markdown.len(),
                        path: path.to_path_buf(),
                        start: note.range.start,
                        source_end: note.range.end,
                    });
                    inline_definitions.push((note, id));
                }
                Action::NoteEmbed(target, title) => {
                    let uri = self.reference(path, target.clone(), false);
                    self.note_embed(path, &target, &title, false, &uri);
                }
                Action::Wiki(link, embed) => {
                    let uri = self.reference(path, link.target.clone(), true);
                    if embed && image_target(&link.target) {
                        if let Some((width, height)) = image_dimensions(&link.label) {
                            self.push(
                                &format!(
                                    "<img src=\"{uri}\" {} />",
                                    image_attributes(width, height)
                                ),
                                None,
                            );
                        } else {
                            self.push(&format!("![{}]({uri})", label(&link.label)), None);
                        }
                    } else if embed && attachment_target(&link.target) {
                        self.push(
                            &format!("\n\n[附件：{}]({uri})\n\n", label(&link.label)),
                            None,
                        );
                    } else if embed {
                        self.note_embed(path, &link.target, &link.label, true, &uri);
                    } else {
                        self.push(&format!("[{}]({uri})", label(&link.label)), None);
                    }
                }
            }
            cursor = span.end;
        }
        if cursor <= range.end {
            self.push(&source[cursor..range.end], Some((path, cursor)));
        }
        for (note, id) in inline_definitions {
            if !self
                .included_footnotes
                .insert((path.to_path_buf(), id.clone()))
            {
                continue;
            }
            self.push(&format!("\n\n[^{id}]: "), None);
            self.footnote_indent += 1;
            self.note(path, source.clone(), note.content);
            self.footnote_indent -= 1;
            self.push("\n", None);
        }
        for id in needed {
            if !self
                .included_footnotes
                .contains(&(path.to_path_buf(), id.clone()))
                && let Some(definition) = definitions.get(&id)
            {
                self.included_footnotes.insert((path.to_path_buf(), id));
                self.push("\n\n", None);
                self.note(path, source.clone(), definition.clone());
            }
        }
        self.stack.pop();
    }
    fn finish(mut self) -> ReadingDocument {
        // A GFM task checkbox requires a literal opening bracket. Most prose,
        // code and math projections need no second parse for task mapping.
        // If output is unchanged, its existing syntax snapshot is also valid.
        let tasks = if !self.output.markdown.contains('[') {
            Vec::new()
        } else if let Some(snapshot) = self
            .snapshots
            .values()
            .find(|prepared| prepared.snapshot.source.as_ref() == self.output.markdown)
        {
            snapshot.parsed.tasks.clone()
        } else {
            index::parse(&self.output.markdown).tasks
        };
        for task in tasks {
            if let Some(map) = self
                .maps
                .get(
                    self.maps
                        .partition_point(|m| m.output.end <= task.marker.start),
                )
                .filter(|m| m.output.start <= task.marker.start && task.marker.end <= m.output.end)
                && let Some(baseline) = self.sources.get(&map.path)
            {
                let start = map.start + task.marker.start - map.output.start;
                self.output.tasks.push(TaskTarget {
                    rendered_start: task.start,
                    path: map.path.clone(),
                    marker: start..start + task.marker.len(),
                    baseline: baseline.clone(),
                });
            }
        }
        self.output.locations = self.maps;
        self.output.sources = self.sources;
        self.output
    }
}
#[cfg(test)]
pub(crate) fn reading_document(index: &Index, path: &Path, source: &str) -> ReadingDocument {
    reading_snapshot(
        index,
        path,
        Arc::new(crate::syntax::Snapshot::new(source)),
        0..source.len(),
    )
}

pub fn reading_snapshot(
    index: &Index,
    path: &Path,
    snapshot: Arc<crate::syntax::Snapshot>,
    range: Range<usize>,
) -> ReadingDocument {
    let _span = crate::performance::span(crate::performance::Stage::ReadingProjection);
    reading_prepared(index, path, Arc::new(Prepared::new(path, snapshot)), range)
}

pub(crate) fn reading_prepared(
    index: &Index,
    path: &Path,
    prepared: Arc<Prepared>,
    range: Range<usize>,
) -> ReadingDocument {
    let source = prepared.snapshot.source.clone();
    let mut builder = Builder {
        index,
        output: ReadingDocument::default(),
        maps: vec![],
        sources: BTreeMap::new(),
        stack: vec![],
        quote: 0,
        line_start: true,
        embedded_bytes: 0,
        footnote_namespaces: BTreeMap::new(),
        footnote_identifiers: BTreeMap::new(),
        included_footnotes: Default::default(),
        footnote_indent: 0,
        snapshots: BTreeMap::from([(path.to_path_buf(), prepared)]),
    };
    builder.note(path, source, range);
    builder.finish()
}

/// Resolve local media within the vault, respecting Markdown-relative and wiki-root paths.
pub fn asset_path(root: &Path, reference: &Reference, files: &[PathBuf]) -> Option<PathBuf> {
    resolve_asset(root, reference, |name| {
        let mut matches = files.iter().filter(|p| {
            p.file_name()
                .is_some_and(|file| file.to_string_lossy().eq_ignore_ascii_case(name))
        });
        let first = matches.next()?;
        matches.next().is_none().then_some(first.as_path())
    })
}

/// Share the basename lookup across a scan. Relative and explicit paths still
/// take priority and do not require materializing the catalog.
pub(crate) struct AssetResolver<'a> {
    files: &'a [PathBuf],
    names: std::cell::OnceCell<std::collections::HashMap<String, Option<&'a Path>>>,
}
impl<'a> AssetResolver<'a> {
    pub(crate) fn new(files: &'a [PathBuf]) -> Self {
        Self {
            files,
            names: Default::default(),
        }
    }

    pub(crate) fn resolve(&self, root: &Path, reference: &Reference) -> Option<PathBuf> {
        resolve_asset(root, reference, |name| {
            self.names
                .get_or_init(|| {
                    let mut names = std::collections::HashMap::new();
                    for path in self.files {
                        if let Some(file) = path.file_name() {
                            names
                                .entry(file.to_string_lossy().to_ascii_lowercase())
                                .and_modify(|entry| *entry = None)
                                .or_insert(Some(path.as_path()));
                        }
                    }
                    names
                })
                .get(&name.to_ascii_lowercase())
                .copied()
                .flatten()
        })
    }
}

fn resolve_asset<'a>(
    root: &Path,
    reference: &Reference,
    unique_basename: impl FnOnce(&str) -> Option<&'a Path>,
) -> Option<PathBuf> {
    let target = reference.target.split('#').next()?;
    let decoded = if reference.wiki {
        target.into()
    } else {
        percent_encoding::percent_decode_str(target)
            .decode_utf8()
            .ok()?
    };
    if decoded.contains(':') {
        return None;
    }
    let relative = Path::new(decoded.as_ref());
    let mut candidates = vec![];
    if !reference.wiki
        || !decoded.contains('/')
        || decoded.starts_with("./")
        || decoded.starts_with("../")
    {
        candidates.push(
            reference
                .from
                .parent()
                .unwrap_or(Path::new(""))
                .join(relative),
        );
    }
    if reference.wiki || decoded.starts_with('/') {
        candidates.push(PathBuf::from(decoded.trim_start_matches('/')));
    }
    let resolve = |candidate: &Path| {
        let mut clean = PathBuf::new();
        for c in candidate.components() {
            match c {
                Component::Normal(s) => clean.push(s),
                Component::CurDir => (),
                Component::ParentDir => {
                    if !clean.pop() {
                        return None;
                    }
                }
                _ => return None,
            }
        }
        std::fs::canonicalize(root.join(clean))
            .ok()
            .filter(|path| path.starts_with(root) && path.is_file())
    };
    for candidate in candidates {
        if let Some(path) = resolve(&candidate) {
            return Some(path);
        }
    }
    if !decoded.contains(['/', '\\']) {
        return resolve(unique_basename(&decoded)?);
    }
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn heading_numbering_uses_original_article_numbers_for_embeds_and_fragments() {
        let path = Path::new("host.md");
        let source = "# First\n\n![[child]]\n\n# Second\n\n> [!note]\n> ## Nested\n";
        let mut index = Index::default();
        index.update(path.into(), source.into());
        index.update("child.md".into(), "# Child\n\n## Sub".into());
        let mut doc = reading_document(&index, path, source);
        doc.number_headings();
        let titles: Vec<_> = index::parse(&doc.markdown)
            .headings
            .into_iter()
            .map(|h| h.title)
            .collect();
        assert_eq!(
            titles,
            ["1 First", "1 Child", "1.1 Sub", "2 Second", "2.1 Nested"]
        );
        let snapshot = Arc::new(crate::syntax::Snapshot::new(source));
        let start = source.find("> [!note]").unwrap();
        let mut fragment = reading_snapshot(&index, path, snapshot, start..source.len());
        fragment.number_headings();
        assert!(fragment.markdown.contains("2.1 Nested"));
    }

    #[test]
    fn heading_numbering_preserves_source_maps_tasks_and_markdown_structure() {
        let path = Path::new("note.md");
        let source = "---\ntitle: test\n---\n# **中文**\r\n\r\n## 子节\r\n- [ ] task\r\n\r\n```md\r\n# code\r\n```\r\n\r\nSetext\r\n======\r\n\r\n#\r\n";
        let mut index = Index::default();
        index.update(path.into(), source.into());
        let mut document = reading_document(&index, path, source);
        let original = document.clone();
        document.number_headings();
        assert!(document.markdown.contains("# 1 **中文**"));
        assert!(document.markdown.contains("## 1.1 子节"));
        assert!(document.markdown.contains("2 Setext"));
        assert!(document.markdown.contains("# code"));
        assert_eq!(index::parse(&document.markdown).headings.len(), 4);
        assert_eq!(index::parse(&document.markdown).headings[3].title, "3");
        assert!(document.source_matches(path, source));
        for word in ["中文", "子节", "task", "code", "Setext"] {
            let before = original.markdown.find(word).unwrap();
            let after = document.markdown.find(word).unwrap();
            assert_eq!(document.origin(after), original.origin(before), "{word}");
        }
        let task = &document.tasks[0];
        assert_eq!(task.marker, original.tasks[0].marker);
        assert_eq!(task.baseline.as_ref(), source);
        assert_eq!(
            &document.markdown[task.rendered_start..task.rendered_start + 1],
            "-"
        );
        let task_before = original.tasks[0].rendered_start;
        assert_eq!(
            document.origin(task.rendered_start),
            original.origin(task_before)
        );
    }

    #[test]
    fn local_fragment_rebase_rejects_dependencies_and_invalid_provenance() {
        use super::{ReadingDocument, Reference, TaskTarget};
        use std::{
            path::{Path, PathBuf},
            sync::Arc,
        };
        let path = Path::new("note.md");
        let old: Arc<str> = "top\n\nliteral fragment\n\ntail".into();
        let before = 5..21;
        let doc = ReadingDocument::graphic_fragment(path, old.clone(), before.clone());
        let new: Arc<str> = format!("中文\n{old}").into();
        let shift = new.len() - old.len();
        let after = before.start + shift..before.end + shift;
        let rebase = |document: &ReadingDocument| {
            document.rebase_local_fragment(path, &old, new.clone(), before.clone(), after.clone())
        };
        let retained = rebase(&doc).unwrap();
        assert_eq!(retained.markdown, doc.markdown);
        assert!(retained.source_matches(path, &new));
        assert_eq!(
            retained.output_offset(path, after.start + 3),
            doc.output_offset(path, before.start + 3)
        );
        assert!(doc.source_matches(path, &old));
        let mut dependent = doc.clone();
        dependent.references.push(Reference {
            from: path.into(),
            target: "other.md".into(),
            wiki: false,
        });
        assert!(rebase(&dependent).is_none());
        let mut dependent = doc.clone();
        dependent.tasks.push(TaskTarget {
            rendered_start: 0,
            path: path.into(),
            marker: before.clone(),
            baseline: old.clone(),
        });
        assert!(rebase(&dependent).is_none());
        let mut foreign = doc.clone();
        foreign
            .sources
            .insert(PathBuf::from("other.md"), "foreign".into());
        assert!(rebase(&foreign).is_none());
        let mut outside = doc.clone();
        outside.locations[0].start = before.start - 1;
        assert!(rebase(&outside).is_none());
        assert!(
            doc.rebase_local_fragment(path, "stale", new.clone(), before.clone(), after.clone())
                .is_none()
        );
        assert!(
            doc.rebase_local_fragment(path, &old, "changed".into(), before, after)
                .is_none()
        );
        let unresolved: Arc<str> = "[unknown]".into();
        let doc = ReadingDocument::graphic_fragment(path, unresolved.clone(), 0..unresolved.len());
        assert!(
            doc.rebase_local_fragment(
                path,
                &unresolved,
                format!("{unresolved}\n\n[unknown]: target.md").into(),
                0..unresolved.len(),
                0..unresolved.len()
            )
            .is_none()
        );
    }

    #[test]
    fn reference_links_keep_formatted_labels_when_definitions_are_outside_the_section() {
        let source = "# 显示\r\n\r\n[**粗体** ==高亮==][DEST]、[简写][]、[快捷]\r\n\r\n# 定义\r\n\r\n[dest]: ../target.md#标题 \"链接标题\"\r\n[简写]: short.md\r\n[快捷]: quick.md\r\n";
        let index = crate::index::Index::default();
        let path = std::path::Path::new("folder/note.md");
        let section = 0..source.find("# 定义").unwrap();
        let document = super::reading_snapshot(
            &index,
            path,
            std::sync::Arc::new(crate::syntax::Snapshot::new(source)),
            section,
        );
        assert!(
            document
                .markdown
                .contains("[**粗体** <mark>高亮</mark>](inkstone-reference:"),
            "{}",
            document.markdown
        );
        assert!(document.markdown.contains("\"链接标题\""));
        let parsed = crate::index::parse(&document.markdown);
        assert_eq!(parsed.standard_links.len(), 3);
        assert_eq!(
            document
                .references
                .iter()
                .map(|r| r.target.as_str())
                .collect::<Vec<_>>(),
            ["../target.md#标题", "short.md", "quick.md"]
        );
        assert!(document.references.iter().all(|r| r.from == path));
        assert_eq!(
            document.output_offset(path, source.find("粗体").unwrap()),
            document.markdown.find("粗体")
        );
        assert!(document.source_matches(path, source));
    }
    use super::*;
    #[test]
    fn html_links_and_images_keep_source_context_and_ignore_quoted_fake_attributes() {
        let source = r#"<div title="href='fake.md'"><a title="> title" href="真实.md?x=1&amp;y=2">跳转</a><img src='图 片.png'></div>
<script>const x = '<a href="bad.md">';</script>
<a href="after.md">after</a>"#;
        let document = reading_document(&Index::default(), Path::new("子目录/note.md"), source);
        assert_eq!(document.references.len(), 3, "{:?}", document.references);
        assert_eq!(document.references[0].target, "真实.md?x=1&y=2");
        assert_eq!(document.references[1].target, "图 片.png");
        assert_eq!(document.references[2].target, "after.md");
        assert!(
            document
                .references
                .iter()
                .all(|r| r.from == Path::new("子目录/note.md"))
        );
        assert!(document.markdown.contains("href=\"inkstone-reference:0\""));
        assert!(document.markdown.contains("src='inkstone-reference:1'"));
        assert!(document.source_matches(Path::new("子目录/note.md"), source));
    }
    #[test]
    fn inline_footnotes_convert_only_for_display_and_keep_body_links_and_source_mapping() {
        let source = "A^[短] B[^long] C^[**文字** [链接](target.md)]\r\n\r\n[^long]: named\r\n";
        let path = Path::new("note.md");
        let document = reading_document(&Index::default(), path, source);
        let parsed = index::parse(&document.markdown);
        assert_eq!(
            parsed.footnote_definitions.len(),
            3,
            "{}",
            document.markdown
        );
        assert_eq!(parsed.footnote_references.len(), 3);
        assert_eq!(document.references[0].target, "target.md");
        assert!(document.markdown.contains("**文字**"));
        assert!(document.source_matches(path, source));
        let start = source.find("^[短]").unwrap();
        assert_eq!(document.output_offset(path, start), Some(1));
        assert_eq!(document.output_offset(path, start + 2), Some(1));
    }
    #[test]
    fn uri_schemes_ignore_case_without_reclassifying_local_names() {
        for value in [
            "HTTPS://example.com/CaseSensitive?q=AbC",
            "HtTp://example.com",
            "MAILTO:User@example.com",
        ] {
            assert!(is_external_link(value));
        }
        for value in [
            "https-note.md",
            "httpx://example.com",
            "文件.md",
            "目录/HTTP:notes",
            "data:text/plain,hello",
            "javascript:alert(1)",
        ] {
            assert!(!is_external_link(value));
        }
        assert!(is_remote_image("DaTa:image/png;base64,AAAA"));
        assert!(is_remote_image("HTTPS://example.com/Picture.PNG"));
        assert!(!is_remote_image("MAILTO:User@example.com"));
        assert!(!is_remote_image("附件/图片.png"));
    }
    #[test]
    fn imported_attachment_formats_resolve_with_catalog_and_collisions() {
        use crate::{
            locations::{LinkFormat, attachment_link},
            vault::Vault,
        };
        let root = std::env::temp_dir().join(format!(
            "inkstone-asset-links-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let files = [
            "a/same.png",
            "same.png",
            "media/unique.png",
            "a/sub/中文 #1.png",
            "one/duplicate.png",
            "two/duplicate.png",
        ];
        for path in files {
            let absolute = root.join(path);
            std::fs::create_dir_all(absolute.parent().unwrap()).unwrap();
            std::fs::write(absolute, b"fixture").unwrap();
        }
        let recovery = root.with_extension("recovery");
        let vault = Vault::open(&root, &recovery).unwrap();
        let index = Index::build(&vault).unwrap();
        assert!(index.notes.is_empty());
        assert_eq!(index.files.len(), files.len());
        let from = Path::new("a/note.md");
        let resolver = AssetResolver::new(&index.files);
        for (origin, target, wiki, expected) in [
            ("a/note.md", "same.png", true, Some("a/same.png")),
            ("a/note.md", "same.png", false, Some("a/same.png")),
            ("other/note.md", "same.png", true, Some("same.png")),
            ("other/note.md", "same.png", false, None),
            ("other/note.md", "duplicate.png", true, None),
            (
                "other/note.md",
                "UNIQUE.PNG",
                true,
                Some("media/unique.png"),
            ),
            (
                "other/note.md",
                "unique.png",
                false,
                Some("media/unique.png"),
            ),
        ] {
            let reference = Reference {
                from: origin.into(),
                target: target.into(),
                wiki,
            };
            assert_eq!(
                resolver.resolve(&vault.root, &reference),
                asset_path(&vault.root, &reference, &index.files)
            );
            assert_eq!(
                asset_path(&vault.root, &reference, &index.files),
                expected.map(|path| std::fs::canonicalize(root.join(path)).unwrap()),
                "{reference:?}"
            );
        }
        for format in [
            LinkFormat::Shortest,
            LinkFormat::Relative,
            LinkFormat::Absolute,
        ] {
            for markdown in [false, true] {
                for path in files {
                    let link = attachment_link(
                        from,
                        Path::new(path),
                        &index.files,
                        format,
                        markdown,
                        true,
                    );
                    let rendered = reading_document(&index, from, &link);
                    assert_eq!(rendered.references.len(), 1, "{link}");
                    assert_eq!(
                        asset_path(&vault.root, &rendered.references[0], &index.files),
                        Some(std::fs::canonicalize(root.join(path)).unwrap()),
                        "{link}"
                    );
                }
            }
        }
        let reference = Reference {
            from: "a/note.md".into(),
            target: "duplicate.png".into(),
            wiki: true,
        };
        assert!(asset_path(&vault.root, &reference, &index.files).is_none());
        let outside = Reference {
            from: from.into(),
            target: "../../outside.png".into(),
            wiki: false,
        };
        assert!(asset_path(&vault.root, &outside, &index.files).is_none());
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(recovery).unwrap();
    }
    #[test]
    fn markdown_image_dimensions_keep_source_and_attributes() {
        let index = Index::default();
        for source in [
            "![图|160x80](image.png)",
            "![图|160x80][image]\n\n[image]: image.png",
        ] {
            let rendered = reading_document(&index, Path::new("source.md"), source);
            assert!(
                rendered.markdown.contains("width=\"160\" height=\"80\""),
                "{}",
                rendered.markdown
            );
            assert!(rendered.markdown.contains("alt=\"图\""));
            assert_eq!(rendered.references[0].target, "image.png");
            assert!(!rendered.references[0].wiki);
        }
        for size in ["0", "10001", "-1", "999999999999999999999"] {
            let source = format!("![图|{size}](image.png)");
            let rendered = reading_document(&index, Path::new("source.md"), &source);
            assert!(!rendered.markdown.contains("<img"), "{}", rendered.markdown);
        }
        let rendered = reading_document(
            &index,
            Path::new("source.md"),
            "![&quot;&lt;|160](image.png \"&quot;&lt;\")",
        );
        assert!(
            rendered.markdown.contains("alt=\"&quot;&lt;\""),
            "{}",
            rendered.markdown
        );
        assert!(rendered.markdown.contains("title=\"&quot;&lt;\""));
    }
    #[test]
    fn markdown_percent_encoded_heading_is_decoded_once() {
        let mut index = Index::default();
        index.update(
            "child.md".into(),
            "# %41\nliteral section\n\n# A\nwrong section".into(),
        );
        let source = "![section](child.md#%2541)";
        index.update("root.md".into(), source.into());
        let rendered = reading_document(&index, Path::new("root.md"), source);
        assert!(rendered.markdown.contains("literal section"));
        assert!(!rendered.markdown.contains("wrong section"));
        index.update("child.md".into(), "# %41\nliteral section".into());
        assert!(crate::link_audit::scan(Path::new("/nonexistent"), &index).is_empty());
    }
    #[test]
    fn markdown_note_embeds_keep_sections_tasks_and_cycles() {
        let mut index = Index::default();
        let child = "# Section\n- [ ] 嵌入任务\n\n# Other\n不应显示";
        index.update("hash#note.md".into(), child.into());
        let source =
            "![片段](hash%23note.md#Section)\n\n![引用][child]\n\n[child]: hash%23note.md#Section";
        index.update("root.md".into(), source.into());
        let rendered = reading_document(&index, Path::new("root.md"), source);
        assert_eq!(rendered.tasks.len(), 2);
        assert!(!rendered.markdown.contains("不应显示"));
        for task in &rendered.tasks {
            assert_eq!(task.path, Path::new("hash#note.md"));
            assert_eq!(&child[task.marker.clone()], " ");
        }
        assert_eq!(
            index.backlinks(Path::new("hash#note.md")),
            vec![PathBuf::from("root.md")]
        );
        index.update("cycle.md".into(), "![loop](cycle.md)".into());
        let rendered = reading_document(&index, Path::new("cycle.md"), "![loop](cycle.md)");
        assert!(rendered.markdown.contains("循环嵌入"));
    }
    #[test]
    fn formatted_wiki_aliases_resolve_and_embeds_keep_task_sources() {
        let mut index = Index::default();
        let child = "# Section\n- [ ] 嵌入任务\n";
        index.update("child.md".into(), child.into());
        let source = "[[child|*链接*]]\n\n![[child#Section|**嵌入**]]";
        index.update("root.md".into(), source.into());
        assert_eq!(
            index.backlinks(Path::new("child.md")),
            vec![PathBuf::from("root.md")]
        );
        let rendered = reading_document(&index, Path::new("root.md"), source);
        assert_eq!(rendered.references.len(), 2);
        assert!(rendered.markdown.contains("[*链接*](inkstone-reference:0)"));
        assert!(
            rendered
                .markdown
                .contains("[**嵌入**](inkstone-reference:1)")
        );
        assert_eq!(rendered.tasks.len(), 1);
        assert_eq!(rendered.tasks[0].path, Path::new("child.md"));
        assert_eq!(&child[rendered.tasks[0].marker.clone()], " ");
    }
    #[test]
    fn embedded_sections_keep_distinct_footnotes_and_pull_their_definitions() {
        let mut index = Index::default();
        let child = "# Section\nchild[^same]\n\n# Next\nother\n\n[^same]: CHILD";
        index.update("child.md".into(), child.into());
        let source = "root[^same]\n\n![[child#Section]]\n\n[^same]: ROOT";
        let rendered = reading_document(&index, Path::new("root.md"), source);
        assert!(rendered.markdown.contains("CHILD"));
        assert!(rendered.markdown.contains("ROOT"));
        let parsed = index::parse(&rendered.markdown);
        let ids: std::collections::BTreeSet<_> = parsed
            .footnote_definitions
            .iter()
            .map(|(_, id)| id)
            .collect();
        assert_eq!(ids.len(), 2, "{}", rendered.markdown);
    }
    #[test]
    fn embedded_sections_tasks_and_links_retain_original_sources() {
        let mut index = Index::default();
        let target = "# 第一节\n- [ ] 中文😀 [[其他]]\n\n# 第二节\n不应嵌入\n";
        index.update("目录/目标.md".into(), target.into());
        let source =
            "---\ntitle: 页面\n---\n[[目标|短名]]\n- [x] 本地任务\n![[目录/目标#第一节]]\n";
        let rendered = reading_document(&index, Path::new("首页.md"), source);
        assert!(rendered.markdown.contains("中文😀"));
        assert!(!rendered.markdown.contains("不应嵌入"));
        assert!(!rendered.markdown.contains("title:"));
        assert_eq!(rendered.tasks.len(), 2);
        assert_eq!(rendered.tasks[0].path, PathBuf::from("首页.md"));
        assert_eq!(&source[rendered.tasks[0].marker.clone()], "x");
        assert_eq!(rendered.tasks[1].path, PathBuf::from("目录/目标.md"));
        assert_eq!(&target[rendered.tasks[1].marker.clone()], " ");
        assert!(
            rendered
                .references
                .iter()
                .any(|r| r.from == Path::new("目录/目标.md") && r.target == "其他")
        );
    }
    #[test]
    fn cyclic_embeds_stop_and_code_is_literal() {
        let mut index = Index::default();
        index.update("a.md".into(), "![[b]]".into());
        index.update("b.md".into(), "![[a]]".into());
        let source = "![[b]]\n`![[b]]`\n";
        let r = reading_document(&index, Path::new("a.md"), source);
        assert!(r.markdown.contains("循环嵌入"));
        assert!(r.markdown.contains("`![[b]]`"));
        assert!(r.markdown.len() < 2000);
    }
}
