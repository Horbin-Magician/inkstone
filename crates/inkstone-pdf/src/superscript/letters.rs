//! Move a displaced letter only if removing it recreates the complete PDF line.
use super::positioned::Character;
use regex::Regex;
use std::{ops::Range, sync::LazyLock};

static LOOSE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s\p{L}(?:\s|\$|[.,;:!?])").unwrap());
static MARKUP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"</?sup>|\$|\\[<>]|\s+").unwrap());

pub(super) fn has_candidate(body: &str) -> bool {
    LOOSE.is_match(body)
}

struct Projection {
    text: String,
    // For each byte of compact text, record the source byte of its character.
    indices: Vec<usize>,
}

impl Projection {
    fn new(raw: &str) -> Self {
        let mut text = String::new();
        let mut indices = Vec::new();
        let mut markup = MARKUP.find_iter(raw).peekable();
        for (i, c) in raw.char_indices() {
            while markup.peek().is_some_and(|m| m.end() <= i) {
                markup.next();
            }
            if let Some(m) = markup.peek().filter(|m| m.start() <= i) {
                // Keep the angle bracket from an escaped comparison operator.
                if !(m.as_str().starts_with('\\') && i > m.start()) {
                    continue;
                }
            }
            text.push(c);
            indices.extend(std::iter::repeat_n(i, c.len_utf8()));
        }
        Self { text, indices }
    }
}

struct Edit {
    base_end: usize,
    loose: Range<usize>,
    sub: char,
}

fn locate<'a>(
    raw: &str,
    page: &'a Projection,
    before: &str,
    after: &str,
    sub: char,
) -> Option<(Edit, &'a str)> {
    let mut edits = Vec::new();
    for (start, _) in page.text.match_indices(before) {
        let end = start + before.len();
        let Some(tail) = page.text.get(end..end + after.len() + sub.len_utf8()) else {
            continue;
        };
        let last = page.indices[end + tail.len() - 1];
        if raw[page.indices[start]..last].contains(['\r', '\n', '`', '|']) {
            continue;
        }
        for (j, _) in tail.match_indices(sub) {
            if j == 0
                || !after.starts_with(&tail[..j])
                || after.get(j..) != Some(&tail[j + sub.len_utf8()..])
            {
                continue;
            }
            let base_end = page.indices[end - 1] + before.chars().next_back()?.len_utf8();
            let loose = page.indices[end + j];
            let (left, right) = (&raw[..loose], &raw[loose + sub.len_utf8()..]);
            if !left.ends_with(' ') || right.starts_with(char::is_alphanumeric) {
                continue;
            }
            let mut finish = loose + sub.len_utf8();
            let trimmed = right.trim_start_matches(' ');
            if trimmed.starts_with(['.', ',', ';', ':', '!', '?']) {
                finish += right.len() - trimmed.len();
            }
            edits.push((
                Edit {
                    base_end,
                    loose: left.trim_end_matches(' ').len()..finish,
                    sub,
                },
                &page.text[start..end + tail.len()],
            ));
        }
    }
    (edits.len() == 1).then(|| edits.remove(0))
}

pub(super) fn restore(raw: &str, lines: &[Vec<Character>]) -> String {
    let page = Projection::new(raw);
    let mut edits = Vec::new();
    let printed: Vec<String> = lines
        .iter()
        .map(|line| {
            line.iter()
                .map(|c| c.ch)
                .filter(|c| !c.is_whitespace())
                .collect()
        })
        .collect();
    for (line, original) in lines.iter().zip(&printed) {
        if original.chars().count() < 10 {
            continue;
        }
        let mut index = 0;
        for pair in line.windows(2) {
            let (base, sub) = (pair[0], pair[1]);
            if !base.ch.is_whitespace() {
                index += base.ch.len_utf8();
            }
            if !base.ch.is_alphabetic()
                || !sub.ch.is_alphabetic()
                || sub.script_offset(base) != -1
                || (sub.x - base.right).abs() > 0.4 * base.size
            {
                continue;
            }
            let (before, rest) = original.split_at(index);
            let after = &rest[sub.ch.len_utf8()..];
            if let Some((edit, observed)) = locate(raw, &page, before, after, sub.ch) {
                // A second source line with the observed order is also a valid reading.
                if !printed.iter().any(|s| s.contains(observed)) {
                    edits.push(edit);
                }
            }
        }
    }
    edits.sort_by_key(|e| e.base_end);
    let mut out = raw.to_owned();
    for (i, e) in edits.iter().enumerate().rev() {
        if edits.iter().enumerate().any(|(j, other)| {
            i != j && e.base_end < other.loose.end && other.base_end < e.loose.end
        }) {
            continue;
        }
        let in_math = raw[..e.base_end]
            .rsplit('\n')
            .next()
            .unwrap_or("")
            .matches('$')
            .count()
            % 2
            == 1;
        let mark = if in_math {
            format!("_{{{}}}", e.sub)
        } else {
            format!("~{}~", e.sub)
        };
        out.replace_range(e.loose.clone(), "");
        out.insert_str(e.base_end, &mark);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(lowered: bool) -> Vec<Character> {
        "for αp < 12 kg."
            .char_indices()
            .enumerate()
            .map(|(n, (_, ch))| {
                let x = n as f32 * 5.;
                let script = lowered && ch == 'p';
                Character {
                    ch,
                    x,
                    right: x + 5.,
                    y: if script { -2. } else { 0. },
                    size: if script { 7. } else { 10. },
                }
            })
            .collect()
    }

    #[test]
    fn restores_only_a_uniquely_positioned_subscript() {
        let line = source(true);
        let raw = "for $α < 12$ kg p .";
        assert_eq!(
            restore(raw, std::slice::from_ref(&line)),
            "for $α_{p} < 12$ kg."
        );
        assert_eq!(restore(raw, &[source(false)]), raw);
        let mut baseline = source(false);
        let letter = baseline.remove(5);
        baseline.insert(baseline.len() - 1, letter);
        assert_eq!(restore(raw, &[line.clone(), baseline]), raw);
        let twice = format!("{raw}\n\n{raw}");
        assert_eq!(restore(&twice, &[line.clone(), line]), twice);
    }

    #[test]
    fn preserves_prose_and_existing_markup() {
        let line = source(true);
        for raw in [
            "for α < 12 kg p particles.",
            "for α~p~ < 12 kg.",
            "for α < 12 kg s .",
        ] {
            assert_eq!(restore(raw, std::slice::from_ref(&line)), raw);
        }
        let mut wide = line;
        wide.iter_mut().find(|c| c.ch == 'p').unwrap().x += 8.;
        let raw = "for α < 12 kg p .";
        assert_eq!(restore(raw, &[wide]), raw);
    }
}
