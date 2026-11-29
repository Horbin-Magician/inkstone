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
