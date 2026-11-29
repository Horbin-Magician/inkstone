use anyhow::Result;
use regex::Regex;
use std::{collections::HashMap, sync::LazyLock};
static COMMAND: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\([A-Za-z]+)|\\[,!;: ]").unwrap());
fn sequence(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ',' | '′'))
        .collect()
}
fn symbols(s: &str) -> String {
    const NAMES: &str = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega varsigma varepsilon varphi vartheta varpi varrho prime";
    let plain = COMMAND.replace_all(s, |c: &regex::Captures| {
        let name = c.get(1).map_or("", |m| m.as_str());
        let glyph = NAMES
            .split_whitespace()
            .zip("αβγδεζηθικλμνξοπρστυφχψωςεφϑϖϱ′".chars())
            .find(|(n, _)| name.eq_ignore_ascii_case(n));
        glyph
            .map(|(_, ch)| {
                if name.starts_with(char::is_uppercase) {
                    ch.to_uppercase().collect()
                } else {
                    ch.to_string()
                }
            })
            .unwrap_or_default()
    });
    sequence(&plain.replace('\'', "′"))
}
fn counts(s: &str) -> HashMap<char, usize> {
    let mut c = HashMap::new();
    for v in s.chars() {
        *c.entry(v).or_default() += 1;
    }
    c
}
fn operators(mut latex: String, source: &str) -> String {
    for name in [
        "exp", "log", "ln", "sin", "cos", "tan", "sinh", "cosh", "tanh",
    ] {
        if !source.contains(name) {
            continue;
        }
        let source_call = Regex::new(&format!(r"(?:^|[^a-zA-Z]){name}\s*\(")).unwrap();
        if source_call.is_match(source) {
            let letters = name
                .chars()
                .map(|c| c.to_string())
                .collect::<Vec<_>>()
                .join(r"\s+");
            let re = Regex::new(&format!(r"(^|[^a-zA-Z\\]){letters}(\s*\()")).unwrap();
            latex = re
                .replace_all(&latex, format!("${{1}}\\{name}${{2}}"))
                .into_owned();
        }
    }
    latex
}
fn key(s: &str) -> Vec<&str> {
    static TOKENS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\\[A-Za-z]+|\\.|[^\s]").unwrap());
    TOKENS
        .find_iter(s)
        .map(|m| m.as_str())
        .filter(|s| !matches!(*s, r"\," | r"\!" | r"\;" | r"\:" | "\\ "))
        .collect()
}
pub fn recognize(source: &str, mut read: impl FnMut(f32) -> Result<String>) -> Result<String> {
    let mut at = |scale| read(scale).map(|s| operators(s, source));
    let first = at(1.)?;
    let native = sequence(source);
    let evidence = counts(&native);
    let before = symbols(&first);
    let original = counts(&before);
    let native_count = |c: &char| *evidence.get(c).unwrap_or(&0);
    if native.chars().count() < 4
        || !original.iter().any(|(c, &v)| v > native_count(c))
        || original
            .iter()
            .map(|(c, &v)| v.min(native_count(c)))
            .sum::<usize>()
            * 10
            < before.chars().count() * 6
    {
        return Ok(first);
    }
    let second = at(4. / 3.)?;
    let after = symbols(&second);
    let revised = counts(&after);
    if before == after
        || after.is_empty()
        || original.keys().chain(revised.keys()).any(|c| {
            revised
                .get(c)
                .copied()
                .unwrap_or(0)
                .abs_diff(native_count(c))
                > original
                    .get(c)
                    .copied()
                    .unwrap_or(0)
                    .abs_diff(native_count(c))
        })
    {
        return Ok(first);
    }
    let letters: Vec<_> = after.chars().collect();
    for op in similar::TextDiff::from_chars(&before, &after).ops() {
        if op.tag() == similar::DiffTag::Equal {
            continue;
        }
        let r = op.new_range();
        let left = r.start.saturating_sub(2);
        let right = (r.end + 2).min(letters.len());
        let supported = |s: &[char]| s.len() >= 3 && native.contains(&s.iter().collect::<String>());
        if !(if r.is_empty() {
            supported(&letters[left..right])
        } else {
            supported(&letters[left..r.end]) || supported(&letters[r.start..right])
        }) {
            return Ok(first);
        }
    }
    Ok(if key(&second) == key(&at(5. / 6.)?) {
        second
    } else {
        first
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(source: &str, readings: &[&str]) -> String {
        let mut readings = readings.iter();
        recognize(source, |_| Ok(readings.next().unwrap().to_string())).unwrap()
    }
    #[test]
    fn retry_needs_text_evidence_and_matching_structure() {
        let first = r"g(t,\,\varsigma)=\Gamma(t)";
        let revised = r"g(t,\,z)=\Gamma(t)";
        assert_eq!(run("g(t,z)�(t)", &[first, revised, revised]), revised);
        let original = r"g(t,\xi)=a^2";
        assert_eq!(
            run("g(t,z)=a2", &[original, "g(t,z)=a^2", "g(t,z)=a_2"]),
            original
        );
        for source in ["", "f(x,y)=2"] {
            assert_eq!(run(source, &["f(x,y)=2"]), "f(x,y)=2");
        }
    }
}
