use super::*;
use regex::{Regex, RegexBuilder};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Hit {
    pub page: i32,
    pub bytes: Range<usize>,
}

/// Scan one page per worker iteration so navigation and newer queries can interrupt a search.
pub(super) struct Scan {
    pub generation: u64,
    pub hits: Vec<Hit>,
    next_page: i32,
    pattern: Regex,
}

impl Scan {
    pub fn new(generation: u64, query: &str) -> Result<Self, regex::Error> {
        let pattern = RegexBuilder::new(&regex::escape(query))
            .case_insensitive(true)
            .build()?;
        Ok(Self {
            generation,
            hits: Vec::new(),
            next_page: 0,
            pattern,
        })
    }

    pub fn advance(&mut self, document: &PdfDocument<'_>) -> anyhow::Result<bool> {
        if self.next_page < document.pages().len() {
            let page = document.pages().get(self.next_page)?;
            let text = page.text()?;
            // Use the same PDFium character sequence as the visible page's text layer.
            let content: String = text
                .chars()
                .iter()
                .filter_map(|ch| ch.unicode_char())
                .collect();
            self.hits
                .extend(self.pattern.find_iter(&content).map(|m| Hit {
                    page: self.next_page,
                    bytes: m.range(),
                }));
            self.next_page += 1;
        }
        Ok(self.next_page >= document.pages().len())
    }
}

impl Reader {
    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_open = true;
        self.query.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        cx.notify();
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_open = false;
        self.query
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.search(String::new());
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn search(&mut self, query: String) {
        self.generation += 1;
        self.hits.clear();
        self.reveal = None;
        self.search_status = if query.is_empty() {
            String::new()
        } else {
            "搜索中…".into()
        };
        let _ = self.requests.send(Command::Search(self.generation, query));
    }

    pub(super) fn find_bar(&self, window: &Window, cx: &Context<Self>) -> Div {
        let palette = crate::theme::palette(!Theme::global(cx).is_dark());
        let focused = self.query.read(cx).focus_handle(cx).is_focused(window);
        let status = if self.hits.is_empty() {
            self.search_status.clone()
        } else {
            format!("{} / {}", self.current + 1, self.hits.len())
        };
        div()
            .key_context("PdfFind")
            .debug_selector(|| "pdf-find".into())
            .flex()
            .items_center()
            .flex_1()
            .max_w(px(330.))
            .min_w_0()
            .h(px(34.))
            .px_1()
            .rounded_md()
            .border_1()
            .border_color(if focused {
                palette.accent
            } else {
                palette.border
            })
            .bg(palette.surface)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .on_action(
                        cx.listener(|this, action: &gpui_component::input::Enter, _, cx| {
                            this.step_match(if action.shift { -1 } else { 1 });
                            cx.notify();
                        }),
                    )
                    .child(
                        Input::new(&self.query)
                            .small()
                            .appearance(false)
                            .prefix(ui::icon("search").text_color(palette.muted)),
                    ),
            )
            .when(!status.is_empty(), |el| {
                el.child(
                    div()
                        .id("pdf-find-status")
                        .max_w(px(92.))
                        .truncate()
                        .px_1()
                        .text_color(palette.muted)
                        .child(status.clone())
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(status.clone()).build(w, cx)
                        }),
                )
            })
            .children(
                [
                    ("prev-match", "chevron-up", "上一处（Shift+Enter）", -1),
                    ("next-match", "chevron-down", "下一处（Enter）", 1),
                ]
                .into_iter()
                .map(|(id, icon, tip, step)| {
                    tool(id, icon, tip)
                        .debug_selector(move || id.into())
                        .size(px(26.))
                        .flex_shrink_0()
                        .disabled(self.hits.is_empty())
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.step_match(step);
                            this.query.update(cx, |input, cx| input.focus(w, cx));
                            cx.notify();
                        }))
                }),
            )
            .child(div().h(px(14.)).w(px(1.)).mx_1().bg(palette.border))
            .child(
                tool("close-find", "x", "关闭查找（Esc）")
                    .debug_selector(|| "close-find".into())
                    .size(px(26.))
                    .flex_shrink_0()
                    .on_click(cx.listener(|this, _, w, cx| this.close_find(w, cx))),
            )
    }
}
