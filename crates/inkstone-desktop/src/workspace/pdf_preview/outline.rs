use super::*;

#[derive(Default)]
pub(in crate::workspace) struct PdfOutline {
    pub(in crate::workspace) headings: Vec<inkstone_core::index::Heading>,
    pages: Vec<Option<i32>>,
}

pub(super) fn read_outline(doc: &PdfDocument<'_>) -> PdfOutline {
    let count = doc.pages().len();
    let bookmarks = doc.bookmarks();
    let mut levels = std::collections::HashMap::new();
    let mut outline = PdfOutline::default();
    for bookmark in bookmarks.iter() {
        let level = bookmark
            .parent()
            .and_then(|p| levels.get(&p).copied())
            .unwrap_or(1u8);
        let Some(title) = bookmark.title().filter(|t| !t.trim().is_empty()) else {
            levels.insert(bookmark, level);
            continue;
        };
        let page = bookmark
            .destination()
            .and_then(|d| d.page_index().ok())
            .or_else(|| {
                bookmark
                    .action()?
                    .as_local_destination_action()?
                    .destination()
                    .ok()?
                    .page_index()
                    .ok()
            })
            .filter(|index| (0..count).contains(index));
        levels.insert(bookmark, level.saturating_add(1));
        outline.headings.push(inkstone_core::index::Heading {
            level,
            title,
            offset: outline.pages.len(),
        });
        outline.pages.push(page);
    }
    outline
}

impl Reader {
    pub(in crate::workspace) fn request_outline(&mut self) {
        if !self.outline_requested {
            self.outline_requested = true;
            let _ = self.requests.send(Command::Outline);
        }
    }

    pub(in crate::workspace) fn outline(&self) -> Option<&PdfOutline> {
        self.outline.as_ref()
    }

    pub(in crate::workspace) fn outline_page(&self, index: usize) -> Option<i32> {
        self.outline()?.pages.get(index).copied().flatten()
    }
}
