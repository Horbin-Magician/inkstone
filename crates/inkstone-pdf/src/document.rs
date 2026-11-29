use anyhow::Result;
use std::{ops::Range, path::Path, sync::LazyLock};

/// Markdown and its references to extracted images in the staging directory.
pub struct ParsedDocument {
    markdown: String,
    targets: Vec<Range<usize>>,
}

impl ParsedDocument {
    pub fn from_markdown(
        markdown: String,
        staged: &Path,
        check: impl Fn() -> Result<()>,
    ) -> Result<Self> {
        static FIGURE: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r"(?m)^(!\[\]|\[原式 · 第 [0-9]+ 页\])\(((?:image|formula)_[0-9]+\.(?:png|jpe?g|webp|gif|bmp|tiff?))\)\r?$")
            .unwrap()
        });

        let mut targets = Vec::new();
        for image in FIGURE.captures_iter(&markdown) {
            check()?;
            let target = image.get(2).unwrap();
            if staged.join(target.as_str()).is_file() {
                targets.push(target.range());
            }
        }
        Ok(Self { markdown, targets })
    }

    pub fn markdown(&self) -> &str {
        &self.markdown
    }

    /// Each range identifies a link destination in the Markdown, in source order.
    pub fn figures(&self) -> impl ExactSizeIterator<Item = (Range<usize>, &str)> {
        self.targets
            .iter()
            .map(|r| (r.clone(), &self.markdown[r.clone()]))
    }

    pub fn into_markdown(self) -> String {
        self.markdown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_existing_figures_and_formula_images_in_source_order() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["image_1.png", "formula_2.png"] {
            std::fs::write(dir.path().join(name), []).unwrap();
        }
        let body = "图\n![](image_1.png)\r\n[原式 · 第 2 页](formula_2.png)\n![](missing.png)\n![](image_9.png)\n![](../image_1.png)\n![](image_1.png)";
        let doc = ParsedDocument::from_markdown(body.into(), dir.path(), || Ok(())).unwrap();
        let names: Vec<_> = doc
            .figures()
            .map(|(range, name)| {
                assert_eq!(&body[range], name);
                name
            })
            .collect();
        assert_eq!(names, ["image_1.png", "formula_2.png", "image_1.png"]);
    }
}
