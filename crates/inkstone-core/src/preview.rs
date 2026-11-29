//! Source-backed candidates for transient live presentation.
use crate::syntax::Snapshot;
use markdown_parser::mdast::Node;
use std::ops::Range;
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
    sync::Arc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GraphicKind {
    InlineMath,
    BlockMath,
    Mermaid,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Role {
    Content,
    Reference,
    Footer(Vec<Range<usize>>),
    Hidden,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub source: Range<usize>,
    pub block: bool,
    pub role: Role,
}

pub fn candidates(snapshot: &Snapshot) -> Vec<Candidate> {
    candidates_with_parsed(snapshot, &crate::index::parse_snapshot(snapshot))
}

fn candidates_with_parsed(
    snapshot: &Snapshot,
    parsed: &crate::index::ParsedNote,
) -> Vec<Candidate> {
    fn walk(node: &Node, source: &str, out: &mut Vec<Candidate>) {
        let raw = node
            .position()
            .and_then(|p| source.get(p.start.offset..p.end.offset))
            .unwrap_or_default();
        let block = match node {
            Node::Math(_) | Node::Table(_) | Node::Code(_) => Some(true),
            Node::InlineMath(_) | Node::Image(_) | Node::ImageReference(_) => Some(false),
            Node::Blockquote(_)
                if raw
                    .lines()
                    .next()
                    .is_some_and(|l| l.trim_start_matches([' ', '\t', '>']).starts_with("[!")) =>
            {
                Some(true)
            }
            Node::Paragraph(p)
                if p.children
                    .iter()
                    .any(|n| matches!(n, Node::Html(h) if presented_html(&h.value))) =>
            {
                Some(true)
            }
            Node::Html(h) if presented_html(&h.value) => Some(true),
            _ => None,
        };
        if let Some(block) = block {
            if let Some(p) = node.position() {
                out.push(Candidate {
                    source: p.start.offset..p.end.offset,
                    block,
                    role: Role::Content,
                });
            }
            return;
        }
        if matches!(
            node,
            Node::Code(_) | Node::InlineCode(_) | Node::Yaml(_) | Node::Html(_)
        ) {
            return;
        }
        if let Some(children) = node.children() {
            for n in children {
                walk(n, source, out);
            }
        }
    }
    let mut out = vec![];
    if let Some(ast) = snapshot.ast.as_deref() {
        walk(ast, &snapshot.source, &mut out);
    }
    for candidate in &mut out {
        if parsed
            .markdown_embeds
            .binary_search_by_key(&candidate.source.start, |embed| embed.range.start)
            .is_ok_and(|i| parsed.markdown_embeds[i].range == candidate.source)
        {
            candidate.block = true;
        }
    }
    for link in &parsed.links {
        if link.range.start > 0
            && snapshot.source.as_bytes()[link.range.start - 1] == b'!'
            && snapshot.source[..link.range.start - 1]
                .bytes()
                .rev()
                .take_while(|b| *b == b'\\')
                .count()
                % 2
                == 0
        {
            out.push(Candidate {
                source: link.range.start - 1..link.range.end,
                block: !crate::rendering::attachment_target(&link.target),
                role: Role::Content,
            });
        }
    }
    out.sort_by_key(|c| (c.source.start, std::cmp::Reverse(c.source.end)));
    let mut end = 0;
    out.retain(|c| {
        if c.source.start < end {
            false
        } else {
            end = c.source.end;
            true
        }
    });
    out
}

/// Tags the reading renderer actually restyles or replaces. Anything else,
/// including custom elements such as `<user-context>`, must stay literal source.
/// Promoting it to a live widget drops the tag, and the widget is removed for a
/// frame on every unrelated edit, so the tag flickers.
fn presented_html(value: &str) -> bool {
    const NAMES: &[&str] = &[
        "a",
        "b",
        "blockquote",
        "br",
        "code",
        "del",
        "details",
        "div",
        "em",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "hr",
        "i",
        "img",
        "kbd",
        "li",
        "mark",
        "ol",
        "p",
        "pre",
        "s",
        "span",
        "strike",
        "strong",
        "sub",
        "summary",
        "sup",
        "table",
        "tbody",
        "td",
        "th",
        "thead",
        "tr",
        "u",
        "ul",
    ];
    if value.trim_start().starts_with("<!--") {
        return false;
    }
    let mut rest = value;
    while let Some(start) = rest.find('<') {
        rest = &rest[start + 1..];
        if let Some(comment) = rest.strip_prefix("!--") {
            let Some(end) = comment.find("-->") else {
                return false;
            };
            rest = &comment[end + 3..];
            continue;
        }
        let rest_trimmed = rest.trim_start_matches(['/', '!', ' ', '\t', '\n', '\r']);
        let end = rest_trimmed
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .unwrap_or(rest_trimmed.len());
        let name = &rest_trimmed[..end];
        // Custom elements contain a hyphen. A prefix such as `user` must not
        // match a known tag, and `b-custom` is not `<b>`.
        if !name.is_empty()
            && !name.contains('-')
            && NAMES.iter().any(|known| name.eq_ignore_ascii_case(known))
        {
            return true;
        }
        // A '<' inside an attribute value is literal, not a nested tag.
        let attributes = &rest_trimmed[end..];
        let mut quote = None;
        let mut close = None;
        for (offset, ch) in attributes.char_indices() {
            if quote == Some(ch) {
                quote = None;
            } else if quote.is_none() {
                if matches!(ch, '\'' | '"') {
                    quote = Some(ch);
                } else if ch == '>' {
                    close = Some(offset);
                    break;
                }
            }
        }
        let Some(close) = close else {
            return false;
        };
        rest = &attributes[close + 1..];
    }
    false
}

pub struct Fragment {
    pub candidate: Candidate,
    pub document: crate::rendering::ReadingDocument,
    pub numbers: BTreeMap<String, usize>,
    pub targets: Vec<(usize, std::path::PathBuf, usize)>,
    pub graphic: Option<(GraphicKind, String)>,
}

/// Resolve one retained content candidate using the same representation as the
/// background projection, including synthetic fences for literal code blocks.
pub fn content_document(
    index: &crate::index::Index,
    path: &Path,
    snapshot: Arc<Snapshot>,
    range: Range<usize>,
) -> crate::rendering::ReadingDocument {
    fn code_at<'a>(
        node: &'a Node,
        range: &Range<usize>,
    ) -> Option<&'a markdown_parser::mdast::Code> {
        let position = node.position()?;
        if position.start.offset > range.start || position.end.offset < range.end {
            return None;
        }
        if let Node::Code(code) = node
            && position.start.offset == range.start
            && position.end.offset == range.end
        {
            return Some(code);
        }
        node.children()?
            .iter()
            .find_map(|child| code_at(child, range))
    }
    if let Some(code) = snapshot
        .ast
        .as_deref()
        .and_then(|node| code_at(node, &range))
    {
        return crate::rendering::ReadingDocument::code_fragment(
            path,
            snapshot.source.clone(),
            range,
            code,
        );
    }
    crate::rendering::reading_snapshot(index, path, snapshot, range)
}

// Index once: looking up each formula by walking the entire AST makes opening
// a note quadratic in its formula count. Exact ranges exclude nested graphics
// owned by a table, callout, or footnote footer.
fn graphics(node: &Node, out: &mut BTreeMap<(usize, usize), (GraphicKind, String)>) {
    let graphic = match node {
        Node::InlineMath(n) => Some((GraphicKind::InlineMath, &n.value)),
        Node::Math(n) => Some((GraphicKind::BlockMath, &n.value)),
        Node::Code(n)
            if n.lang
                .as_deref()
                .is_some_and(|l| l.eq_ignore_ascii_case("mermaid")) =>
        {
            Some((GraphicKind::Mermaid, &n.value))
        }
        _ => None,
    };
    if let Some((kind, value)) = graphic
        && let Some(p) = node.position()
    {
        out.insert((p.start.offset, p.end.offset), (kind, value.clone()));
    }
    if let Some(children) = node.children() {
        for child in children {
            graphics(child, out);
        }
    }
}

pub fn fragments(
    index: &crate::index::Index,
    path: &Path,
    snapshot: Arc<Snapshot>,
    reading: &crate::rendering::ReadingDocument,
) -> Vec<Fragment> {
    fragments_cancellable(index, path, snapshot, reading, || false).unwrap()
}

// A footer needs preceding references for numbering, not the entire preceding
// body. Keeping only those references makes unrelated prose edits leave its
// Markdown and hidden-block positions unchanged, so the measured view survives.
fn footer_document(
    reading: &crate::rendering::ReadingDocument,
    hidden: &[Range<usize>],
) -> (crate::rendering::ReadingDocument, Vec<Range<usize>>) {
    fn refs(node: &Node, ranges: &mut Vec<Range<usize>>) {
        if let Node::FootnoteReference(n) = node
            && let Some(p) = &n.position
        {
            ranges.push(p.start.offset..p.end.offset);
        }
        if let Some(children) = node.children() {
            for child in children {
                refs(child, ranges);
            }
        }
    }
    let snapshot = Snapshot::new(&reading.markdown);
    let hidden: HashSet<_> = hidden.iter().collect();
    let mut ranges = vec![];
    let mut hidden_indices = vec![];
    for node in snapshot
        .ast
        .as_deref()
        .and_then(Node::children)
        .into_iter()
        .flatten()
    {
        let Some(p) = node.position() else {
            continue;
        };
        let range = p.start.offset..p.end.offset;
        if hidden.contains(&range) {
            let first = ranges.len();
            refs(node, &mut ranges);
            hidden_indices.extend(first..ranges.len());
        } else {
            ranges.push(range);
        }
    }
    let mut offset = 0;
    let mut projected_hidden = vec![];
    let mut hidden_indices = hidden_indices.into_iter().peekable();
    for (i, range) in ranges.iter().enumerate() {
        if i > 0 {
            offset += 2;
        }
        if hidden_indices.peek() == Some(&i) {
            hidden_indices.next();
            projected_hidden.push(offset..offset + range.len());
        }
        offset += range.len();
    }
    (reading.select_output(&ranges), projected_hidden)
}

/// Cancel between preparation stages and individual fragments. Never return a
/// partial projection; an individual parser/render call is not preempted.
pub fn fragments_cancellable(
    index: &crate::index::Index,
    path: &Path,
    snapshot: Arc<Snapshot>,
    reading: &crate::rendering::ReadingDocument,
    cancelled: impl Fn() -> bool,
) -> Option<Vec<Fragment>> {
    let _span = crate::performance::span(crate::performance::Stage::PreviewFragments);
    if cancelled() {
        return None;
    }
    let parsed = Arc::new(crate::index::parse_snapshot(&snapshot));
    let mut out = candidates_with_parsed(&snapshot, &parsed);
    let mut graphic_nodes = BTreeMap::new();
    let mut code_nodes = BTreeMap::new();
    if let Some(ast) = snapshot.ast.as_deref() {
        graphics(ast, &mut graphic_nodes);
        fn codes<'a>(
            node: &'a Node,
            out: &mut BTreeMap<(usize, usize), &'a markdown_parser::mdast::Code>,
        ) {
            if let Node::Code(code) = node
                && let Some(p) = &code.position
            {
                out.insert((p.start.offset, p.end.offset), code);
            }
            if let Some(children) = node.children() {
                for child in children {
                    codes(child, out);
                }
            }
        }
        codes(ast, &mut code_nodes);
    }
    if cancelled() {
        return None;
    }
    let numbers = reading.footnote_numbers();
    if cancelled() {
        return None;
    }
    let refs = parsed
        .footnote_references
        .iter()
        .map(|(r, _)| r.start - 2..r.end + 1)
        .chain(parsed.inline_footnotes.iter().map(|n| n.range.clone()));
    let mut labels = BTreeMap::new();
    for range in refs {
        if let Some(number) = numbers.get(&(path.to_path_buf(), range.start)) {
            labels.insert(range.start, *number);
            out.push(Candidate {
                source: range,
                block: false,
                role: Role::Reference,
            });
        }
    }
    if !numbers.is_empty() {
        let tail = snapshot
            .ast
            .as_deref()
            .and_then(Node::children)
            .and_then(|nodes| {
                nodes
                    .iter()
                    .rev()
                    .find(|n| !matches!(n, Node::FootnoteDefinition(_) | Node::Yaml(_)))
            })
            .and_then(Node::position);
        if let Some(tail) = tail {
            let source = tail.start.offset..tail.end.offset;
            out.retain(|c| !(c.source.start < source.end && source.start < c.source.end));
            let display = Snapshot::new(&reading.markdown);
            let mut roots: Vec<_> = display
                .ast
                .as_deref()
                .and_then(Node::children)
                .into_iter()
                .flatten()
                .filter(|n| !matches!(n, Node::FootnoteDefinition(_)))
                .filter_map(Node::position)
                .map(|p| p.start.offset..p.end.offset)
                .collect();
            roots.pop();
            out.push(Candidate {
                source,
                block: true,
                role: Role::Footer(roots),
            });
        }
        for (range, _) in &parsed.footnote_definitions {
            out.push(Candidate {
                source: range.clone(),
                block: true,
                role: Role::Hidden,
            });
        }
    }
    out.sort_by_key(|c| (c.source.start, std::cmp::Reverse(c.source.end)));
    let mut end = 0;
    out.retain(|c| {
        if c.source.start < end {
            false
        } else {
            end = c.source.end;
            true
        }
    });
    let mut prepared = None;
    let fragments = out
        .into_iter()
        .map(|mut candidate| {
            if cancelled() {
                return None;
            }
            let graphic = (candidate.role == Role::Content)
                .then(|| graphic_nodes.remove(&(candidate.source.start, candidate.source.end)))
                .flatten();
            if graphic.is_some() {
                return Some(Fragment {
                    document: crate::rendering::ReadingDocument::graphic_fragment(
                        path,
                        snapshot.source.clone(),
                        candidate.source.clone(),
                    ),
                    candidate,
                    numbers: BTreeMap::new(),
                    targets: vec![],
                    graphic,
                });
            }
            if candidate.role == Role::Content
                && let Some(code) =
                    code_nodes.remove(&(candidate.source.start, candidate.source.end))
            {
                return Some(Fragment {
                    document: crate::rendering::ReadingDocument::code_fragment(
                        path,
                        snapshot.source.clone(),
                        candidate.source.clone(),
                        code,
                    ),
                    candidate,
                    numbers: BTreeMap::new(),
                    targets: vec![],
                    graphic: None,
                });
            }
            let document = match candidate.role {
                Role::Footer(ref hidden) => {
                    let (document, hidden) = footer_document(reading, hidden);
                    candidate.role = Role::Footer(hidden);
                    document
                }
                Role::Reference | Role::Hidden => {
                    let mut document = reading.clone();
                    document.markdown = if candidate.role == Role::Reference {
                        format!("<sup>{}</sup>", labels[&candidate.source.start])
                    } else {
                        String::new()
                    };
                    document.tasks.clear();
                    document
                }
                Role::Content => crate::rendering::reading_prepared(
                    index,
                    path,
                    prepared
                        .get_or_insert_with(|| {
                            Arc::new(crate::rendering::Prepared::with_parsed(
                                path,
                                snapshot.clone(),
                                parsed.clone(),
                            ))
                        })
                        .clone(),
                    candidate.source.clone(),
                ),
            };
            let overrides = document.footnote_overrides(&numbers);
            let targets = if matches!(candidate.role, Role::Footer(_)) {
                document.footnote_definition_targets()
            } else {
                vec![]
            };
            Some(Fragment {
                candidate,
                document,
                numbers: overrides,
                targets,
                graphic: None,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    (!cancelled()).then_some(fragments)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn footer_projection_is_stable_and_preserves_action_origins() {
        let path = Path::new("note.md");
        let index = crate::index::Index::default();
        let body =
            "top\n\ntext[^n] and ^[中文]\n\n- [ ] tail\n\n[^n]: [link](other.md)\n\n    - [ ] task";
        let make = |source: &str| {
            let snapshot = Arc::new(Snapshot::new(source));
            let reading =
                crate::rendering::reading_snapshot(&index, path, snapshot.clone(), 0..source.len());
            fragments(&index, path, snapshot, &reading)
                .into_iter()
                .find(|f| matches!(f.candidate.role, Role::Footer(_)))
                .unwrap()
        };
        let before = make(body);
        let prefix = "新增😀\n";
        let new = format!("{prefix}{body}");
        let after = make(&new);
        assert_eq!(before.document.markdown, after.document.markdown);
        assert_eq!(before.candidate.role, after.candidate.role);
        assert_eq!(before.numbers, after.numbers);
        assert!(!after.document.markdown.contains("top"));
        assert!(after.document.source_matches(path, &new));
        assert_eq!(after.document.tasks.len(), 2);
        assert_eq!(
            after
                .document
                .tasks
                .iter()
                .map(|t| t.rendered_start)
                .collect::<Vec<_>>(),
            crate::index::parse(&after.document.markdown)
                .tasks
                .iter()
                .map(|t| t.start)
                .collect::<Vec<_>>()
        );
        for task in &after.document.tasks {
            assert_eq!(&new[task.marker.clone()], " ");
            assert_eq!(task.baseline.as_ref(), new);
            assert!(
                after
                    .document
                    .output_offset(path, task.marker.start)
                    .is_some()
            );
        }
        assert!(!after.targets.is_empty());
        for ((a, p, old), (b, q, new)) in before.targets.iter().zip(&after.targets) {
            assert_eq!((a, p), (b, q));
            assert_eq!(*new, old + prefix.len());
        }
    }

    #[test]
    fn code_fragments_preserve_literals_in_containers_and_indented_blocks() {
        for source in [
            "前文\n\n```rust\nlet 中文 = \"😀 [[note]] **bold**\";\n```\n\n后文",
            "前文\r\n\r\n> ```python\r\n> print('😀')\r\n> ```\r\n\r\n后文",
            "前文\n\n- item\n\n  ```text\n  ~~~~\n  ```\n\n后文",
            "前文\n\n```html\n<b>literal</b>\n[[note]]\n```\n\n后文",
            "前文\n\n```\n```\n\n后文",
            "前文\n\n```unknown\n未闭合😀",
            "前文\n\n```a&#32;b&#10;c\nliteral\n```",
        ] {
            let snapshot = Arc::new(Snapshot::new(source));
            fn code(node: &Node) -> Option<&markdown_parser::mdast::Code> {
                if let Node::Code(code) = node {
                    return Some(code);
                }
                node.children()?.iter().find_map(code)
            }
            let original = code(snapshot.ast.as_deref().unwrap()).unwrap().clone();
            let path = Path::new("note.md");
            let index = crate::index::Index::default();
            let reading =
                crate::rendering::reading_snapshot(&index, path, snapshot.clone(), 0..source.len());
            let fragments = fragments(&index, path, snapshot, &reading);
            assert_eq!(fragments.len(), 1, "{source}");
            let fragment = &fragments[0];
            let retained = content_document(
                &index,
                path,
                Arc::new(Snapshot::new(source)),
                fragment.candidate.source.clone(),
            );
            assert_eq!(retained.markdown, fragment.document.markdown);
            let parsed = Snapshot::new(&fragment.document.markdown);
            let rendered = code(parsed.ast.as_deref().unwrap()).unwrap();
            assert_eq!(rendered.value, original.value, "{source}");
            assert_eq!(rendered.lang, original.lang);
            assert!(fragment.document.references.is_empty());
            assert!(fragment.document.tasks.is_empty());
            assert!(fragment.document.source_matches(path, source));
            assert!(fragment.graphic.is_none());
            let p = original.position.unwrap();
            assert_eq!(fragment.candidate.source, p.start.offset..p.end.offset);
        }
        let source = "> [!note]\n> ```rust\n> fn main() {}\n> ```";
        assert_eq!(
            candidates(&Snapshot::new(source)).len(),
            1,
            "callout owns nested code"
        );
    }

    #[test]
    fn shared_preparation_matches_fresh_fragments_with_references_and_tasks() {
        let source = "# Title\n\n| A | B |\n| - | - |\n| ==hi== | [link][ref] |\n\n> [!note] Callout\n> - [ ] 中文😀 [[child]]\n\n| C | D |\n| - | - |\n| ![[child]] | $x$ |\n\n[ref]: child.md\n\nend[^n]\n\n[^n]: footnote";
        let path = Path::new("note.md");
        for body in ["# Child\n\n- [x] first", "# Child\n\n- [ ] second"] {
            let mut index = crate::index::Index::default();
            index.update("child.md".into(), body.into());
            let snapshot = Arc::new(Snapshot::new(source));
            let reading =
                crate::rendering::reading_snapshot(&index, path, snapshot.clone(), 0..source.len());
            let fragments = fragments(&index, path, snapshot.clone(), &reading);
            let content: Vec<_> = fragments
                .iter()
                .filter(|f| f.candidate.role == Role::Content)
                .collect();
            assert!(content.len() >= 3);
            for fragment in content {
                let fresh = crate::rendering::reading_snapshot(
                    &index,
                    path,
                    snapshot.clone(),
                    fragment.candidate.source.clone(),
                );
                assert_eq!(fragment.document.markdown, fresh.markdown);
                assert_eq!(
                    fragment
                        .document
                        .references
                        .iter()
                        .map(|r| (&r.from, &r.target, r.wiki))
                        .collect::<Vec<_>>(),
                    fresh
                        .references
                        .iter()
                        .map(|r| (&r.from, &r.target, r.wiki))
                        .collect::<Vec<_>>()
                );
                assert_eq!(
                    fragment
                        .document
                        .tasks
                        .iter()
                        .map(|t| (t.rendered_start, &t.path, &t.marker, &t.baseline))
                        .collect::<Vec<_>>(),
                    fresh
                        .tasks
                        .iter()
                        .map(|t| (t.rendered_start, &t.path, &t.marker, &t.baseline))
                        .collect::<Vec<_>>()
                );
                for (offset, _) in source.char_indices() {
                    assert_eq!(
                        fragment.document.output_offset(path, offset),
                        fresh.output_offset(path, offset)
                    );
                }
            }
        }
    }

    #[test]
    fn cancellation_never_returns_partial_fragments() {
        use std::cell::Cell;
        let source = "$a$ and $b$ and $c$\n\n| a | b |\n| - | - |\n| 中 | 😀 |";
        let path = Path::new("note.md");
        let index = crate::index::Index::default();
        let snapshot = Arc::new(Snapshot::new(source));
        let reading =
            crate::rendering::reading_snapshot(&index, path, snapshot.clone(), 0..source.len());
        let expected = fragments(&index, path, snapshot.clone(), &reading);
        assert_eq!(expected.len(), 4);
        for stop in 0..=7 {
            let calls = Cell::new(0);
            let result = fragments_cancellable(&index, path, snapshot.clone(), &reading, || {
                let call = calls.get();
                calls.set(call + 1);
                call >= stop
            });
            assert!(result.is_none(), "cancel checkpoint {stop}");
        }
        let result = fragments_cancellable(&index, path, snapshot, &reading, || false).unwrap();
        assert_eq!(
            result
                .iter()
                .map(|f| (&f.candidate, &f.document.markdown))
                .collect::<Vec<_>>(),
            expected
                .iter()
                .map(|f| (&f.candidate, &f.document.markdown))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn graphic_fragments_preserve_literal_content_and_source_mapping() {
        let source = format!(
            "{}\n\n> 引用 $z$\n\n> $$\n> a+b\n> $$\n\n```mermaid\nflowchart LR\nA[\"[[note]] ==text== [^n]\"] --> B\n```\n\n尾部[^n]\n\n[^n]: 正文",
            include_str!("../tests/fixtures/markdown/math.md")
        );
        let path = Path::new("folder/formulas.md");
        let index = crate::index::Index::default();
        let snapshot = Arc::new(Snapshot::new(&source));
        let reading =
            crate::rendering::reading_snapshot(&index, path, snapshot.clone(), 0..source.len());
        let fragments = fragments(&index, path, snapshot.clone(), &reading);
        let graphics: Vec<_> = fragments.iter().filter(|f| f.graphic.is_some()).collect();
        assert!(graphics.len() > 10);
        assert!(
            graphics
                .iter()
                .any(|f| { f.graphic.as_ref().unwrap().0 == GraphicKind::Mermaid })
        );
        for fragment in graphics {
            let range = fragment.candidate.source.clone();
            let original =
                crate::rendering::reading_snapshot(&index, path, snapshot.clone(), range.clone());
            assert_eq!(fragment.document.markdown, original.markdown);
            assert!(fragment.document.source_matches(path, &source));
            assert!(fragment.document.references.is_empty());
            assert!(fragment.document.tasks.is_empty());
            assert!(fragment.numbers.is_empty());
            for (offset, _) in source[range.clone()].char_indices() {
                assert_eq!(
                    fragment.document.output_offset(path, range.start + offset),
                    original.output_offset(path, range.start + offset),
                );
            }
        }
        assert!(
            fragments
                .iter()
                .any(|f| matches!(f.candidate.role, Role::Footer(_)))
        );
    }

    #[test]
    fn double_dollars_are_block_math_with_original_source_ranges() {
        let source = "中文 $$x^2$$ 后文 $y$\r\n\r\n$$\\frac{a}{b}$$\r\n\r\n> $$z$$\r\n\r\n- $$w$$\r\n\r\n$$\r\nu+v\r\n$$\r\n\r\n`$$code$$`\r\n\r\n```text\r\n$$code$$\r\n```\r\n\r\n\\$\\$escaped\\$\\$\r\n\r\n**$$bold$$**";
        let snapshot = Arc::new(Snapshot::new(source));
        let path = Path::new("note.md");
        let index = crate::index::Index::default();
        let reading =
            crate::rendering::reading_snapshot(&index, path, snapshot.clone(), 0..source.len());
        let fragments = fragments(&index, path, snapshot, &reading);
        let math: Vec<_> = fragments.iter().filter(|f| f.graphic.is_some()).collect();
        assert_eq!(math.len(), 7);
        for fragment in math {
            let raw = &source[fragment.candidate.source.clone()];
            let block = raw.starts_with("$$");
            assert_eq!(fragment.candidate.block, block, "{raw}");
            assert_eq!(
                fragment.graphic.as_ref().unwrap().0,
                if block {
                    GraphicKind::BlockMath
                } else {
                    GraphicKind::InlineMath
                }
            );
            assert!(fragment.document.source_matches(path, source));
        }
    }

    #[test]
    fn nested_graphics_stay_owned_by_their_outer_fragment() {
        let source = "$x$\n\n> [!note]\n> $y$\n\n| A |\n| --- |\n| $z$ |\n\n尾部";
        let path = Path::new("note.md");
        let index = crate::index::Index::default();
        let snapshot = Arc::new(Snapshot::new(source));
        let reading =
            crate::rendering::reading_snapshot(&index, path, snapshot.clone(), 0..source.len());
        let fragments = fragments(&index, path, snapshot, &reading);
        assert_eq!(fragments.len(), 3);
        assert_eq!(
            fragments[0].graphic,
            Some((GraphicKind::InlineMath, "x".into()))
        );
        assert!(fragments[1..].iter().all(|f| f.graphic.is_none()));
        assert!(fragments[1].document.markdown.contains("$y$"));
        assert!(fragments[2].document.markdown.contains("$z$"));
    }

    #[test]
    fn reference_images_render_in_isolated_fragments_and_keep_origin_and_title() {
        let source = "中文 ![替代😀][PIC]\r\n\r\n![pic][]\r\n\r\n![pic]\r\n\r\n`![pic]`\r\n\r\n[pic]: assets/image.svg \"图片标题\"\r\n[pic]: ignored.svg\r\n";
        let path = Path::new("folder/note.md");
        let index = crate::index::Index::default();
        let snapshot = Arc::new(Snapshot::new(source));
        let reading =
            crate::rendering::reading_snapshot(&index, path, snapshot.clone(), 0..source.len());
        let fragments = fragments(&index, path, snapshot, &reading);
        assert_eq!(fragments.len(), 3);
        for fragment in fragments {
            assert!(!fragment.candidate.block);
            assert_eq!(fragment.document.references.len(), 1);
            assert_eq!(fragment.document.references[0].target, "assets/image.svg");
            assert_eq!(fragment.document.references[0].from, path);
            assert!(fragment.document.markdown.contains("\"图片标题\""));
            assert_eq!(
                fragment
                    .document
                    .output_offset(path, fragment.candidate.source.start),
                Some(0)
            );
            let parsed = Snapshot::new(&fragment.document.markdown);
            assert!(matches!(
                parsed.ast.as_deref().unwrap().children().unwrap()[0]
                    .children()
                    .unwrap()[0],
                Node::Image(_)
            ));
            assert!(fragment.document.source_matches(path, source));
        }
        assert!(reading.markdown.contains("`![pic]`"));
    }

    #[test]
    fn footnote_fragments_number_refs_and_place_all_definitions_in_one_footer() {
        let source = "# top\n\nA^[短] B[^named] C^[中文 **粗体**]\n\n尾部\n\n[^named]: 命名定义";
        let path = Path::new("note.md");
        let snapshot = Arc::new(Snapshot::new(source));
        let reading = crate::rendering::reading_snapshot(
            &crate::index::Index::default(),
            path,
            snapshot.clone(),
            0..source.len(),
        );
        let numbers = reading.footnote_numbers();
        assert_eq!(
            numbers[&(path.to_path_buf(), source.find("^[短]").unwrap())],
            1
        );
        assert_eq!(
            numbers[&(path.to_path_buf(), source.find("[^named]").unwrap())],
            2
        );
        assert_eq!(
            numbers[&(path.to_path_buf(), source.find("^[中文").unwrap())],
            3
        );
        let fragments = fragments(&crate::index::Index::default(), path, snapshot, &reading);
        assert_eq!(
            fragments
                .iter()
                .filter(|f| f.candidate.role == Role::Reference)
                .count(),
            3
        );
        assert_eq!(
            fragments
                .iter()
                .filter(|f| matches!(f.candidate.role, Role::Footer(_)))
                .count(),
            1
        );
        assert_eq!(
            fragments
                .iter()
                .filter(|f| f.candidate.role == Role::Hidden)
                .count(),
            1
        );
    }
    #[test]
    fn preview_candidates_keep_source_ranges_and_choose_outer_callouts() {
        let source = "text $x^2$\n\n> [!note] title\n> ![inner](x.png)\n> $y$\n\n| a |\n| --- |\n| b |\n\n![[other]]\n\n`![code](x)`";
        let out = candidates(&Snapshot::new(source));
        assert_eq!(out.len(), 4, "{out:?}");
        assert_eq!(&source[out[0].source.clone()], "$x^2$");
        assert!(source[out[1].source.clone()].starts_with("> [!note]"));
        assert!(out[1].block);
        assert_eq!(&source[out[3].source.clone()], "![[other]]");
        assert!(
            out.windows(2)
                .all(|pair| pair[0].source.end <= pair[1].source.start)
        );
    }

    #[test]
    fn html_examples_in_attributes_and_comments_do_not_create_widgets() {
        for source in [
            r#"<user-context example="<b>literal</b>">"#,
            "<user-context example='<br>'>",
            "<user-context><!-- <b>example</b> --></user-context>",
        ] {
            assert!(!presented_html(source), "{source}");
            assert!(candidates(&Snapshot::new(source)).is_empty(), "{source}");
        }
        assert!(presented_html(r#"<user-context example="<b>"><br>"#));
        assert!(presented_html("<user-context><!-- example --><b>real</b>"));
    }

    #[test]
    fn unrecognized_html_stays_source_while_known_tags_remain_widgets() {
        let prose = "硬契约在启动 prompt 的 <user-context> 中，agents[i].durable_context";
        let unknown = candidates(&Snapshot::new(prose));
        assert!(
            unknown.is_empty(),
            "custom elements must not become live widgets: {unknown:?}"
        );
        assert!(!presented_html("<user-context>"));
        assert!(!presented_html("</user-context>"));
        assert!(!presented_html("<!-- note -->"));
        assert!(presented_html("<b>x</b>"));
        assert!(presented_html("<user-context> <br>"));

        let mixed = format!("前文\n\n{prose} <b>强调</b>\n\n后文");
        let mixed_candidates = candidates(&Snapshot::new(&mixed));
        assert!(
            mixed_candidates
                .iter()
                .any(|c| mixed[c.source.clone()].contains("<user-context>") && c.block),
            "a known tag still owns the paragraph"
        );

        let block = "<user-context>\n硬契约\n</user-context>\n\n后文";
        assert!(
            candidates(&Snapshot::new(block))
                .iter()
                .all(|c| !block[c.source.clone()].contains("user-context")),
            "an unrecognized HTML block stays source"
        );
        let known_block = "<details>\n<summary>标题</summary>\n正文\n</details>";
        assert!(
            candidates(&Snapshot::new(known_block))
                .iter()
                .any(|c| known_block[c.source.clone()].contains("<details>"))
        );
    }
}
