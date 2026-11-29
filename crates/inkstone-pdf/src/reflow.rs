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
    markdown: &str,
    source: &std::path::Path,
    check: impl Fn() -> anyhow::Result<()>,
) -> anyhow::Result<String> {
    let Ok(doc) = crate::open_pdf(source) else {
        return Ok(crate::paper::clean_pages(markdown, &[]));
    };
    let markdown = crate::inline_math::restore(markdown, source, &doc, &check)?;
    let mut footers = Vec::new();
    let mut joins = HashSet::new();
    let mut urls = HashSet::new();
    let mut previous: Option<SourceLine> = None;
    for page in doc.pages().iter() {
        check()?;
        let footer = page
            .text()
            .ok()
            .map(|text| {
                let bounds = PdfRect::new(
                    PdfPoints::ZERO,
                    PdfPoints::ZERO,
                    PdfPoints::new(page.height().value * 0.06),
                    page.width(),
                );
                text.inside_rect(bounds).trim().to_owned()
            })
            .unwrap_or_default();
        footers.push(footer);
        for link in page.links().iter() {
            if let Some(action) = link.action()
                && let Some(action) = action.as_uri_action()
                && let Ok(uri) = action.uri()
                && uri.starts_with("https://doi.org/")
            {
                urls.insert(uri);
            }
        }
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
    let cleaned = crate::paper::clean_pages(&markdown, &footers);
    Ok(join_prose(&repair_dois(&cleaned, &urls), &joins))
}

// Typeset links may wrap in the middle of the identifier, even across a blank line.
fn repair_dois(markdown: &str, urls: &HashSet<String>) -> String {
    let mut output = String::new();
    let mut end = 0;
    for (start, _) in markdown.match_indices("https://doi.org/") {
        let text = &markdown[start..];
        let prefix = text.split_whitespace().next().unwrap();
        let mut matches = urls
            .iter()
            .filter(|url| url.len() > prefix.len() && url.starts_with(prefix))
            .filter_map(|url| {
                let mut chars = text.char_indices().filter(|(_, c)| !c.is_whitespace());
                let mut length = 0;
                for expected in url.chars() {
                    let (offset, actual) = chars.next()?;
                    if actual != expected {
                        return None;
                    }
                    length = offset + actual.len_utf8();
                }
                Some((url, length))
            });
        if let Some((url, length)) = matches.next()
            && matches.next().is_none()
            && start >= end
        {
            output.push_str(&markdown[end..start]);
            output.push_str(url);
            end = start + length;
        }
    }
    output.push_str(&markdown[end..]);
    output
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
    fn repairs_only_urls_confirmed_by_embedded_links() {
        let urls = HashSet::from([String::from("https://doi.org/10.1017/jfm.2018.160")]);
        let before =
            "See https://doi.org/10.1017/jfm.20\n\n18.160 and https://doi.org/10.1/ other.";
        assert_eq!(
            repair_dois(before, &urls),
            "See https://doi.org/10.1017/jfm.2018.160 and https://doi.org/10.1/ other."
        );
    }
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
