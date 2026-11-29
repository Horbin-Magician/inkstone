//! Presentation of a parsed paper. Keep verification scans in the attachment.
use regex::Regex;
use std::sync::LazyLock;

pub(super) fn reading_text(source: &str) -> String {
    static SCAN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^!\[原式 · 第 [0-9]+ 页\]\(data:image/[^;\n]+;base64,[A-Za-z0-9+/=]+\)\r?(?:\n|$)").unwrap()
    });
    inkstone_pdf::format_references(&SCAN.replace_all(source, ""))
}
