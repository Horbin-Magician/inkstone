//! Physical text lines, split at line breaks and at gaps between columns.
use pdfium_render::prelude::*;

#[derive(Clone, Copy)]
pub(super) struct Character {
    pub ch: char,
    pub x: f32,
    pub y: f32,
    pub right: f32,
    pub size: f32,
}

impl Character {
    pub fn script_offset(self, base: Self) -> i8 {
        let offset = (self.y - base.y) / base.size;
        if self.size > base.size * 0.93 || self.size < base.size * 0.42 {
            return 0;
        }
        if (0.10..0.85).contains(&offset) {
            1
        } else if (-0.65..-0.09).contains(&offset) {
            -1
        } else {
            0
        }
    }
}

pub(super) fn lines(text: &PdfPageText) -> Vec<Vec<Character>> {
    let mut lines = Vec::new();
    let mut line: Vec<Character> = Vec::new();
    let mut last_ink: Option<Character> = None;
    for glyph in text.chars().iter() {
        let Some(ch) = glyph.unicode_char() else {
            continue;
        };
        let Ok((x, y)) = glyph.origin() else { continue };
        let size = glyph.scaled_font_size().value;
        if matches!(ch, '\r' | '\n')
            || !ch.is_whitespace()
                && last_ink.is_some_and(|prev| {
                    x.value - prev.right > 1.5 * prev.size.max(size)
                        || prev.x - x.value > size
                        || (prev.y - y.value).abs() > prev.size.max(size)
                })
        {
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            last_ink = None;
        }
        if matches!(ch, '\r' | '\n') {
            continue;
        }
        let c = Character {
            ch,
            x: x.value,
            y: y.value,
            right: glyph.loose_bounds().map_or(x.value, |b| b.right().value),
            size,
        };
        if !ch.is_whitespace() {
            last_ink = Some(c);
        }
        line.push(c);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}
