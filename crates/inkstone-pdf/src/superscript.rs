//! Recover detached exponents only when the PDF text layer confirms the entire physical line.
mod letters;
mod notes;
mod positioned;
mod scientific;
use pdfium_render::prelude::*;
use regex::Regex;
use std::sync::LazyLock;

static DETACHED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(?P<block>(?:[−+\-]?[0-9]{1,2}|′)(?: (?:[−+\-]?[0-9]{1,2}|′)){0,3})\r?\n\r?\n| (?P<inline>−[1-9]) ").unwrap()
});

static BYLINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\*\*((?:[0-9]{1,2} ){2,})([^*\r\n]+)\*\*\r?\n\r?\n((?:- \*\*[^*\r\n]+\*\*(?:\r?\n|$))+)").unwrap()
});

static STACKED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\*([A-Za-z])\*~\*([⁰¹²³⁴⁵⁶⁷⁸⁹])([A-Za-z0-9])\*~").unwrap());

const NORMAL: &str = "0123456789−-+";
const RAISED: &str = "⁰¹²³⁴⁵⁶⁷⁸⁹⁻⁻⁺";

struct Glyph {
    ch: char,
    raised: bool,
}

impl Glyph {
    fn displayed(&self) -> char {
        if self.raised
            && let Some(i) = NORMAL.chars().position(|c| c == self.ch)
        {
            return RAISED.chars().nth(i).unwrap();
        }
        self.ch
    }
}

struct Line {
    glyphs: Vec<Glyph>,
    previous_tail_reversed: String,
}

fn candidate_lines(page: &PdfPageText, fonts: &crate::font_encoding::PageFonts) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut glyphs = Vec::new();
    let mut previous_tail_reversed = String::new();
    let mut baseline = None;
    let mut right = None;
    for glyph in page.chars().iter() {
        let Some(ch) = glyph.unicode_char() else {
            continue;
        };
        if matches!(ch, '\r' | '\n') {
            if !glyphs.is_empty() {
                finish_line(&mut lines, &mut glyphs, &mut previous_tail_reversed);
            }
            baseline = None;
            right = None;
            continue;
        }
        if ch.is_whitespace() {
            glyphs.push(Glyph {
                ch: ' ',
                raised: false,
            });
            right = None;
            continue;
        }
        let ch = if ch.is_ascii_control() {
            fonts
                .get(&glyph.font_name())
                .and_then(Option::as_ref)
                .and_then(|codes| codes.get(&(ch as u8)))
                .copied()
                .unwrap_or(ch)
        } else {
            ch
        };
        let Ok((x, y)) = glyph.origin() else { continue };
        let size = glyph.scaled_font_size().value;
        let raised = baseline.is_some_and(|(base_y, base_size): (f32, f32)| {
            (NORMAL.contains(ch) || ch == '′')
                && size < base_size * 0.92
                && (base_size * 0.14..base_size * 0.85).contains(&(y.value - base_y))
        });
        if !raised {
            if right.is_some_and(|edge| x.value - edge > size * 0.18) {
                glyphs.push(Glyph {
                    ch: ' ',
                    raised: false,
                });
            }
            baseline = Some((y.value, size));
        }
        right = glyph.loose_bounds().ok().map(|bounds| bounds.right().value);
        glyphs.push(Glyph { ch, raised });
    }
    finish_line(&mut lines, &mut glyphs, &mut previous_tail_reversed);
    lines
}

fn finish_line(lines: &mut Vec<Line>, glyphs: &mut Vec<Glyph>, previous: &mut String) {
    let tail: String = glyphs
        .iter()
        .map(Glyph::displayed)
        .filter(|ch| !ch.is_whitespace())
        .rev()
        .take(24)
        .collect();
    if glyphs.iter().any(|g| g.raised) {
        lines.push(Line {
            glyphs: std::mem::take(glyphs),
            previous_tail_reversed: std::mem::take(previous),
        });
    } else {
        glyphs.clear();
    }
    *previous = tail;
}

// Consume ordinary text verbatim modulo typesetting whitespace. Only explicit
// superscript markup may supply part of an exponent already present in Markdown.
fn recover(line: &Line, text: &str, detached: &str) -> Option<(usize, String)> {
    let mut rest = text;
    let mut rendered = String::new();
    let mut missing = String::new();
    let mut existing = "";
    let mut saw_exponent = false;
    for glyph in &line.glyphs {
        let ch = glyph.ch;
        if ch == ' ' {
            if !rendered.ends_with(' ') {
                rendered.push(' ');
            }
            continue;
        }
        rest = rest.trim_start();
        // Keep the original emphasis/subscript markup in the prefix, including
        // whitespace around delimiters, before rebuilding the affected unit.
        if !saw_exponent && !rest.starts_with(ch) && rest.starts_with(['*', '~']) {
            rest = rest.trim_start_matches(['*', '~']);
            rendered = text[..text.len() - rest.len()].to_owned();
            rest = rest.trim_start();
        }
        if glyph.raised {
            saw_exponent = true;
            if let Some(tag) = rest.strip_prefix("<sup>") {
                let (value, tail) = tag.split_once("</sup>")?;
                if !existing.is_empty() || !value.chars().all(|c| NORMAL.contains(c)) {
                    return None;
                }
                existing = value;
                rest = tail;
            }
            if let Some(tail) = existing.strip_prefix(ch) {
                existing = tail;
            } else {
                missing.push(ch);
            }
            rendered.push(glyph.displayed());
        } else {
            if !existing.is_empty() {
                return None;
            }
            rest = rest.strip_prefix(ch)?;
            rendered.push(ch);
        }
    }
    (existing.is_empty()
        && missing
            .chars()
            .eq(detached.chars().filter(|c| !c.is_whitespace())))
    .then(|| (text.len() - rest.len(), rendered.trim_end().to_owned()))
}

// A symbolic font may expose a control code for a raised prime. Accept the
// transcription only if Xberg supplies every prime and all baseline text agrees.
fn recover_primes(line: &Line, text: &str, detached: &str) -> Option<(usize, String)> {
    let mut rest = text;
    let mut rendered = String::new();
    let mut primes = 0;
    for glyph in &line.glyphs {
        if glyph.raised {
            if glyph.ch != '′' {
                return None;
            }
            rendered.push('′');
            primes += 1;
        } else if glyph.ch == ' ' {
            rendered.push(' ');
        } else {
            if glyph.ch.is_control() {
                return None;
            }
            rest = rest.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '*' | '$'));
            rest = rest.strip_prefix(glyph.ch)?;
            rendered.push(glyph.ch);
        }
    }
    let consumed = &text[..text.len() - rest.len()];
    if ['$', '*']
        .iter()
        .any(|&marker| consumed.matches(marker).count() % 2 != 0)
    {
        return None;
    }
    (primes == detached.chars().filter(|c| *c == '′').count() && primes > 0)
        .then(|| (text.len() - rest.len(), rendered.trim_end().to_owned()))
}

fn repair_page(text: &str, lines: &[Line]) -> String {
    let mut output = String::new();
    let mut end = 0;
    for block in DETACHED.captures_iter(text) {
        let m = block.get(0).unwrap();
        let before_block = &text[..m.start()];
        let inline = block.name("inline").is_some();
        if m.start() < end
            || !inline
                && !(before_block.is_empty()
                    || before_block.ends_with("\n\n")
                    || before_block.ends_with("\r\n\r\n"))
        {
            continue;
        }
        let following = &text[m.end()..];
        let detached = block
            .name("block")
            .or_else(|| block.name("inline"))
            .unwrap()
            .as_str();
        let repair = if detached.split_whitespace().all(|s| s == "′") {
            recover_primes
        } else {
            recover
        };
        let mut matches = lines
            .iter()
            .filter_map(|line| repair(line, following, detached).map(|result| (line, result)));
        let Some((line, (n, rendered))) = matches.next() else {
            continue;
        };
        if matches.next().is_some() {
            continue;
        }
        let checkpoint = output.len();
        output.push_str(&text[end..m.start()]);
        let before = output.trim_end();
        let tail: String = before
            .chars()
            .rev()
            .filter(|c| !c.is_whitespace())
            .take(24)
            .collect();
        if inline {
            // A genuine signed value in prose has no displaced source-line break.
            if line.previous_tail_reversed.chars().count() < 8
                || !tail.starts_with(&line.previous_tail_reversed)
            {
                output.truncate(checkpoint);
                continue;
            }
            output.push(' ');
        } else if line.previous_tail_reversed.len() >= 8
            && tail.starts_with(&line.previous_tail_reversed)
            && !before.ends_with(['.', '!', '?', '。', ':'])
        {
            output.truncate(before.len());
            output.push(' ');
        }
        output.push_str(&rendered);
        end = m.end() + n;
    }
    output.push_str(&text[end..]);
    output
}

fn restore_byline(text: &str, lines: &[Line]) -> String {
    let Some(found) = BYLINE.captures(text) else {
        return text.to_owned();
    };
    let names: Vec<_> = std::iter::once(&found[2])
        .chain(
            found[3]
                .lines()
                .filter_map(|s| s.strip_prefix("- **")?.strip_suffix("**")),
        )
        .collect();
    let numbers: Vec<_> = found[1].split_whitespace().collect();
    if names.len() != numbers.len() {
        return text.to_owned();
    }
    let byline = names
        .iter()
        .zip(numbers)
        .map(|(name, number)| {
            let number: String = number
                .chars()
                .filter_map(|c| RAISED.chars().nth(c.to_digit(10)? as usize))
                .collect();
            format!("{name}{number}")
        })
        .collect::<Vec<_>>()
        .join(" · ");
    let expected: String = byline.chars().filter(|c| !c.is_whitespace()).collect();
    if !lines.iter().any(|line| {
        line.glyphs
            .iter()
            .map(Glyph::displayed)
            .filter(|c| !c.is_whitespace())
            .eq(expected.chars())
    }) {
        return text.to_owned();
    }
    let m = found.get(0).unwrap();
    let mut output = text.to_owned();
    output.replace_range(m.start()..m.start() + m.as_str().trim_end().len(), &byline);
    output
}

#[derive(Clone, Copy)]
struct Positioned {
    ch: char,
    x: f32,
    y: f32,
    size: f32,
}

fn script_pair(base: Positioned, top: Positioned, bottom: Positioned) -> bool {
    base.ch.is_ascii_alphabetic()
        && top.ch.is_ascii_digit()
        && bottom.ch.is_ascii_alphanumeric()
        && top.size < base.size * 0.92
        && bottom.size < base.size * 0.92
        && top.y - base.y > base.size * 0.13
        && base.y - bottom.y > base.size * 0.10
        && (top.y - bottom.y) < base.size * 1.5
        && (top.x - bottom.x).abs() < base.size * 0.2
        && (0.0..base.size * 1.4).contains(&(top.x - base.x))
}

fn restore_stacked(body: &str, page: &PdfPageText) -> String {
    let chars = page.chars();
    let mut positions = chars.iter().filter_map(|glyph| {
        let ch = glyph.unicode_char()?;
        if ch.is_whitespace() {
            return None;
        }
        let (x, y) = glyph.origin().ok()?;
        Some(Positioned {
            ch,
            x: x.value,
            y: y.value,
            size: glyph.scaled_font_size().value,
        })
    });
    let (Some(mut base), Some(mut second)) = (positions.next(), positions.next()) else {
        return body.into();
    };
    let mut pairs = std::collections::HashSet::new();
    for third in positions {
        let (top, bottom) = if second.y > third.y {
            (second, third)
        } else {
            (third, second)
        };
        if script_pair(base, top, bottom) {
            pairs.insert((
                base.ch,
                Glyph {
                    ch: top.ch,
                    raised: true,
                }
                .displayed(),
                bottom.ch,
            ));
        }
        base = second;
        second = third;
    }
    STACKED
        .replace_all(body, |m: &regex::Captures<'_>| {
            let key = (
                m[1].chars().next().unwrap(),
                m[2].chars().next().unwrap(),
                m[3].chars().next().unwrap(),
            );
            if pairs.contains(&key) {
                let power = RAISED.chars().position(|ch| ch == key.1).unwrap();
                format!("${}_{}^{power}$", key.0, key.2)
            } else {
                m[0].to_owned()
            }
        })
        .into_owned()
}

pub(super) fn restore(
    markdown: &str,
    source: &std::path::Path,
    encodings: &crate::font_encoding::FontEncodings,
    check: impl Fn() -> anyhow::Result<()>,
) -> anyhow::Result<String> {
    if !DETACHED.is_match(markdown)
        && !BYLINE.is_match(markdown)
        && !STACKED.is_match(markdown)
        && !notes::MARKERS.is_match(markdown)
        && !markdown.contains("10")
        && !letters::has_candidate(markdown)
    {
        return Ok(markdown.into());
    }
    let Ok(doc) = crate::open_pdf(source) else {
        return Ok(markdown.into());
    };
    let mut output = String::new();
    let mut markers = crate::paper::MARKER.captures_iter(markdown).peekable();
    let mut offset = 0;
    while let Some(marker) = markers.next() {
        check()?;
        let boundary = marker.get(0).unwrap().end();
        output.push_str(&markdown[offset..boundary]);
        offset = markers
            .peek()
            .map_or(markdown.len(), |next| next.get(0).unwrap().start());
        let body = &markdown[boundary..offset];
        let number = marker[1].parse::<i32>().ok().filter(|&n| n > 0);
        let byline = number == Some(1) && BYLINE.is_match(body);
        let stacked = STACKED.is_match(body);
        let notes = notes::MARKERS.is_match(body);
        let powers = scientific::has_candidate(body);
        let letters = letters::has_candidate(body);
        if (DETACHED.is_match(body) || byline || stacked || notes || powers || letters)
            && let Some(number) = number
            && let Ok(page) = doc.pages().get(number - 1)
            && let Ok(text) = page.text()
        {
            let fonts = if body.contains('′') {
                encodings.page(number as u32)
            } else {
                Default::default()
            };
            let lines = candidate_lines(&text, &fonts);
            let physical = if notes || powers || letters {
                positioned::lines(&text)
            } else {
                Vec::new()
            };
            let letter_body;
            let body = if letters {
                letter_body = letters::restore(body, &physical);
                letter_body.as_str()
            } else {
                body
            };
            let body = if powers {
                scientific::restore(body, &physical)
            } else {
                body.into()
            };
            let repaired = repair_page(&body, &lines);
            let repaired = if byline {
                restore_byline(&repaired, &lines)
            } else {
                repaired
            };
            let repaired = if notes {
                notes::restore(&repaired, &physical)
            } else {
                repaired
            };
            if STACKED.is_match(&repaired) {
                output.push_str(&restore_stacked(&repaired, &text));
            } else {
                output.push_str(&repaired);
            }
        } else {
            output.push_str(body);
        }
    }
    output.push_str(&markdown[offset..]);
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source_line(printed: &str, previous: &str) -> Line {
        let glyphs = printed
            .chars()
            .map(|c| {
                if let Some((_, ch)) = RAISED
                    .chars()
                    .zip(NORMAL.chars())
                    .find(|&(raised, _)| c == raised)
                {
                    Glyph { ch, raised: true }
                } else {
                    Glyph {
                        ch: c,
                        raised: false,
                    }
                }
            })
            .collect();
        Line {
            glyphs,
            previous_tail_reversed: previous
                .chars()
                .rev()
                .filter(|c| !c.is_whitespace())
                .take(24)
                .collect(),
        }
    }

    #[test]
    fn restores_each_detached_digit_to_its_original_unit() {
        let lines = [
            source_line("0 m s⁻¹. The domain", "wind speed is set to"),
            source_line("extends 1.6 km³ along x.", "0 m s⁻¹. The domain"),
            source_line("0 K m⁻¹ and 0.08 K m⁻¹ above.", ""),
        ];
        let raw = "wind speed is set to\n\n−1\n\n0ms . The domain\n\n3\n\nextends 1.6 km along x.\n\n1 1\n\n0 K m<sup>−</sup> and 0.08 K m<sup>−</sup>\n\nabove.";
        assert_eq!(
            repair_page(raw, &lines),
            "wind speed is set to 0 m s⁻¹. The domain extends 1.6 km³ along x.\n\n0 K m⁻¹ and 0.08 K m⁻¹ above."
        );
    }

    #[test]
    fn requires_both_scripts_to_share_a_horizontal_position() {
        let base = Positioned {
            ch: 'z',
            x: 20.,
            y: 40.,
            size: 10.,
        };
        let top = Positioned {
            ch: '2',
            x: 24.,
            y: 43.5,
            size: 7.,
        };
        let bottom = Positioned {
            ch: 'i',
            x: 24.1,
            y: 37.,
            size: 7.,
        };
        assert!(script_pair(base, top, bottom));
        assert!(!script_pair(base, top, Positioned { x: 30., ..bottom }));
        assert!(!script_pair(base, top, Positioned { y: 40., ..bottom }));
    }

    #[test]
    fn restores_affiliation_numbers_when_the_whole_byline_matches() {
        let raw = "**1 2 Alice Li**\n\n- **Bob Smith**\n\n## Abstract";
        let line = source_line("Alice Li¹ · Bob Smith²", "");
        assert_eq!(
            restore_byline(raw, std::slice::from_ref(&line)),
            "Alice Li¹ · Bob Smith²\n\n## Abstract"
        );
        let other = raw.replace("1 2", "2 1");
        assert_eq!(restore_byline(&other, &[line]), other);
    }

    #[test]
    fn places_primes_and_inline_exponents_only_with_matching_source_text() {
        let mut line = source_line("source of radius r′ (r′ < r) is given by:", "");
        for glyph in &mut line.glyphs {
            if glyph.ch == '′' {
                glyph.raised = true;
            }
        }
        let raw = "′ ′\n\nsource of radius $r (r < r$) is given by:";
        assert_eq!(
            repair_page(raw, std::slice::from_ref(&line)),
            "source of radius r′ (r′ < r) is given by:"
        );
        for glyph in &mut line.glyphs {
            if glyph.raised {
                glyph.ch = '\u{5}';
            }
        }
        assert_eq!(repair_page(raw, &[line]), raw);
        let line = source_line("(w) is 1 m s⁻¹.", "velocity scale");
        assert_eq!(
            repair_page(
                "velocity scale −1 (w) is 1 m s .",
                std::slice::from_ref(&line)
            ),
            "velocity scale (w) is 1 m s⁻¹."
        );
        let other = "value −1 (w) is 1 m s .";
        assert_eq!(repair_page(other, &[line]), other);
    }

    #[test]
    fn retains_inline_formatting_before_a_detached_exponent() {
        let line = source_line("flux (Hs) of 0.1 K m s⁻¹ is applied.", "");
        let raw = "−1\n\nflux ( *H*~*s*~)of0.1Kms is applied.";
        assert_eq!(
            repair_page(raw, &[line]),
            "flux ( *H*~*s*~) of 0.1 K m s⁻¹ is applied."
        );
    }

    #[test]
    fn preserves_unconfirmed_or_ambiguous_numbers() {
        let line = source_line("Area 5 m².", "");
        for raw in [
            "2\n\nArea 9 m.",
            "3\n\nArea 5 m.",
            "## Part\n2\n\nArea 5 m.",
            "2\n\n| Area 5 m. |",
        ] {
            assert_eq!(repair_page(raw, std::slice::from_ref(&line)), raw);
        }
        let raw = "2\r\n\r\nArea 5 m.";
        assert_eq!(
            repair_page(raw, &[line, source_line("Area 5 m².", "")]),
            raw
        );
    }
}
