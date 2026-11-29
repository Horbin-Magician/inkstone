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
    y: f32,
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
                y: y.value,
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
    encodings: &crate::font_encoding::FontEncodings,
    check: impl Fn() -> anyhow::Result<()>,
) -> anyhow::Result<String> {
    let Ok(doc) = crate::open_pdf(source) else {
        return Ok(crate::paper::clean_pages(markdown, &[]));
    };
    let markdown = crate::inline_math::restore(markdown, encodings, &doc, &check)?;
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
        for (i, line) in lines.into_iter().enumerate() {
            // An indented first line or a column change is a separate paragraph.
            if let Some(prev) = &previous
                && line.x <= prev.x + 2.0
                && (prev.x - line.x <= line.size as f32
                    // An inline expression can lift symbols off the baseline, making
                    // PDFium start a new text run at the punctuation after the formula.
                    || (i > 0 && prev.text.starts_with(['.', ',', ';'])
                        && starts_with_decimal(&line.text)
                        && (0.4 * line.size as f32..0.85 * line.size as f32).contains(&(prev.y - line.y))))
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

// A typeset paragraph can wrap immediately before a measured value.
fn starts_with_decimal(block: &str) -> bool {
    let Some((whole, fraction)) = block.split_once('.') else {
        return false;
    };
    !block.contains('\n')
        && !whole.is_empty()
        && whole.bytes().all(|b| b.is_ascii_digit())
        && fraction.starts_with(|c: char| c.is_ascii_digit())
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
            let follows = |index: usize| {
                let text = *blocks.get(index)?;
                ((prose(text) || starts_with_decimal(text))
                    && boundary(&paragraph, text).is_some_and(|key| joins.contains(&key)))
                .then_some((index, text))
            };
            let next_text = if blocks.get(i).is_some_and(|s| s.starts_with("![](image_")) {
                // The source-line match identifies the continuation. An extracted
                // figure can stand alone or have a caption in any language.
                follows(i + 1).or_else(|| {
                    let caption = blocks.get(i + 1)?.trim_start_matches(['*', '_']);
                    if prose(caption) { follows(i + 2) } else { None }
                })
            } else {
                follows(i)
            };
            let Some((next, following)) = next_text else {
                break;
            };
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
    fn joins_a_decimal_continuation_only_at_a_verified_boundary() {
        let left = "Measurements gave fitted values";
        let right = "0.41 and 0.91, respectively.";
        let body = format!("{left}\n\n{right}");
        assert_eq!(join_prose(&body, &HashSet::new()), body);
        assert_eq!(
            join_prose(&body, &HashSet::from([boundary(left, right).unwrap()])),
            format!("{left} {right}")
        );
        assert!(!starts_with_decimal("1. A numbered step"));
    }

    #[test]
    fn handles_unlabelled_images_and_captions_in_other_languages() {
        let left = "The measurements are shown over the";
        let right = "entire detection interval.";
        let joins = HashSet::from([boundary(left, right).unwrap()]);
        for figure in [
            "![](image_1.png)",
            "![](image_1.png)\n\n图 2 测量结果",
            "![](image_1.png)\n\n**Abbildung 2** Messwerte",
        ] {
            let md = format!("{left}\n\n{figure}\n\n{right}");
            assert_eq!(
                join_prose(&md, &joins),
                format!("{left} {right}\n\n{figure}")
            );
        }
        let md = format!("{left}\n\n![](image_1.png)\n\n## Methods\n\n{right}");
        assert_eq!(join_prose(&md, &joins), md);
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
