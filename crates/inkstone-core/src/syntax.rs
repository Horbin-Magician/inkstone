//! One source-coordinate parse shared by indexing and live presentation.
use crate::changed_range;
mod incremental;
use markdown_parser::{ParseOptions, mdast::Node};
use std::sync::Arc;

pub fn options() -> ParseOptions {
    let mut options = ParseOptions::gfm();
    options.constructs.frontmatter = true;
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    // CommonMark treats a blank line followed by four spaces or a tab as an
    // unlabelled code block. Pasted notes indent ordinary lists and formulas
    // that way; fenced blocks remain the code syntax.
    options.constructs.code_indented = false;
    options
}

/// Promote double-dollar text math to display math without changing source offsets.
/// The Markdown parser otherwise treats same-line `$$...$$` as inline math.
pub fn normalize_display_math(node: &mut Node, source: &str) {
    use markdown_parser::mdast::Math;
    if let Node::InlineMath(math) = node
        && math.position.as_ref().is_some_and(|p| {
            source
                .get(p.start.offset..p.end.offset)
                .is_some_and(|raw| raw.starts_with("$$") && raw.ends_with("$$"))
        })
    {
        *node = Node::Math(Math {
            value: math.value.clone(),
            position: math.position.clone(),
            meta: None,
        });
        return;
    }
    let Some(children) = node.children_mut() else {
        return;
    };
    for child in children.iter_mut() {
        normalize_display_math(child, source);
    }
    let mut index = 0;
    while index < children.len() {
        let wrapper = &children[index];
        if !matches!(
            wrapper,
            Node::Paragraph(_)
                | Node::Heading(_)
                | Node::Emphasis(_)
                | Node::Strong(_)
                | Node::Delete(_)
                | Node::Link(_)
                | Node::LinkReference(_)
        ) {
            index += 1;
            continue;
        }
        let parts = wrapper.children().unwrap();
        if !parts.iter().any(|n| matches!(n, Node::Math(_))) {
            index += 1;
            continue;
        }
        let mut replacement = Vec::new();
        let mut inline = Vec::new();
        fn flush(inline: &mut Vec<Node>, out: &mut Vec<Node>, wrapper: &Node) {
            if inline.is_empty() {
                return;
            }
            let position = inline
                .first()
                .and_then(Node::position)
                .zip(inline.last().and_then(Node::position))
                .map(|(first, last)| markdown_parser::unist::Position {
                    start: first.start.clone(),
                    end: last.end.clone(),
                });
            let mut part = wrapper.clone();
            *part.children_mut().unwrap() = std::mem::take(inline);
            if let (Some(target), Some(position)) = (part.position_mut(), position) {
                *target = position;
            }
            out.push(part);
        }
        for child in parts {
            if matches!(child, Node::Math(_)) {
                flush(&mut inline, &mut replacement, wrapper);
                replacement.push(child.clone());
            } else {
                inline.push(child.clone());
            }
        }
        flush(&mut inline, &mut replacement, wrapper);
        let count = replacement.len();
        children.splice(index..=index, replacement);
        index += count;
    }
}

pub fn valid_inline_math(source: &str, range: &std::ops::Range<usize>) -> bool {
    let Some(raw) = source.get(range.clone()) else {
        return false;
    };
    !raw.starts_with("$$")
        && raw.starts_with('$')
        && raw.ends_with('$')
        && raw.len() > 2
        && raw[1..].chars().next().is_some_and(|c| !c.is_whitespace())
        && raw[..raw.len() - 1]
            .chars()
            .next_back()
            .is_some_and(|c| !c.is_whitespace())
        && !source[range.end..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit())
}

pub fn parse_raw(source: &str) -> Option<Node> {
    fn definitions(node: &Node, source: &str, out: &mut String) {
        if matches!(node, Node::Definition(_) | Node::FootnoteDefinition(_))
            && let Some(p) = node.position()
        {
            out.push_str(&source[p.start.offset..p.end.offset]);
            out.push_str("\n\n");
            return;
        }
        if let Some(children) = node.children() {
            for n in children {
                definitions(n, source, out);
            }
        }
    }
    fn shift(node: &mut Node, origin: &markdown_parser::unist::Point) {
        if let Some(p) = node.position_mut() {
            for point in [&mut p.start, &mut p.end] {
                if point.line == 1 {
                    point.column += origin.column - 1;
                }
                point.line += origin.line - 1;
                point.offset += origin.offset;
            }
        }
        if let Some(children) = node.children_mut() {
            for n in children {
                shift(n, origin);
            }
        }
    }
    fn normalize(node: &mut Node, source: &str, defs: &str) {
        let Some(children) = node.children_mut() else {
            return;
        };
        let mut i = 0;
        while i < children.len() {
            let position = if matches!(&children[i], Node::InlineMath(_)) {
                children[i]
                    .position()
                    .cloned()
                    .filter(|p| !valid_inline_math(source, &(p.start.offset..p.end.offset)))
            } else {
                None
            };
            if let Some(p) = position {
                let mut prose = options();
                prose.constructs.math_text = false;
                prose.constructs.math_flow = false;
                let raw = &source[p.start.offset..p.end.offset];
                if let Ok(Node::Root(root)) =
                    markdown_parser::to_mdast(&format!("{raw}\n\n{defs}"), &prose)
                    && let Some(Node::Paragraph(paragraph)) = root.children.first()
                {
                    let mut replacement = paragraph.children.clone();
                    for n in &mut replacement {
                        shift(n, &p.start);
                    }
                    let len = replacement.len();
                    children.splice(i..=i, replacement);
                    i += len;
                    continue;
                }
            }
            normalize(&mut children[i], source, defs);
            i += 1;
        }
    }
    let mut ast = markdown_parser::to_mdast(source, &options()).ok()?;
    if !source.contains('$') {
        return Some(ast);
    }
    let mut defs = String::new();
    definitions(&ast, source, &mut defs);
    normalize_display_math(&mut ast, source);
    normalize(&mut ast, source, &defs);
    Some(ast)
}

#[derive(Clone)]
pub struct Snapshot {
    pub source: Arc<str>,
    pub structural: Arc<str>,
    pub comments: Vec<crate::comments::Comment>,
    pub ast: Option<Arc<Node>>,
    pub inline_footnotes: Vec<InlineFootnote>,
    wiki_links: std::sync::OnceLock<Vec<crate::wiki_links::Link>>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InlineFootnote {
    pub range: std::ops::Range<usize>,
    pub content: std::ops::Range<usize>,
}

fn inline_footnotes(source: &str, ast: Option<&Node>) -> Vec<InlineFootnote> {
    if !source.contains("^[") {
        return Vec::new();
    }
    fn excluded(node: &Node, out: &mut Vec<std::ops::Range<usize>>) {
        if matches!(
            node,
            Node::Code(_)
                | Node::InlineCode(_)
                | Node::Yaml(_)
                | Node::Html(_)
                | Node::Math(_)
                | Node::InlineMath(_)
                | Node::Definition(_)
                | Node::Link(_)
                | Node::Image(_)
        ) {
            if let Some(p) = node.position() {
                out.push(p.start.offset..p.end.offset);
            }
            return;
        }
        if let Some(children) = node.children() {
            for n in children {
                excluded(n, out);
            }
        }
    }
    let mut blocked = vec![];
    if let Some(ast) = ast {
        excluded(ast, &mut blocked);
    }
    blocked.sort_by_key(|r| r.start);
    let mut candidates = Vec::new();
    let mut tokens = Vec::new();
    let mut blocked_index = 0;
    let mut cursor = 0;
    while cursor < source.len() {
        while blocked.get(blocked_index).is_some_and(|r| r.end <= cursor) {
            blocked_index += 1;
        }
        if let Some(range) = blocked.get(blocked_index).filter(|r| r.contains(&cursor)) {
            cursor = range.end;
            continue;
        }
        let ch = source[cursor..].chars().next().unwrap();
        if ch == '\\' {
            cursor += 1;
            if let Some(next) = source[cursor..].chars().next() {
                cursor += next.len_utf8();
            }
            continue;
        }
        if source[cursor..].starts_with("^[") {
            candidates.push(cursor);
        }
        if matches!(ch, '[' | ']')
            || (ch == '\n'
                && source[cursor + 1..]
                    .trim_start_matches('\r')
                    .starts_with('\n'))
        {
            tokens.push((cursor, ch));
        }
        cursor += ch.len_utf8();
    }
    // For each suffix, remember its first unmatched closing bracket. Each
    // footnote starts with a virtual opener, even when its '[' lies in an
    // excluded Markdown node. This also recovers nested notes after an
    // unmatched outer opener without scanning the suffix again.
    let mut closes = Vec::new();
    let mut closing_at = vec![None; tokens.len() + 1];
    for (index, &(offset, token)) in tokens.iter().enumerate().rev() {
        match token {
            ']' => closes.push(offset),
            '[' => {
                closes.pop();
            }
            _ => closes.clear(),
        }
        closing_at[index] = closes.last().copied();
    }
    let mut notes = Vec::new();
    let mut previous_end = 0;
    for start in candidates {
        if start < previous_end {
            continue;
        }
        let content = start + 2;
        let index = tokens.partition_point(|(offset, _)| *offset < content);
        if let Some(end) = closing_at[index] {
            previous_end = end + 1;
            if end > content {
                notes.push(InlineFootnote {
                    range: start..end + 1,
                    content: content..end,
                });
            }
        }
    }
    notes
}

impl Snapshot {
    /// Source styling and metadata use the same prose boundaries for a revision.
    pub(crate) fn wiki_links(&self) -> &[crate::wiki_links::Link] {
        self.wiki_links.get_or_init(|| {
            self.ast.as_deref().map_or_else(Vec::new, |root| {
                crate::wiki_links::scan(&self.structural, root)
            })
        })
    }

    /// Reuse the tree for a plain, single-line paragraph edit. Markdown syntax,
    /// escaped text, comments and reference-like input always use the parser.
    /// This keeps synchronous live styles exact without reparsing long prose.
    #[cfg(test)]
    fn update_plain_paragraph(&self, source: &str) -> Option<Self> {
        if !self.comments.is_empty() || !self.inline_footnotes.is_empty() {
            return None;
        }
        self.update_plain_paragraph_with_change(
            source,
            changed_range::ChangedRange::between(&self.source, source),
        )
    }

    fn update_plain_paragraph_with_change(
        &self,
        source: &str,
        change: changed_range::ChangedRange,
    ) -> Option<Self> {
        let before = self.source.as_ref();
        let changed_range::ChangedRange {
            start,
            old_end,
            new_end,
        } = change;
        if start == before.len() && start == source.len() {
            return Some(self.clone());
        }
        let Node::Root(root) = self.ast.as_deref()? else {
            return None;
        };
        let (index, paragraph, text) = root.children.iter().enumerate().find_map(|(i, node)| {
            let Node::Paragraph(p) = node else {
                return None;
            };
            let [Node::Text(t)] = p.children.as_slice() else {
                return None;
            };
            let pos = p.position.as_ref()?;
            (pos.start.line == pos.end.line
                && pos.start.offset < start
                && old_end <= pos.end.offset
                && t.position.as_ref() == Some(pos)
                && before.get(pos.start.offset..pos.end.offset) == Some(t.value.as_str()))
            .then_some((i, p, t))
        })?;
        let position = paragraph.position.as_ref()?;
        let delta = new_end as isize - old_end as isize;
        let end = position.end.offset.checked_add_signed(delta)?;
        let value = source.get(position.start.offset..end)?;
        // These characters cannot introduce inline markup. GFM's bare www.
        // autolinks are the sole punctuation-based construct left in this set.
        if value.is_empty()
            || value.ends_with([' ', '\t'])
            || (value.contains(['w', 'W'])
                && value
                    .as_bytes()
                    .windows(4)
                    .any(|w| w.eq_ignore_ascii_case(b"www.")))
            || !value.chars().all(|c| {
                c.is_alphanumeric()
                    || matches!(
                        c,
                        ' ' | '\t' | '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"'
                    )
                    || (!c.is_ascii() && !c.is_whitespace() && !c.is_control())
            })
        {
            return None;
        }
        // Changing a line prefix could turn prose into a list or heading.
        let first = value.chars().next()?;
        if !(first.is_alphabetic() || matches!(first, '\t' | '"' | '\'')) {
            return None;
        }
        // markdown-rs columns count UTF-8 bytes, except tabs, which advance to
        // the next four-column stop. Recompute the edited line instead of
        // assuming every inserted byte moves the column by one.
        fn shift(node: &mut Node, at: usize, bytes: isize) {
            if let Some(p) = node.position_mut() {
                for point in [&mut p.start, &mut p.end] {
                    if point.offset >= at {
                        point.offset = point.offset.checked_add_signed(bytes).unwrap();
                    }
                }
            }
            if let Some(children) = node.children_mut() {
                for child in children {
                    shift(child, at, bytes);
                }
            }
        }
        fn column_at(source: &str, offset: usize) -> usize {
            let line_start = source[..offset].rfind(['\r', '\n']).map_or(0, |i| i + 1);
            let mut column = 1usize;
            for ch in source[line_start..offset].chars() {
                if ch == '\t' {
                    column += 4 - ((column - 1) % 4);
                } else {
                    column += ch.len_utf8();
                }
            }
            column
        }
        fn recolumn(node: &mut Node, source: &str, line: usize) {
            if let Some(p) = node.position_mut() {
                for point in [&mut p.start, &mut p.end] {
                    if point.line == line {
                        point.column = column_at(source, point.offset);
                    }
                }
            }
            if let Some(children) = node.children_mut() {
                for child in children {
                    recolumn(child, source, line);
                }
            }
        }
        let line = position.end.line;
        let mut ast = self.ast.as_deref()?.clone();
        shift(&mut ast, old_end, delta);
        recolumn(&mut ast, source, line);
        let Node::Paragraph(p) = &mut ast.children_mut()?[index] else {
            return None;
        };
        let Node::Text(t) = &mut p.children[0] else {
            return None;
        };
        debug_assert_eq!(
            text.value,
            before[position.start.offset..position.end.offset]
        );
        t.value = value.into();
        let source: Arc<str> = source.into();
        Some(Self {
            structural: source.clone(),
            source,
            ast: Some(Arc::new(ast)),
            comments: vec![],
            inline_footnotes: vec![],
            wiki_links: Default::default(),
        })
    }

    pub fn new(source: &str) -> Self {
        let _span = crate::performance::span(crate::performance::Stage::SyntaxFull);
        let comments = crate::comments::ranges(source);
        let structural: Arc<str> = crate::comments::masked(source, &comments).as_ref().into();
        let ast = parse_raw(&structural).map(Arc::new);
        let inline_footnotes = inline_footnotes(&structural, ast.as_deref());
        Self {
            source: if comments.is_empty() {
                structural.clone()
            } else {
                source.into()
            },
            structural,
            comments,
            ast,
            inline_footnotes,
            wiki_links: Default::default(),
        }
    }
}

/// Attribute destinations in real HTML nodes. A small attribute lexer avoids
/// treating quoted titles, comments, or script strings as links.
pub fn html_destinations(ast: &Node, source: &str) -> Vec<(std::ops::Range<usize>, String)> {
    fn attributes(raw: &str, base: usize, out: &mut Vec<(std::ops::Range<usize>, String)>) {
        let lower = raw.to_ascii_lowercase();
        let bytes = raw.as_bytes();
        let mut cursor = 0;
        while let Some(relative) = raw[cursor..].find('<') {
            let open = cursor + relative;
            if raw[open..].starts_with("<!--") {
                cursor = raw[open..]
                    .find("-->")
                    .map_or(raw.len(), |end| open + end + 3);
                continue;
            }
            let mut i = open + 1;
            if bytes.get(i) == Some(&b'/') {
                i += 1;
            }
            let name_start = i;
            while bytes.get(i).is_some_and(u8::is_ascii_alphanumeric) {
                i += 1;
            }
            let tag = &lower[name_start..i];
            if matches!(tag, "script" | "style") {
                cursor = lower[i..]
                    .find(&format!("</{tag}"))
                    .map_or(raw.len(), |n| i + n + 2 + tag.len());
                continue;
            }
            while i < bytes.len() && bytes[i] != b'>' {
                while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
                    i += 1;
                }
                let start = i;
                while bytes
                    .get(i)
                    .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'))
                {
                    i += 1;
                }
                if start == i {
                    i += 1;
                    continue;
                }
                let attr = &lower[start..i];
                while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
                    i += 1;
                }
                if bytes.get(i) != Some(&b'=') {
                    continue;
                }
                i += 1;
                while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
                    i += 1;
                }
                let quote = bytes.get(i).copied().filter(|b| matches!(b, b'\'' | b'"'));
                if quote.is_some() {
                    i += 1;
                }
                let value_start = i;
                while bytes.get(i).is_some_and(|b| {
                    if let Some(q) = quote {
                        *b != q
                    } else {
                        !b.is_ascii_whitespace() && *b != b'>'
                    }
                }) {
                    i += 1;
                }
                if value_start < i
                    && ((tag == "a" && attr == "href") || (tag == "img" && attr == "src"))
                {
                    let value = &raw[value_start..i];
                    let parsed =
                        markdown_parser::to_mdast(&format!("[x](<{value}>)"), &options()).ok();
                    let decoded = parsed
                        .as_ref()
                        .and_then(Node::children)
                        .and_then(|n| n.first())
                        .and_then(Node::children)
                        .and_then(|n| n.first())
                        .and_then(|n| {
                            if let Node::Link(link) = n {
                                Some(link.url.clone())
                            } else {
                                None
                            }
                        })
                        .unwrap_or_else(|| value.into());
                    out.push((base + value_start..base + i, decoded));
                }
                if quote.is_some() && i < bytes.len() {
                    i += 1;
                }
            }
            cursor = (i + 1).min(raw.len());
        }
    }
    fn walk(node: &Node, source: &str, out: &mut Vec<(std::ops::Range<usize>, String)>) {
        if let Node::Html(html) = node
            && let Some(p) = &html.position
        {
            attributes(&source[p.start.offset..p.end.offset], p.start.offset, out);
        }
        if let Some(children) = node.children() {
            for child in children {
                walk(child, source, out);
            }
        }
    }
    let mut out = vec![];
    walk(ast, source, &mut out);
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn plain_paragraph_updates_match_full_parser_positions_and_content() {
        use super::Snapshot;
        for newline in ["\n", "\r\n", "\r"] {
            for paragraph in ["中文 English 😀 paragraph. x", "Alpha 中文 e\u{301} end"] {
                let source = format!(
                    "# Before{newline}{newline}{paragraph}{newline}{newline}# After{newline}\n**bold** [link](note.md)"
                );
                let snapshot = Snapshot::new(&source);
                let origin = source.find(paragraph).unwrap();
                for (at, ch) in paragraph.char_indices().skip(1) {
                    for replacement in ["", "中", "xyz", "👩‍💻", " e\u{301} "] {
                        let mut after = source.clone();
                        after.replace_range(origin + at..origin + at + ch.len_utf8(), replacement);
                        if let Some(updated) = snapshot.update_plain_paragraph(&after) {
                            let full = Snapshot::new(&after);
                            assert_eq!(updated.ast, full.ast, "{after:?}");
                            assert_eq!(
                                crate::markdown::spans_snapshot(&updated),
                                crate::markdown::spans_snapshot(&full)
                            );
                            assert_eq!(updated.structural, full.structural);
                        }
                    }
                }
                let after = source.replacen("English", "English中文😀", 1);
                assert!(snapshot.update_plain_paragraph(&after).is_some());
            }
        }
        let source = "# Heading\n\n中文 paragraph. x";
        let mut snapshot = Snapshot::new(source);
        let mut text = source.to_string();
        for suffix in ["y", "中", "😀", "a", " e\u{301}", "!", "?", ";", ":"] {
            text.push_str(suffix);
            snapshot = snapshot.update_plain_paragraph(&text).unwrap();
            assert_eq!(snapshot.ast, Snapshot::new(&text).ast);
        }
        let quoted = "\"Hello,\" she said.";
        let edited = quoted.replacen("Hello", "Hello\tthere", 1);
        let fast = Snapshot::new(quoted).update_plain_paragraph(&edited);
        assert!(fast.is_some(), "{edited}");
        assert_eq!(fast.unwrap().ast, Snapshot::new(&edited).ast);
    }

    #[test]
    fn plain_paragraph_fast_path_rejects_structural_changes() {
        use super::Snapshot;
        for (before, after) in [
            ("Text end", "Text **end**"),
            ("Text end", "Text [[end]]"),
            ("Text end", "Text #end"),
            ("Text end", "Text www.example.com"),
            ("Text end", "Text WWW.example.com"),
            ("Text end", "Text\nend"),
            ("Text end", "Text end "),
            ("Text end", "1. Text end"),
            ("Text end", "- Text end"),
            ("Text end", "> Text end"),
            ("Text end", "# Text end"),
            ("Text end", "Text [end"),
            ("Text end", "Text `end"),
            ("Text end", "Text *end"),
            ("Text &amp; end", "Text &amp; ending"),
            ("Text %%comment%% end", "Text %%comment%% ending"),
            ("Text ^[note] end", "Text ^[note] ending"),
            ("> Text end", "> Text ending"),
            ("# Text end", "# Text ending"),
        ] {
            assert!(
                Snapshot::new(before)
                    .update_plain_paragraph(after)
                    .is_none(),
                "{after}"
            );
        }
    }

    use super::*;
    #[test]
    fn inline_footnotes_recover_nested_openers_and_keep_excluded_boundaries() {
        for (source, expected) in [
            ("^[outer ^[inner] tail]", vec!["outer ^[inner] tail"]),
            ("^[unclosed ^[inner]", vec!["inner"]),
            ("^[no\n\n^[yes]", vec!["yes"]),
            (r"\^[skip] \\^[keep]", vec!["keep"]),
            ("^[link](note.md) tail]", vec!["link](note.md) tail"]),
            ("^[] ^[中文😀] `^[code]`", vec!["中文😀"]),
        ] {
            let snapshot = Snapshot::new(source);
            assert_eq!(
                snapshot
                    .inline_footnotes
                    .iter()
                    .map(|note| &source[note.content.clone()])
                    .collect::<Vec<_>>(),
                expected,
                "{source:?}",
            );
        }
        let source = format!("{}^[有效]", "^[未闭合 ".repeat(4000));
        let notes = inline_footnotes(&source, None);
        assert_eq!(notes.len(), 1);
        assert_eq!(&source[notes[0].content.clone()], "有效");
    }

    #[test]
    #[ignore = "manual same-host inline-footnote scanner timing"]
    fn inline_footnote_scan_scaling() {
        for count in [1000, 2000, 4000] {
            let source = "^[未闭合 ".repeat(count);
            let start = std::time::Instant::now();
            for _ in 0..3 {
                assert!(inline_footnotes(std::hint::black_box(&source), None).is_empty());
            }
            eprintln!(
                "unclosed={count} bytes={} three_scans={:?}",
                source.len(),
                start.elapsed()
            );
        }
    }

    #[test]
    fn currency_remains_prose_with_real_links_comments_and_footnotes() {
        let source = "spent $5 [link][r] %%hide%% and $10; formula $x^2$ and [^n]\n\n[r]: target.md\n[^n]: body";
        let snapshot = Snapshot::new(source);
        let parsed = crate::index::parse_snapshot(&snapshot);
        assert_eq!(parsed.standard_links[0].0, "target.md");
        assert_eq!(parsed.comments.len(), 1);
        assert_eq!(parsed.footnote_references.len(), 1);
        let candidates = crate::preview::candidates(&snapshot);
        assert_eq!(candidates.len(), 1);
        assert_eq!(&source[candidates[0].source.clone()], "$x^2$");
    }
    #[test]
    fn inline_footnotes_keep_unicode_ranges_and_skip_escaped_code_and_math() {
        let source = r"正文^[短 **强调** [链接](note.md) \] 正文] `^[代码]` $\text{^[公式]}$ \^[转义] %%^[注释]%% ^[第二条]";
        let snapshot = Snapshot::new(source);
        assert_eq!(snapshot.inline_footnotes.len(), 2);
        let first = &snapshot.inline_footnotes[0];
        assert_eq!(
            &source[first.content.clone()],
            r"短 **强调** [链接](note.md) \] 正文"
        );
        assert_eq!(
            &source[first.range.clone()],
            r"^[短 **强调** [链接](note.md) \] 正文]"
        );
        assert_eq!(
            &source[snapshot.inline_footnotes[1].content.clone()],
            "第二条"
        );
        assert!(
            Snapshot::new("^[未闭合\n\n后续]")
                .inline_footnotes
                .is_empty()
        );
    }
    #[test]
    fn math_and_code_do_not_leak_note_structure_or_comment_markers() {
        let source = "# 真标题\r\n$\\text{[[伪链接]] #伪标签 %%公式%% ==文字==}$\r\n$$\r\n# 伪标题\r\n- [ ] 伪任务\r\n[[伪链接]]\r\n$$\r\n```mermaid\r\nA[\"[[伪链接]]\"]\r\n```\r\n[[真实]] %%注释%%";
        let snapshot = Snapshot::new(source);
        assert_eq!(snapshot.structural.len(), source.len());
        assert_eq!(snapshot.comments.len(), 1);
        let parsed = crate::index::parse_snapshot(&snapshot);
        assert_eq!(parsed.headings.len(), 1);
        assert_eq!(parsed.links.len(), 1);
        assert_eq!(parsed.links[0].target, "真实");
        assert!(parsed.tasks.is_empty());
        let styles = crate::markdown::spans_snapshot(&snapshot);
        assert!(
            !styles
                .iter()
                .any(|s| s.kind == crate::markdown::Kind::Highlight)
        );
    }
    #[test]
    fn indented_formula_lists_stay_prose_instead_of_unlabelled_code() {
        fn has_code(node: &Node) -> bool {
            matches!(node, Node::Code(_))
                || node
                    .children()
                    .is_some_and(|children| children.iter().any(has_code))
        }
        let body = "2. **推广**：又设 $a(y)$ ，$b(y)$ 都在 $[c, d]$ 上可导，满足 $a(y), b(y) \\in[a, b](y \\in\n[c, d])$。则函数：$F(y)=\\int_{a(y)}^{b(y)} f(x, y) d x$ 在 $[c, d]$ 上可导，且成立:";
        for source in [
            format!("前文\n\n    {body}\n\n$$x$$\n"),
            format!("前文\n\n\t{body}\n"),
            format!("> 引用\n\n    {body}\n"),
        ] {
            let snapshot = Snapshot::new(&source);
            let ast = snapshot.ast.as_deref().unwrap();
            assert!(!has_code(ast), "{source}");
            let candidates = crate::preview::candidates(&snapshot);
            assert!(
                candidates.iter().any(|candidate| {
                    !candidate.block && source[candidate.source.clone()].contains("a(y)")
                }),
                "{candidates:?}"
            );
            let styles = crate::markdown::spans_snapshot(&snapshot);
            assert!(
                styles
                    .iter()
                    .any(|span| span.kind == crate::markdown::Kind::Strong),
                "{source}"
            );
            fn has_list(node: &Node) -> bool {
                matches!(node, Node::List(_))
                    || node
                        .children()
                        .is_some_and(|children| children.iter().any(has_list))
            }
            assert!(has_list(ast), "{source}");
        }
        let fenced = Snapshot::new("前文\n\n    ```text\n    literal\n    ```\n");
        assert!(has_code(fenced.ast.as_deref().unwrap()));
    }
}
