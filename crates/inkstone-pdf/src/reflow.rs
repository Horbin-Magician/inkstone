//! Rejoin a sentence only if the source contains the same consecutive body lines.
use pdfium_render::prelude::*;
use std::collections::{HashMap, HashSet};

type Boundary = (String, String);

fn letters(text: &str) -> impl DoubleEndedIterator<Item = char> + '_ {
    text.chars().filter(|c| c.is_alphanumeric())
}

fn boundary(left: &str, right: &str) -> Option<Boundary> {
    let tail: String = letters(left).rev().take(16).collect();
    let head: String = letters(right).take(16).collect();
    (tail.chars().count() == 16 && head.chars().count() == 16).then_some((tail, head))
}

struct SourceLine {
    text: String,
    x: f32,
    size: i32,
}

fn body_lines(page: &PdfPage) -> Option<Vec<SourceLine>> {
    let text = page.text().ok()?;
    let height = page.height().value;
    let mut lines = Vec::new();
    let mut current: Option<SourceLine> = None;
    let mut sizes = HashMap::new();
    for glyph in text.chars().iter() {
        let Some(ch) = glyph.unicode_char() else {
            continue;
        };
        if matches!(ch, '\r' | '\n') {
            if let Some(line) = current.take() {
                lines.push(line);
            }
        } else if let Some(line) = &mut current {
            line.text.push(ch);
        } else if !ch.is_whitespace() {
            let (x, y) = glyph.origin().ok()?;
            if !(0.065 * height..0.925 * height).contains(&y.value) {
                continue;
            }
            current = Some(SourceLine {
                text: ch.into(),
                x: x.value,
                size: (glyph.scaled_font_size().value * 2.).round() as i32,
            });
        }
    }
    lines.extend(current);
    for line in &lines {
        *sizes.entry(line.size).or_insert(0) += line.text.len();
    }
    let body_size = *sizes.iter().max_by_key(|&(size, count)| (count, size))?.0;
    lines.retain(|line| line.size == body_size);
    Some(lines)
}

pub(super) fn restore(
    markdown: String,
    source: &std::path::Path,
    check: impl Fn() -> anyhow::Result<()>,
) -> anyhow::Result<String> {
    let Ok(doc) = crate::open_pdf(source) else {
        return Ok(markdown);
    };
    let mut joins = HashSet::new();
    let mut previous: Option<SourceLine> = None;
    for page in doc.pages().iter() {
        check()?;
        let Some(lines) = body_lines(&page) else {
            previous = None;
            continue;
        };
        if lines.is_empty() {
            previous = None;
        }
        for line in lines {
            // An indented first line or a column change is a separate paragraph.
            if let Some(prev) = &previous
                && line.x <= prev.x + 2.0
                && prev.x - line.x <= line.size as f32
                && let Some(key) = boundary(&prev.text, &line.text)
            {
                joins.insert(key);
            }
            previous = Some(line);
        }
    }
    Ok(join_prose(&markdown, &joins))
}

fn prose(block: &str) -> bool {
    block.starts_with(char::is_alphabetic) && !block.contains('\n')
}

fn join_prose(markdown: &str, joins: &HashSet<Boundary>) -> String {
    let blocks: Vec<_> = markdown.split("\n\n").collect();
    let mut result = Vec::new();
    let mut i = 0;
    while i < blocks.len() {
        let mut paragraph = blocks[i].to_owned();
        i += 1;
        let mut figures = Vec::new();
        while prose(&paragraph) && !paragraph.trim_end().ends_with(['.', '!', '?', ':', '。']) {
            let float = blocks.get(i).is_some_and(|s| s.starts_with("![](image_"))
                && blocks
                    .get(i + 1)
                    .is_some_and(|s| s.starts_with("**Fig.") || s.starts_with("**Figure "));
            let next = i + if float { 2 } else { 0 };
            let Some(&following) = blocks.get(next).filter(|s| prose(s)) else {
                break;
            };
            if !boundary(&paragraph, following).is_some_and(|key| joins.contains(&key)) {
                break;
            }
            figures.extend_from_slice(&blocks[i..next]);
            paragraph.truncate(paragraph.trim_end().len());
            paragraph.push(' ');
            paragraph.push_str(following);
            i = next + 1;
        }
        result.push(paragraph);
        result.extend(figures.into_iter().map(str::to_owned));
    }
    result.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_caption_with_figure_and_requires_source_evidence() {
        let a = "A sentence is interrupted at the end of the";
        let b = "printed page and continues here.";
        let figure = "![](image_0.png)\n\n**Fig. 1** Variation in temperature";
        let md = format!("{a}\n\n{figure}\n\n{b}");
        assert_eq!(join_prose(&md, &HashSet::new()), md);
        let joins = HashSet::from([boundary(a, b).unwrap()]);
        assert_eq!(join_prose(&md, &joins), format!("{a} {b}\n\n{figure}"));
    }
}
