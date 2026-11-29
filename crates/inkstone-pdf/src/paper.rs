//! Remove running matter using the page boundaries emitted by Xberg.
use regex::Regex;
use std::{collections::HashMap, sync::LazyLock};

pub(super) static MARKER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^<!-- PAGE ([0-9]+) -->\r?$").unwrap());
static FOLIO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bpage [0-9]+ of [0-9]+\b|第\s*[0-9]+\s*页(?:\s*[，,/]?\s*共\s*[0-9]+\s*页)?")
        .unwrap()
});

fn margin_candidate(line: &str) -> bool {
    let plain = line.trim_matches('*');
    !plain.is_empty()
        && plain.chars().count() <= 100
        && plain.starts_with(char::is_alphanumeric)
        && !plain.contains(['|', '$', '`', '[', '<'])
        && !plain.ends_with(['。', '!', '?', ':', '：'])
}

pub(super) fn clean_pages(markdown: &str, source_footers: &[String]) -> String {
    let mut repeated = HashMap::new();
    for footer in source_footers {
        if !footer.is_empty() {
            *repeated.entry(footer.as_str()).or_insert(0) += 1;
        }
    }
    let Some(first_marker) = MARKER.find(markdown) else {
        return markdown.to_owned();
    };
    let pages: Vec<_> = MARKER
        .split(markdown)
        .skip(1)
        .map(|page| page.trim_matches(['\r', '\n']).lines().collect::<Vec<_>>())
        .collect();
    let mut headers = HashMap::new();
    let mut footers = HashMap::new();
    let mut numbered_headers = HashMap::new();
    let mut trailing_folios = HashMap::new();
    for page in pages.iter().skip(1) {
        if let Some(&first) = page.first().filter(|line| margin_candidate(line)) {
            *headers.entry(first).or_insert(0) += 1;
        }
        if let Some(&last) = page.last().filter(|line| margin_candidate(line)) {
            *footers.entry(last).or_insert(0) += 1;
        }
        for line in page.iter().filter(|line| !line.is_empty()).take(2) {
            if let Some(m) = FOLIO.find(line) {
                let label = line[m.end()..].trim_start();
                if m.end() == line.len() && margin_candidate(line[..m.start()].trim_end()) {
                    *trailing_folios
                        .entry(line[..m.start()].trim_end())
                        .or_insert(0) += 1;
                }
                if m.start() == 0 && margin_candidate(label) {
                    *numbered_headers.entry(label).or_insert(0) += 1;
                }
            }
        }
    }

    let mut output = Vec::new();
    let prefix = &markdown[..first_marker.start()];
    if !prefix.trim().is_empty() {
        output.push(prefix.trim_end().to_owned());
    }
    for (index, page) in pages.iter().enumerate() {
        let mut kept = Vec::new();
        let mut at_top = true;
        for (i, &line) in page.iter().enumerate() {
            if line.is_empty() && at_top {
                continue;
            }
            let at_bottom = i + 1 == page.len();
            let repeated_header = |s: &str| headers.get(s).copied().unwrap_or(0) >= 3;
            if (index > 0 && at_top && repeated_header(line))
                || (at_bottom && footers.get(line).copied().unwrap_or(0) >= 3)
                || (at_bottom
                    && source_footers.get(index).is_some_and(|s| s == line)
                    && repeated.get(line).copied().unwrap_or(0) >= 3)
                || ((at_top || at_bottom)
                    && line.trim_matches('*').parse::<usize>() == Ok(index + 1))
            {
                continue;
            }
            let mut content = line;
            if (at_top || at_bottom)
                && let Some(m) = FOLIO.find(line)
            {
                let before = line[..m.start()].trim_end();
                let after = line[m.end()..].trim_start();
                if after.is_empty()
                    && (before.is_empty()
                        || (at_top && trailing_folios.get(before).copied().unwrap_or(0) >= 2))
                {
                    continue;
                }
                if at_top
                    && before.is_empty()
                    && let Some(label) = numbered_headers
                        .iter()
                        .filter(|(label, count)| {
                            **count >= 2
                                && after.strip_prefix(**label).is_some_and(|rest| {
                                    rest.is_empty() || rest.starts_with(char::is_whitespace)
                                })
                        })
                        .map(|(&label, _)| label)
                        .max_by_key(|label| label.len())
                {
                    content = after[label.len()..].trim_start();
                }
            }
            if !content.is_empty() {
                at_top = false;
            }
            kept.push(content);
        }
        let body = kept.join("\n");
        if !body.trim().is_empty() {
            output.push(body.trim_matches('\n').to_owned());
        }
    }
    output.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_a_repeated_printed_footer_only_at_its_page_boundary() {
        let input =
            "<!-- PAGE 1 -->\nWord\n\n123\n<!-- PAGE 2 -->\n123\n\nBody\n<!-- PAGE 3 -->\nText";
        let footers = vec!["123".to_owned(); 3];
        assert_eq!(clean_pages(input, &footers), "Word\n\n123\n\nBody\n\nText");
    }

    #[test]
    fn removes_alternating_running_heads_without_losing_joined_prose() {
        let input = "<!-- PAGE 1 -->\n\n# Study\n\n1\n\n<!-- PAGE 2 -->\n**37**\n\nPage 2 of 7 Li et al.\n\nMethods\n\n<!-- PAGE 3 -->\nShort title Page 3 of 7\n\n**37**\n\n| A | B |\n\n<!-- PAGE 4 -->\n**37**\n\nPage 4 of 7 Li et al.\n\n$$\nx=2\n$$\n\n<!-- PAGE 5 -->\nShort title Page 5 of 7\n\n**37**\n\n![](image_1.png)\n\n<!-- PAGE 6 -->\n**37**\n\nPage 6 of 7 Li et al. continued prose.\n\n<!-- PAGE 7 -->\n第 7 页，共 7 页\n\nReferences";
        assert_eq!(
            clean_pages(input, &[]),
            "# Study\n\nMethods\n\n| A | B |\n\n$$\nx=2\n$$\n\n![](image_1.png)\n\ncontinued prose.\n\nReferences"
        );
    }

    #[test]
    fn keeps_page_mentions_and_markdown_indentation() {
        let input = "<!-- PAGE 1 -->\r\nPage 2 of 3 contains results.\r\n\r\n    sample code\r\n";
        assert_eq!(
            clean_pages(input, &[]),
            "Page 2 of 3 contains results.\n\n    sample code"
        );
    }
}
