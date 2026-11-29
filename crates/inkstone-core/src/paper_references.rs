//! Restore paragraph boundaries lost when adjacent bibliography entries share a PDF text block.
use regex::Regex;
use std::sync::LazyLock;

static AUTHORS_YEAR: LazyLock<Regex> = LazyLock::new(|| {
    // Match through the year so a coauthor cannot start a second match.
    let surname = r"\p{Lu}[\p{L}\p{M}’'˙-]*";
    let initials = r"\p{Lu}(?:-?\p{Lu}){0,5}";
    Regex::new(&format!(
        r"\b{surname} {initials}(?:, (?:[\p{{L}}’'˙-]+ )*{surname},? {initials})*(?: et al\.?)? \((?:18|19|20)[0-9]{{2}}[a-z]?\)"
    )).unwrap()
});

/// Also applied at read time for attachments written by older versions.
pub fn format_references(markdown: &str) -> String {
    let mut output = String::with_capacity(markdown.len());
    let mut offset = 0;
    for (span, replacement) in reference_edits(markdown) {
        output.push_str(&markdown[offset..span.start]);
        output.push_str(replacement);
        offset = span.end;
    }
    output.push_str(&markdown[offset..]);
    output
}

pub(crate) fn reference_edits(markdown: &str) -> Vec<(std::ops::Range<usize>, &'static str)> {
    let mut edits = Vec::new();
    let mut offset = 0;
    let mut in_references = false;
    for line in markdown.split_inclusive('\n') {
        let base = offset;
        offset += line.len();
        let title = line.trim().trim_start_matches('#').trim().trim_matches('*');
        if ["references", "bibliography", "参考文献"]
            .iter()
            .any(|name| title.eq_ignore_ascii_case(name))
        {
            in_references = true;
        } else if line.trim_start().starts_with('#') || line.starts_with("**Publisher's Note") {
            in_references = false;
        }
        if !in_references {
            continue;
        }
        for (start, _) in line.match_indices("https://doi. org/") {
            let space = base + start + "https://doi.".len();
            edits.push((space..space + 1, ""));
        }
        let mut entries = AUTHORS_YEAR.find_iter(line);
        if let Some(first) = entries.next() {
            let mut previous_end = first.end();
            for entry in entries {
                let before = &line[previous_end..entry.start()];
                if !before.ends_with(' ') {
                    continue;
                }
                // A URL terminates the previous citation and establishes the start of
                // a multiword family name, even if only its final word matched above.
                let mut boundary = entry.start();
                if let Some(url) = before.rfind("https://") {
                    let host = if before[url..].starts_with("https://doi. org/") {
                        "https://doi. org/".len()
                    } else {
                        0
                    };
                    let tail = &before[url + host..];
                    if let Some(space) = tail.find(' ') {
                        let prefix = &tail[space..];
                        if prefix
                            .chars()
                            .all(|c| c.is_alphabetic() || matches!(c, ' ' | '-' | '’'))
                        {
                            boundary = previous_end + url + host + space + 1;
                        }
                    }
                }
                let space = line[..boundary].trim_end().len();
                edits.push((base + space..base + boundary, "\n\n"));
                previous_end = entry.end();
            }
        }
    }
    edits.sort_by_key(|(span, _)| span.start);
    edits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_merged_author_year_entries_only_inside_the_bibliography() {
        let merged = "Adrian RJ (2007) Article. https://doi. org/10.1234/one De Roo F, Mauder M (2018) Book. Springer, New York Schmidt H, Schumann U (1989) Article.";
        let source = format!("{merged}\n\n## References\n\n{merged}\n\n## Appendix\n{merged}");
        let expected = format!(
            "{merged}\n\n## References\n\nAdrian RJ (2007) Article. https://doi.org/10.1234/one\n\nDe Roo F, Mauder M (2018) Book. Springer, New York\n\nSchmidt H, Schumann U (1989) Article.\n\n## Appendix\n{merged}"
        );
        assert_eq!(format_references(&source), expected);
        assert_eq!(format_references(&expected), expected);
    }
}
