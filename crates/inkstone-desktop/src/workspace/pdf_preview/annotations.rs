//! Text annotations are anchored to the page's UTF-8 text layer.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{BufReader, ErrorKind},
    ops::Range,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Style {
    Highlight,
    Underline,
    Area(super::Area),
    PageText(super::Area),
    Ink(super::Area),
}

impl Style {
    pub(super) fn location(self) -> Option<super::Area> {
        match self {
            Self::Area(a) | Self::PageText(a) | Self::Ink(a) => Some(a),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Color {
    Yellow,
    Green,
    Pink,
}

impl Color {
    pub(super) fn rgb(self) -> u32 {
        match self {
            Self::Yellow => 0xe9b517,
            Self::Green => 0x38aa73,
            Self::Pink => 0xe96799,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Mark {
    pub page: i32,
    pub bytes: Range<usize>,
    pub quote: String,
    pub style: Style,
    pub color: Color,
    pub comment: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strokes: Vec<Vec<super::pen::Sample>>,
}

impl Mark {
    pub(super) fn same_target(&self, other: &Mark) -> bool {
        self.page == other.page
            && match (self.style, other.style) {
                (Style::Ink(_), Style::Ink(_)) => self.strokes == other.strokes,
                (Style::Area(a), Style::Area(b)) | (Style::PageText(a), Style::PageText(b)) => {
                    a == b
                }
                (a, b) if a.location().is_some() || b.location().is_some() => false,
                _ => self.bytes == other.bytes && self.quote == other.quote,
            }
    }
}

pub(super) struct Store {
    pdf: PathBuf,
    marks: PathBuf,
}

impl Store {
    pub fn new(pdf: &Path) -> Self {
        Self {
            pdf: pdf.to_owned(),
            marks: inkstone_core::properties::annotations(pdf),
        }
    }

    // Vault moves lock the original file exclusively until all sidecars move.
    // A stale reader must not recreate orphan records at the former path.
    fn guard_source(&self) -> Result<File> {
        let pdf = File::open(&self.pdf)?;
        pdf.try_lock_shared()?;
        Ok(pdf)
    }

    pub(super) fn position(&self) -> super::Position {
        File::open(inkstone_core::properties::reading_position(&self.pdf))
            .ok()
            .and_then(|f| serde_json::from_reader::<_, super::Position>(BufReader::new(f)).ok())
            .filter(|p| p.page >= 0 && (0.25..=4.).contains(&p.zoom))
            .unwrap_or_default()
    }

    pub(super) fn save_position(&self, position: &super::Position) -> Result<()> {
        let _source = self.guard_source()?;
        let mut temp = tempfile::Builder::new()
            .prefix(".inkstone-")
            .tempfile_in(self.marks.parent().unwrap())?;
        serde_json::to_writer(temp.as_file_mut(), position)?;
        temp.persist(inkstone_core::properties::reading_position(&self.pdf))?;
        Ok(())
    }

    pub fn read(&self) -> Result<Vec<Mark>> {
        match File::open(&self.marks) {
            Ok(file) => Ok(serde_json::from_reader(BufReader::new(file))?),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn change(&self, original: Option<&Mark>, replacement: Option<Mark>) -> Result<Vec<Mark>> {
        let _source = self.guard_source()?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.marks.with_extension("lock"))?;
        lock.try_lock()?;
        let mut marks = self.read()?;
        if let Some(old) = original {
            let index = marks
                .iter()
                .position(|m| m == old)
                .ok_or_else(|| anyhow::anyhow!("标记已在其他窗口更改，请重新打开 PDF"))?;
            marks.remove(index);
        }
        if let Some(mark) = replacement {
            ensure!(
                !marks.iter().any(|m| m.same_target(&mark)),
                "该选区已有标记，请点击页内标记"
            );
            marks.push(mark);
            marks.sort_by_key(|m| (m.page, m.bytes.start, m.bytes.end));
        }
        let mut temp = tempfile::Builder::new()
            .prefix(".inkstone-")
            .tempfile_in(self.marks.parent().unwrap())?;
        serde_json::to_writer(temp.as_file_mut(), &marks)?;
        temp.as_file().sync_all()?;
        temp.persist(&self.marks)?;
        Ok(marks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn merge_changes_and_preserve_unreadable_data() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::new(&folder.path().join("论文.pdf"));
        std::fs::write(&store.pdf, "pdf").unwrap();
        let a = Mark {
            page: 0,
            bytes: 0..3,
            quote: "文".into(),
            strokes: Vec::new(),
            style: Style::Underline,
            color: Color::Pink,
            comment: "备注".into(),
        };
        let b = Mark {
            page: 1,
            ..a.clone()
        };
        let moving = File::open(&store.pdf).unwrap();
        moving.try_lock().unwrap();
        assert!(store.change(None, Some(a.clone())).is_err());
        assert!(store.save_position(&Default::default()).is_err());
        moving.unlock().unwrap();
        store.change(None, Some(a.clone())).unwrap();
        store.change(None, Some(b.clone())).unwrap();
        store.change(Some(&a), None).unwrap();
        assert_eq!(store.read().unwrap(), vec![b]);
        assert!(store.change(Some(&a), None).is_err());
        std::fs::write(&store.marks, "{").unwrap();
        assert!(store.change(None, Some(a)).is_err());
        assert_eq!(std::fs::read(&store.marks).unwrap(), b"{");
    }
}
