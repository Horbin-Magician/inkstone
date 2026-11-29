//! Reconcile numeric scripts around powers of ten with the original printed line.
use super::positioned::Character;
use regex::Regex;
use std::sync::LazyLock;

const DIGITS: &str = "0123456789−+";
const SUPER: &str = "⁰¹²³⁴⁵⁶⁷⁸⁹⁻⁺";
const SUB: &str = "₀₁₂₃₄₅₆₇₈₉₋₊";

static POWER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"10((?:(?:<sup>[0-9−+\-]+</sup>)|[⁰¹²³⁴⁵⁶⁷⁸⁹⁻⁺0-9−+\-])+)").unwrap()
});
static ORPHAN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^([0-9−+\-]+(?: [0-9−+\-]+)*)\r?\n\r?\n").unwrap());

fn normal(ch: char) -> char {
    if ch == '-' {
        return '−';
    }
    SUPER
        .chars()
        .position(|c| c == ch)
        .and_then(|i| DIGITS.chars().nth(i))
        .unwrap_or(ch)
}

struct ScriptLine {
    ink: Vec<(char, i8)>,
    powers: Vec<(usize, usize)>,
}

impl ScriptLine {
    fn read(line: &[Character]) -> Option<Self> {
        let mut ink = Vec::new();
        let mut base = None;
        for &c in line {
            let offset = if DIGITS.contains(normal(c.ch)) {
                base.map_or(0, |b| c.script_offset(b))
            } else {
                0
            };
            if !c.ch.is_whitespace() && offset == 0 {
                base = Some(c);
            }
            ink.push((c.ch, offset));
        }
        let mut powers = Vec::new();
        for i in 1..ink.len().saturating_sub(1) {
            if ink[i - 1] != ('1', 0)
                || ink[i] != ('0', 0)
                || i >= 2 && ink[i - 2].0.is_ascii_digit()
            {
                continue;
            }
            let start = i + 1;
            let end = start
                + ink[start..]
                    .iter()
                    .enumerate()
                    .take_while(|&(n, &(_, offset))| {
                        let prev = line[start + n - 1];
                        let next = line[start + n];
                        offset == 1
                            && (next.x - prev.right).abs() < line[i].size * 0.55
                            && (next.y - line[start].y).abs() < line[i].size * 0.15
                    })
                    .count();
            let digits: String = ink[start..end].iter().map(|(ch, _)| normal(*ch)).collect();
            let magnitude = digits.strip_prefix(['−', '+']).unwrap_or(&digits);
            if !magnitude.is_empty() && magnitude.bytes().all(|b| b.is_ascii_digit()) {
                powers.push((start, end));
            }
        }
        (!powers.is_empty()).then_some(Self { ink, powers })
    }

    fn printed(&self) -> String {
        self.ink
            .iter()
            .map(|&(ch, offset)| script_char(ch, offset))
            .collect()
    }
}

fn script_char(ch: char, offset: i8) -> char {
    let alphabet = match offset {
        1 => SUPER,
        -1 => SUB,
        _ => return ch,
    };
    DIGITS
        .chars()
        .zip(alphabet.chars())
        .find(|(base, _)| *base == normal(ch))
        .map_or(ch, |(_, shown)| shown)
}

fn context(s: impl Iterator<Item = char>) -> String {
    s.filter(|c| !c.is_whitespace() && !"$_{}*~\\".contains(*c))
        .take(14)
        .collect()
}

fn repair_attached(body: &str, lines: &[ScriptLine]) -> String {
    POWER
        .replace_all(body, |m: &regex::Captures<'_>| {
            let span = m.get(0).unwrap();
            let left = context(body[..span.start()].chars().rev());
            let right = context(body[span.end()..].chars());
            let observed: String = m[1]
                .replace("<sup>", "")
                .replace("</sup>", "")
                .chars()
                .map(normal)
                .collect();
            let mut matches = lines.iter().flat_map(|line| {
                line.powers.iter().filter_map(|&(start, end)| {
                    let value: String = line.ink[start..end]
                        .iter()
                        .map(|(c, _)| normal(*c))
                        .collect();
                    if observed != value {
                        return None;
                    }
                    let before = context(line.ink[..start - 2].iter().rev().map(|&(c, _)| c));
                    let after = context(line.ink[end..].iter().map(|&(c, _)| c));
                    let common = |a: &str, b: &str| {
                        a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count()
                    };
                    let l = common(&left, &before);
                    let r = common(&right, &after);
                    if !(l + r >= 6 && left.starts_with(&before) && right.starts_with(&after)
                        || l >= 4 && r >= 4 && l + r >= 9)
                    {
                        return None;
                    }
                    Some(value)
                })
            });
            let Some(value) = matches.next() else {
                return span.as_str().into();
            };
            if matches.next().is_some() {
                return span.as_str().into();
            }
            let inside_math = body[..span.start()]
                .rsplit('\n')
                .next()
                .unwrap_or("")
                .matches('$')
                .count()
                % 2
                == 1;
            if inside_math {
                format!("10^{{{}}}", value.replace('−', "-"))
            } else {
                format!(
                    "10{}",
                    value.chars().map(|c| script_char(c, 1)).collect::<String>()
                )
            }
        })
        .into_owned()
}

// Match an entire native line. Baseline digits must stay in sequence; every
// remaining digit/sign, including an orphan, must be accounted for by a script.
fn recover_line(line: &ScriptLine, following: &str, orphan: &str) -> Option<(usize, String)> {
    let mut expected: Vec<_> = line
        .ink
        .iter()
        .filter(|(_, offset)| *offset != 0)
        .map(|(ch, _)| normal(*ch))
        .collect();
    let mut found: Vec<_> = orphan
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .map(normal)
        .collect();
    if found.len() > expected.len() {
        return None;
    }
    let mut rest = following;
    let mut math = false;
    let mut sup = false;
    for &(ch, offset) in &line.ink {
        if offset != 0 || ch.is_whitespace() {
            continue;
        }
        loop {
            rest = rest.trim_start_matches([' ', '\t']);
            if let Some(s) = rest.strip_prefix("<sup>") {
                sup = true;
                rest = s;
                continue;
            }
            if let Some(s) = rest.strip_prefix("</sup>") {
                sup = false;
                rest = s;
                continue;
            }
            if let Some(s) = rest.strip_prefix('$') {
                math = !math;
                rest = s;
                continue;
            }
            if ch == '<' && rest.starts_with(r"\<") {
                rest = &rest[1..];
            }
            let glyph = rest.chars().next()?;
            if !sup && ch == glyph {
                rest = &rest[glyph.len_utf8()..];
                break;
            }
            if !DIGITS.contains(normal(glyph)) || found.len() >= expected.len() {
                return None;
            }
            found.push(normal(glyph));
            rest = &rest[glyph.len_utf8()..];
        }
    }
    while found.len() < expected.len() {
        rest = rest.trim_start_matches([' ', '\t']);
        if let Some(s) = rest.strip_prefix("<sup>") {
            sup = true;
            rest = s;
            continue;
        }
        if let Some(s) = rest.strip_prefix("</sup>") {
            sup = false;
            rest = s;
            continue;
        }
        let glyph = rest.chars().next()?;
        if !DIGITS.contains(normal(glyph)) {
            return None;
        }
        found.push(normal(glyph));
        rest = &rest[glyph.len_utf8()..];
    }
    if sup {
        rest = rest.strip_prefix("</sup>")?;
    }
    if math {
        rest = rest.strip_prefix('$')?;
    }
    expected.sort_unstable();
    found.sort_unstable();
    (expected == found).then(|| {
        (
            following.len() - rest.len(),
            line.printed().trim().to_owned(),
        )
    })
}

pub(super) fn has_candidate(body: &str) -> bool {
    body.contains("10") && (POWER.is_match(body) || ORPHAN.is_match(body))
}

pub(super) fn restore(body: &str, physical: &[Vec<Character>]) -> String {
    let lines: Vec<_> = physical
        .iter()
        .filter_map(|l| ScriptLine::read(l))
        .collect();
    if lines.is_empty() {
        return body.into();
    }
    let mut out = String::new();
    let mut end = 0;
    for m in ORPHAN.captures_iter(body) {
        let span = m.get(0).unwrap();
        let before = &body[..span.start()];
        if span.start() < end
            || !(before.is_empty() || before.ends_with("\n\n") || before.ends_with("\r\n\r\n"))
        {
            continue;
        }
        let following = &body[span.end()..];
        let mut matches = lines
            .iter()
            .filter_map(|l| recover_line(l, following, &m[1]));
        let Some((used, printed)) = matches.next() else {
            continue;
        };
        if matches.next().is_some() {
            continue;
        }
        out.push_str(&body[end..span.start()]);
        out.push_str(&printed);
        end = span.end() + used;
        let suffix = &body[end..];
        let trimmed = suffix.trim_start_matches([' ', '\t']);
        if trimmed.starts_with(['.', ',', ';', ':', '!', '?']) {
            end += suffix.len() - trimmed.len();
        }
    }
    out.push_str(&body[end..]);
    repair_attached(&out, &lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(base: &str, exponent: &str, tail: &str) -> Vec<Character> {
        let mut line = Vec::new();
        for (text, y, size) in [(base, 0., 10.), (exponent, 3., 7.), (tail, 0., 10.)] {
            for ch in text.chars() {
                let x = line.len() as f32 * 5.;
                line.push(Character {
                    ch,
                    x,
                    y,
                    size,
                    right: x + 5.,
                });
            }
        }
        line
    }

    #[test]
    fn finds_an_unsigned_exponent_flattened_to_digits() {
        let raw = "Population 107 cells.";
        assert!(has_candidate(raw));
        assert_eq!(
            restore(raw, &[sample("Population 10", "7", " cells.")]),
            "Population 10⁷ cells."
        );
        assert_eq!(restore(raw, &[sample(raw, "", "")]), raw);
    }

    #[test]
    fn requires_matching_position_and_context() {
        let line = sample("Value 10", "+12", " here.");
        assert_eq!(
            restore("Value 10<sup>+</sup>12 here.", std::slice::from_ref(&line)),
            "Value 10⁺¹² here."
        );
        assert_eq!(
            restore("Value $10+12$ here.", std::slice::from_ref(&line)),
            "Value $10^{+12}$ here."
        );
        let unrelated = "Offset 10+12 elsewhere.";
        assert_eq!(restore(unrelated, std::slice::from_ref(&line)), unrelated);
        let raw = "Value 10+12 here.";
        assert_eq!(restore(raw, &[line.clone(), line.clone()]), raw);
        let mut spaced = line;
        for c in &mut spaced[8..] {
            c.x += 8.;
            c.right += 8.;
        }
        assert_eq!(restore(raw, &[spaced]), raw);
        assert_eq!(restore(raw, &[sample(raw, "", "")]), raw);
    }

    #[test]
    fn reconciles_orphan_only_when_all_digits_agree() {
        let line = sample("Limit 10", "−12", " here.");
        assert_eq!(
            restore(
                "12\n\nLimit 10<sup>−</sup> here.",
                std::slice::from_ref(&line)
            ),
            "Limit 10⁻¹² here."
        );
        let wrong = "13\n\nLimit 10<sup>−</sup> here.";
        assert_eq!(restore(wrong, &[line]), wrong);
    }
}
