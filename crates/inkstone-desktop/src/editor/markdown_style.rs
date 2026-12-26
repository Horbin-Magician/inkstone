//! Shared typography and colors for Markdown text, live objects and reading.

use super::*;
use gpui_base::{input::LineTypography, text::TextViewStyle};
use std::ops::Range;

#[derive(Clone, Copy)]
pub(super) struct Colors {
    pub body: Hsla,
    pub heading: Hsla,
    pub muted: Hsla,
    pub link: Hsla,
    pub divider: Hsla,
    surface: Hsla,
    pub inline_code: HighlightStyle,
}

pub(super) fn colors(light: bool) -> Colors {
    let ink = |day, night| rgb(if light { day } else { night }).into();
    Colors {
        body: ink(0x30343b, 0xd6d9de),
        heading: ink(0x171b21, 0xf3f5f8),
        muted: ink(0x596574, 0xa9b4c0),
        link: ink(0x1663b9, 0x79b5ff),
        divider: ink(0xdce2e9, 0x343c46),
        surface: ink(0xf4f6f9, 0x1a1e24),
        inline_code: HighlightStyle {
            color: Some(ink(0x304f70, 0xc0dcfa)),
            background_color: Some(ink(0xecf1f7, 0x202a36)),
            ..Default::default()
        },
    }
}

impl Colors {
    pub fn task_checkbox(self, font_size: f32) -> StyleRefinement {
        StyleRefinement::default()
            .size(px(font_size))
            .rounded(px(font_size * 0.25))
            .border_color(self.muted)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Heading {
    pub scale: f32,
    pub weight: FontWeight,
    leading: f32,
}

pub(super) fn heading(level: u8) -> Heading {
    let i = usize::from(level.saturating_sub(1)).min(5);
    Heading {
        scale: markdown::HEADING_SCALES[i],
        weight: match i {
            0 => FontWeight::BOLD,
            5 => FontWeight::MEDIUM,
            _ => FontWeight::SEMIBOLD,
        },
        leading: [1.3, 1.35, 1.4, 1.45, 1.5, 1.5][i],
    }
}

impl Heading {
    fn line_height(self, line_spacing: f32) -> f32 {
        // Keep titles tighter than prose, with room for CJK at minimum spacing.
        (self.leading * line_spacing / 1.5).max(1.2)
    }

    pub fn live_line(self, anchor: Range<usize>, line_spacing: f32) -> LineTypography {
        // The editor scales a body row, while TextView scales the heading's own font.
        LineTypography::new(
            anchor,
            self.scale,
            self.scale * self.line_height(line_spacing) / line_spacing,
        )
        .with_font_weight(self.weight)
    }
}

pub(super) fn text_view(font_size: f32, line_spacing: f32, light: bool, cx: &App) -> TextViewStyle {
    let ink = colors(light);
    let palette = crate::theme::palette(light);
    let mut table = StyleRefinement::default()
        .bg(palette.background)
        .border_0()
        .border_b_1();
    // Let wide tables scroll when even their wrapped columns cannot fit the pane.
    table.overflow.x = Some(Overflow::Scroll);
    TextViewStyle::from_theme(&gpui_base::Theme::global(cx))
        .with_dark(!light)
        .with_foreground(ink.body)
        .with_muted_foreground(ink.muted)
        .with_link(ink.link)
        .with_mark_background(palette.highlight.into())
        .with_inline_code(ink.inline_code)
        .with_heading(move |level| {
            let title = heading(level);
            let (above, below) = match level {
                1 => (0.25, 0.875),
                2 => (0.5, 0.625),
                _ => (0.25, 0.375),
            };
            StyleRefinement::default()
                .text_color(ink.heading)
                .text_size(px(font_size * title.scale))
                .font_weight(title.weight)
                .line_height(relative(title.line_height(line_spacing)))
                .pt(px(font_size * above))
                .pb(px(font_size * below))
        })
        .with_code_background(ink.surface)
        .with_code_block(code_blocks::style(font_size))
        .with_border(ink.divider)
        .with_task_checkbox(ink.task_checkbox(font_size))
        .with_completed_task(
            StyleRefinement::default()
                .text_color(ink.muted)
                .line_through(),
        )
        .with_table(table)
        .with_table_cell(
            StyleRefinement::default()
                .text_size(px(font_size))
                .px(px(8.))
                .py(px(font_size * 0.375))
                .border_r_0(),
        )
        .with_table_head(
            StyleRefinement::default()
                .bg(ink.surface)
                .text_color(ink.heading)
                .font_weight(FontWeight::SEMIBOLD),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[gpui::test]
    fn reading_and_live_headings_share_metrics_at_all_levels(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let source = "# 一\n## 二\n### 三\n#### 四\n##### 五\n###### 六\n正文";
        let handle = cx.add_window(|w, cx| EditorPane::new(source, w, cx));
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.simulate_resize(size(px(800.), px(720.)));
        for (font, spacing) in [(16., 1.5), (24., 1.), (12., 3.)] {
            handle
                .update(&mut visual, |pane, _, cx| {
                    pane.font_size = font;
                    pane.line_spacing = spacing;
                    pane.set_heading_numbering(true, cx);
                    cx.notify();
                })
                .unwrap();
            for _ in 0..4 {
                visual.run_until_parked();
                visual.update(|w, cx| w.draw(cx).clear(cx));
            }
            handle
                .update(&mut visual, |pane, window, cx| {
                    let reading = text_view(font, spacing, pane.light, cx);
                    let editor = pane.editor.read(cx);
                    assert_eq!(pane.parsed.headings.len(), 6);
                    let mut previous = px(f32::INFINITY);
                    for h in &pane.parsed.headings {
                        let mut style = TextStyle::default();
                        style.refine(&reading.heading(h.level).text);
                        let size = style.font_size.to_pixels(window.rem_size());
                        assert!(size < previous && size >= px(font));
                        previous = size;
                        let row = editor.range_to_bounds(&(h.offset..h.offset)).unwrap();
                        let expected = style.line_height_in_pixels(window.rem_size());
                        assert!(
                            (row.size.height - expected).abs() < px(1.),
                            "h{} at {spacing}",
                            h.level
                        );
                        assert!(row.size.height >= size);
                    }
                    assert_eq!(editor.value().as_ref(), source);
                })
                .unwrap();
        }
    }
}
