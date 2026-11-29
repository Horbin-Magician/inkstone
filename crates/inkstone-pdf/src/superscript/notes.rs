use super::positioned::Character;
use regex::Regex;
use std::sync::LazyLock;

pub(super) static MARKERS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^([∗*†‡§¶](?:[ \t]*[∗*†‡§¶])*)[ \t]*\r?\n\r?\n([^\r\n]+)").unwrap()
});

fn mark(c: char) -> bool {
    "∗*†‡§¶".contains(c)
}
fn compact(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}
fn escaped(m: &str) -> String {
    m.replace('*', r"\*")
}

struct Label {
    name: String,
    marks: String,
    x: f32,
    y: f32,
    size: f32,
    prefix: bool,
}

fn label(line: &[Character]) -> Option<Label> {
    let ink: Vec<_> = line.iter().filter(|c| !c.ch.is_whitespace()).collect();
    let prefix = mark(ink.first()?.ch);
    let split = if prefix {
        ink.iter().take_while(|c| mark(c.ch)).count()
    } else {
        ink.iter().rposition(|c| !mark(c.ch))? + 1
    };
    let (marks, body) = if prefix {
        (&ink[..split], &ink[split..])
    } else {
        (&ink[split..], &ink[..split])
    };
    let base = if prefix {
        **body.first()?
    } else {
        **body.last()?
    };
    let adjacent = if prefix {
        base.x - marks.last()?.right
    } else {
        marks.first()?.x - base.right
    };
    if adjacent.abs() > base.size || marks.iter().any(|c| c.script_offset(base) != 1) {
        return None;
    }
    let raw: String = line.iter().map(|c| c.ch).collect();
    let name = raw.trim_matches(|c: char| mark(c) || c.is_whitespace());
    if !name.chars().any(char::is_alphabetic) {
        return None;
    }
    Some(Label {
        name: name.into(),
        marks: marks.iter().map(|c| c.ch).collect(),
        x: body[0].x,
        y: base.y,
        size: base.size,
        prefix,
    })
}

fn repair_row(names: &str, marks: &str, labels: &[Label]) -> Option<String> {
    let names = names.trim();
    let mut rows = Vec::new();
    for first in labels
        .iter()
        .filter(|l| !l.prefix && names.starts_with(&l.name))
    {
        let mut row: Vec<_> = labels
            .iter()
            .filter(|l| !l.prefix && l.x >= first.x && (l.y - first.y).abs() < 0.18 * first.size)
            .collect();
        row.sort_by(|a, b| a.x.total_cmp(&b.x));
        let mut rest = names;
        let mut symbols = String::new();
        let mut parts = Vec::new();
        for l in row {
            let Some(tail) = rest.strip_prefix(&l.name) else {
                break;
            };
            symbols.push_str(&l.marks);
            parts.push(format!("{}{}", l.name, escaped(&l.marks)));
            if tail.is_empty() {
                if symbols == marks {
                    rows.push(parts.join(" · "));
                }
                break;
            }
            if !tail.starts_with(char::is_whitespace) {
                break;
            }
            rest = tail.trim_start();
        }
    }
    (rows.len() == 1).then(|| rows.remove(0))
}

pub(super) fn restore(body: &str, lines: &[Vec<Character>]) -> String {
    let mut labels: Vec<_> = lines.iter().filter_map(|line| label(line)).collect();
    // PDFium can emit a hard line break after a raised footnote label.
    // Test it against the next line using the same baseline and gap constraints.
    for pair in lines.windows(2) {
        let marks = &pair[0];
        if marks.iter().any(|c| mark(c.ch))
            && marks.iter().all(|c| c.ch.is_whitespace() || mark(c.ch))
        {
            let joined: Vec<_> = marks.iter().chain(&pair[1]).copied().collect();
            if let Some(definition) = label(&joined) {
                labels.push(definition);
            }
        }
    }
    MARKERS
        .replace_all(body, |m: &regex::Captures<'_>| {
            let marks = compact(&m[1]);
            let original = &m[2];
            let (bullet, content) = original
                .strip_prefix("- ")
                .map_or(("", original), |s| ("- ", s));
            let (bold, names) = content
                .strip_prefix("**")
                .and_then(|s| s.strip_suffix("**"))
                .map_or(("", content), |s| ("**", s));
            if let Some(row) = repair_row(names, &marks, &labels) {
                return format!("{bullet}{bold}{row}{bold}");
            }
            let mut definitions = labels.iter().filter(|l| {
                l.prefix
                    && l.marks == marks
                    && original.starts_with(&l.name)
                    && l.name.chars().count() >= 8
            });
            if definitions.next().is_some() && definitions.next().is_none() {
                return format!("{} {original}", escaped(&marks));
            }
            m[0].to_owned()
        })
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ink(ch: char, x: f32, y: f32, size: f32) -> Character {
        Character {
            ch,
            x,
            y,
            size,
            right: x + 4.,
        }
    }

    fn author(name: &str, symbols: &str, x: f32, y: f32) -> Vec<Character> {
        let mut line: Vec<_> = name
            .chars()
            .enumerate()
            .map(|(i, c)| ink(c, x + i as f32 * 4., y, 10.))
            .collect();
        let end = line.last().unwrap().right;
        line.extend(
            symbols
                .chars()
                .enumerate()
                .map(|(i, c)| ink(c, end + i as f32 * 4., y + 3., 7.)),
        );
        line
    }

    #[test]
    fn joins_a_separate_source_line_only_for_an_adjacent_raised_label() {
        let mut lines = vec![
            vec![ink('*', 0., 3., 7.)],
            author("A complete note.", "", 4., 0.),
        ];
        let markdown = "*\n\nA complete note.";
        assert_eq!(restore(markdown, &lines), r"\* A complete note.");
        lines[0][0].y += 12.;
        assert_eq!(restore(markdown, &lines), markdown);
    }

    #[test]
    fn matches_names_marks_and_columns_before_reattaching() {
        let raw = "† ∗ ‡\n\n**一鸣 林 Zoe**";
        let row = [
            author("Zoe", "∗‡", 100., 20.),
            author("一鸣 林", "†", 10., 20.),
        ];
        assert_eq!(restore(raw, &row), "**一鸣 林† · Zoe∗‡**");
        let wrong = raw.replace("† ∗ ‡", "∗ † ‡");
        assert_eq!(restore(&wrong, &row), wrong);
        let different_rows = [
            author("一鸣 林", "†", 10., 20.),
            author("Zoe", "∗‡", 100., 40.),
        ];
        assert_eq!(restore(raw, &different_rows), raw);
    }

    #[test]
    fn preserves_an_unraised_asterisk_and_ambiguous_rows() {
        let raw = "*\n\n- An Author";
        let mut line = author("An Author", "*", 0., 10.);
        assert_eq!(restore(raw, &[line.clone(), line.clone()]), raw);
        line.last_mut().unwrap().y = 10.;
        assert_eq!(restore(raw, &[line]), raw);
    }
}
