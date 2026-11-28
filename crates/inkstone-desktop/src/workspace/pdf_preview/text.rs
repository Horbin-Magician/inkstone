//! Glyph bounds in normalized bitmap coordinates, independent of GPUI zoom and scroll.
use gpui::{Bounds, Pixels, Point, point, px, size};
use pdfium_render::prelude::{PdfPage, PdfRenderConfig};
use std::{collections::VecDeque, ops::Range, sync::Arc};

struct Glyph {
    bytes: Range<usize>,
    rect: Option<[f32; 4]>,
}

#[derive(Default)]
pub(super) struct TextLayer {
    pub(super) text: String,
    glyphs: Vec<Glyph>,
}

#[derive(Default)]
pub(super) struct TextLayerCache {
    pages: VecDeque<(i32, Arc<TextLayer>)>,
}

impl TextLayerCache {
    pub(super) fn get(&mut self, index: i32, page: &PdfPage<'_>) -> Arc<TextLayer> {
        const CAPACITY: usize = 8;
        let layer = if let Some(pos) = self.pages.iter().position(|(key, _)| *key == index) {
            self.pages.remove(pos).unwrap().1
        } else {
            self.pages.truncate(CAPACITY - 1);
            Arc::new(TextLayer::read(page))
        };
        self.pages.push_front((index, layer.clone()));
        layer
    }
}

impl TextLayer {
    fn read(page: &PdfPage<'_>) -> Self {
        // Map through PDFium to preserve intrinsic rotation and crop offsets. A virtual
        // device on each axis gives stable subpixel precision without allocating a bitmap.
        const EXTENT: i32 = 65536;
        let config = PdfRenderConfig::new().set_fixed_size(EXTENT, EXTENT);
        let mut layer = Self::default();
        let Ok(text) = page.text() else { return layer };
        for ch in text.chars().iter() {
            let Some(c) = ch.unicode_char() else { continue };
            let start = layer.text.len();
            layer.text.push(c);
            let rect = ch
                .loose_bounds()
                .or_else(|_| ch.tight_bounds())
                .ok()
                .and_then(|r| {
                    let (x1, y1) = page.points_to_pixels(r.left(), r.top(), &config).ok()?;
                    let (x2, y2) = page.points_to_pixels(r.right(), r.bottom(), &config).ok()?;
                    Some([
                        x1.min(x2) as f32 / EXTENT as f32,
                        y1.min(y2) as f32 / EXTENT as f32,
                        x1.max(x2) as f32 / EXTENT as f32,
                        y1.max(y2) as f32 / EXTENT as f32,
                    ])
                })
                .filter(|r| r[2] > r[0] && r[3] > r[1]);
            layer.glyphs.push(Glyph {
                bytes: start..layer.text.len(),
                rect,
            });
        }
        layer
    }

    pub(super) fn hit(
        &self,
        position: Point<Pixels>,
        bounds: Bounds<Pixels>,
        nearest: bool,
    ) -> Option<Range<usize>> {
        let x = f32::from(position.x - bounds.origin.x) / f32::from(bounds.size.width);
        let y = f32::from(position.y - bounds.origin.y) / f32::from(bounds.size.height);
        let mut best = None;
        let mut distance = f32::INFINITY;
        for glyph in &self.glyphs {
            let Some([l, t, r, b]) = glyph.rect else {
                continue;
            };
            let dx = (x - x.clamp(l, r)) * f32::from(bounds.size.width);
            let dy = (y - y.clamp(t, b)) * f32::from(bounds.size.height);
            let d = dx * dx + dy * dy;
            if d == 0. {
                return Some(glyph.bytes.clone());
            }
            if nearest && d < distance {
                distance = d;
                best = Some(glyph.bytes.clone());
            }
        }
        best
    }

    pub(super) fn boxes(
        &self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
    ) -> impl Iterator<Item = Bounds<Pixels>> + '_ {
        let start = self.glyphs.partition_point(|g| g.bytes.end <= range.start);
        self.glyphs[start..]
            .iter()
            .take_while(move |g| g.bytes.start < range.end)
            .filter_map(move |g| {
                let [l, t, r, b] = g.rect?;
                Some(Bounds::new(
                    bounds.origin + point(bounds.size.width * l, bounds.size.height * t),
                    size(
                        (bounds.size.width * (r - l)).max(px(1.)),
                        (bounds.size.height * (b - t)).max(px(1.)),
                    ),
                ))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdfium_render::prelude::PdfRect;
    use std::path::Path;

    #[test]
    #[ignore = "requires packaged PDFium beside the test executable"]
    fn normalized_glyph_matches_rotated_cropped_raster_at_multiple_widths() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/two-pages.pdf");
        let doc = super::super::open_pdf(&path).unwrap();
        let mut page = doc.pages().get(1).unwrap();
        page.boundaries_mut()
            .set_crop(PdfRect::new_from_values(7., 13., 380., 290.))
            .unwrap();
        let layer = TextLayer::read(&page);
        let rect = layer.glyphs[0].rect.unwrap();
        let text = page.text().unwrap();
        let glyph = text.chars().get(0).unwrap().loose_bounds().unwrap();
        for width in [197, 1379] {
            let config = PdfRenderConfig::new().set_target_width(width);
            let image = page.render_with_config(&config).unwrap();
            let (x1, y1) = page
                .points_to_pixels(glyph.left(), glyph.top(), &config)
                .unwrap();
            let (x2, y2) = page
                .points_to_pixels(glyph.right(), glyph.bottom(), &config)
                .unwrap();
            for (position, extent, expected) in [
                (rect[0], image.width(), x1.min(x2)),
                (rect[1], image.height(), y1.min(y2)),
                (rect[2], image.width(), x1.max(x2)),
                (rect[3], image.height(), y1.max(y2)),
            ] {
                assert!((position * extent as f32 - expected as f32).abs() <= 1.);
            }
        }
    }
}
