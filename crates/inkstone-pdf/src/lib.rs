//! PDF document access and conversion.
use pdfium_render::prelude::{PdfDocument, Pdfium};
use std::{path::Path, sync::OnceLock};

pub fn open_pdf(path: &Path) -> Result<PdfDocument<'static>, String> {
    static ENGINE: OnceLock<Result<Pdfium, String>> = OnceLock::new();
    let engine = ENGINE.get_or_init(|| {
        let library = std::env::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name(Pdfium::pdfium_platform_library_name());
        Pdfium::bind_to_library(library)
            .map(Pdfium::new)
            .map_err(|e| format!("无法加载 PDF 阅读引擎：{e}"))
    });
    engine.as_ref().map_err(Clone::clone).and_then(|pdf| {
        pdf.load_pdf_from_file(path, None)
            .map_err(|e| format!("无法打开 PDF：{e}"))
    })
}

mod document;
mod inline_math;
pub use document::ParsedDocument;
mod font_encoding;
mod formula;
mod paper;
mod reflow;
pub use inkstone_core::paper_references::format_references;
mod superscript;
pub mod xberg;

pub struct ParseOptions {
    pub layout: bool,
    pub tables: bool,
    pub ocr: bool,
    pub formulas: bool,
}

#[derive(Clone, Copy)]
pub enum Stage {
    PrepareEngine,
    RecognizeFormulas,
    ExtractDocument,
}

/// Convert a PDF into Markdown with asset links relative to a fresh staging directory.
pub fn convert(
    source: &Path,
    components: &Path,
    staged: &Path,
    options: &ParseOptions,
    title: Option<&str>,
    stage: impl Fn(Stage) -> anyhow::Result<()>,
    check: impl Fn() -> anyhow::Result<()>,
) -> anyhow::Result<ParsedDocument> {
    stage(Stage::PrepareEngine)?;
    xberg::install(components, &check)?;
    let records = if options.formulas {
        stage(Stage::RecognizeFormulas)?;
        formula::recognize(components, source, staged, &check)?
    } else {
        Vec::new()
    };
    let marked = staged.join("marked.pdf");
    let input = if records.is_empty() { source } else { &marked };
    stage(Stage::ExtractDocument)?;
    let body = xberg::extract(components, input, options, staged, &check)?;
    let encodings = font_encoding::FontEncodings::new(source);
    let body = superscript::restore(&body, source, &encodings, &check)?;
    let body = reflow::restore(&body, source, &encodings, &check)?;
    let body = formula::insert(body, &records);
    anyhow::ensure!(
        !body.trim().is_empty(),
        "未提取到正文，请检查 PDF 或启用中文扫描识别"
    );
    let body = match title {
        Some(title) => restore_paper_title(title, body),
        None => body,
    };
    ParsedDocument::from_markdown(format_references(&body), staged, check)
}

// Join a line-wrapped title only when the local paper record confirms every word.
fn restore_paper_title(title: &str, mut markdown: String) -> String {
    let mut offset = 0;
    let mut start = None;
    let mut joined = String::new();
    for line in markdown.split_inclusive('\n') {
        let text = line.trim_end();
        if let Some(part) = text.strip_prefix("# ").or_else(|| text.strip_prefix("## ")) {
            let first = *start.get_or_insert(offset);
            if !joined.is_empty() {
                joined.push(' ');
            }
            joined.push_str(part);
            if joined.split_whitespace().eq(title.split_whitespace()) {
                markdown.replace_range(first..offset + text.len(), &format!("# {joined}"));
                break;
            }
        } else if start.is_some() && !text.is_empty() {
            break;
        }
        offset += line.len();
    }
    markdown
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn join_matching_title() {
        assert_eq!(
            restore_paper_title("A long title", "# A long\n\n# title\n\nBody".into()),
            "# A long title\n\nBody"
        );
        assert_eq!(
            restore_paper_title(
                "A long title",
                "Journal\n\n## A long\n\n## title\n\n## Abstract".into()
            ),
            "Journal\n\n# A long title\n\n## Abstract"
        );
        let other = "# First chapter\n\n# Second chapter";
        assert_eq!(restore_paper_title("A long title", other.into()), other);
    }
}
