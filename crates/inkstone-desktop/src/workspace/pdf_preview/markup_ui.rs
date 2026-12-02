use super::*;

pub(super) fn action(id: &'static str, label: impl Into<SharedString>) -> Button {
    let label = label.into();
    Button::new(id)
        .ghost()
        .compact()
        .accessibility_label(label.clone())
        .child(div().debug_selector(move || id.into()).child(label))
}

impl Reader {
    pub(super) fn reset_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pen_stroke.clear();
        self.focused_area = None;
        self.text_box = None;
        self.area_preview = None;
        self.area_dragging = false;
        self.popup = None;
        self.editing = None;
        self.comment
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    pub(super) fn edit_mark(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let mark = &self.annotations[index];
        self.editing = Some(index);
        self.focused_area = mark.style.location();
        self.text_box = None;
        if let Style::PageText(area) = mark.style {
            self.text_box = Some(area);
            self.body
                .update(cx, |s, cx| s.set_value(mark.quote.clone(), window, cx));
        }
        self.color = mark.color;
        self.comment.update(cx, |input, cx| {
            input.set_value(mark.comment.clone(), window, cx)
        });
        cx.notify();
    }

    pub(super) fn save_mark(
        &mut self,
        style: Option<Style>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old = self.editing.map(|i| &self.annotations[i]);
        let replacement = if let Some(style) = style.filter(|s| s.location().is_some()) {
            let quote = if matches!(style, Style::PageText(_)) {
                let body = self.body.read(cx).value().to_string();
                if body.trim().is_empty() {
                    self.mark_error = Some("请输入文字后再保存。".into());
                    cx.notify();
                    return;
                }
                body
            } else {
                String::new()
            };
            Some(Mark {
                page: self.selected_page,
                bytes: 0..0,
                quote,
                strokes: old.map(|m| m.strokes.clone()).unwrap_or_default(),
                style,
                color: self.color,
                comment: self.comment.read(cx).value().to_string(),
            })
        } else if let Some(style) = style {
            let Some(range) = old
                .map(|m| m.bytes.clone())
                .or_else(|| self.selection.clone())
            else {
                return;
            };
            let Some(quote) = self
                .active_page()
                .and_then(|p| p.text.text.get(range.clone()))
                .filter(|text| !text.trim().is_empty())
            else {
                return;
            };
            if old.is_some_and(|m| m.page != self.selected_page || m.quote != quote) {
                return;
            }
            Some(Mark {
                page: self.selected_page,
                bytes: range,
                quote: quote.into(),
                strokes: Vec::new(),
                style,
                color: self.color,
                comment: self.comment.read(cx).value().to_string(),
            })
        } else {
            if old.is_none() {
                return;
            }
            None
        };
        self.commit_mark(replacement, window, cx);
    }

    pub(super) fn commit_mark(
        &mut self,
        replacement: Option<Mark>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old = self.editing.map(|i| &self.annotations[i]);
        let selected = replacement
            .as_ref()
            .filter(|m| m.style.location().is_some())
            .cloned();
        match self.store.change(old, replacement) {
            Ok(marks) => {
                self.annotations = marks;
                self.selection = None;
                self.reset_editor(window, cx);
                if let Some(saved) = selected
                    && let Some(index) = self.annotations.iter().position(|m| m.same_target(&saved))
                {
                    self.edit_mark(index, window, cx);
                    self.text_box = None;
                }
                self.mark_error = None;
            }
            Err(e) => self.mark_error = Some(format!("保存标记失败：{e}")),
        }
        cx.notify();
    }

    pub(super) fn selection_tools(
        &self,
        at: Point<f32>,
        width: f32,
        aspect: f32,
        cx: &Context<Self>,
    ) -> Div {
        let scroll = self.scroll.offset();
        let viewport = self.scroll.bounds();
        let left = (-f32::from(scroll.x)).max(0.);
        let right = (left + f32::from(viewport.size.width)).min(width);
        let page_top = self
            .layout
            .as_ref()
            .map_or(0., |layout| layout.top(self.selected_page, width));
        let scroll_top = -f32::from(scroll.y) - page_top;
        let viewport_top = scroll_top.max(0.);
        let y = at.y * width / aspect;
        let compact = right - left < 212.;
        let menu_width = (if compact { 96_f32 } else { 212. }).min((right - left).max(0.));
        let menu_height = 34.;
        let viewport_bottom = (scroll_top + f32::from(viewport.size.height)).min(width / aspect);
        let above = y - menu_height - 6.;
        let top = if above >= viewport_top { above } else { y + 8. };
        let palette = crate::theme::palette(!Theme::global(cx).is_dark());
        let mut menu = div()
            .absolute()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .w(px(menu_width))
            .h(px(menu_height))
            .rounded_lg()
            .shadow_md()
            .border_1()
            .border_color(palette.border)
            .bg(palette.background)
            .text_color(palette.foreground)
            .left(px(
                (at.x * width - menu_width / 2.).clamp(left, (right - menu_width).max(left))
            ))
            .top(px(top.clamp(
                viewport_top,
                (viewport_bottom - menu_height).max(viewport_top),
            )))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let button = |id: &'static str, label: &'static str, icon: &'static str| {
            if compact {
                tool(id, icon, label)
                    .size(px(28.))
                    .debug_selector(move || id.into())
            } else {
                action(id, label).small().icon(ui::icon(icon))
            }
        };
        for (id, label, icon, style) in [
            ("local-highlight", "高亮", "highlighter", Style::Highlight),
            ("local-underline", "下划线", "underline", Style::Underline),
        ] {
            menu =
                menu.child(button(id, label, icon).on_click(
                    cx.listener(move |this, _, w, cx| this.save_mark(Some(style), w, cx)),
                ));
        }
        menu.child(div().w(px(1.)).h(px(14.)).bg(palette.border))
            .child(
                button("local-comment", "批注", "message-square-plus").on_click(cx.listener(
                    |this, _, w, cx| {
                        this.markup_open = true;
                        this.popup = None;
                        this.comment.update(cx, |input, cx| input.focus(w, cx));
                        cx.notify();
                    },
                )),
            )
    }

    fn markup_tools(&self, cx: &Context<Self>) -> Div {
        let palette = crate::theme::palette(!Theme::global(cx).is_dark());
        let mut tools = div().flex().items_center().gap(px(1.));
        for (id, icon, tip, tool_mode) in [
            (
                "pdf-select-tool",
                "mouse-pointer-2",
                "选择文字",
                MarkTool::Select,
            ),
            (
                "lock-highlight",
                "highlighter",
                "连续高亮",
                MarkTool::Continuous(Style::Highlight),
            ),
            (
                "lock-underline",
                "underline",
                "连续下划线",
                MarkTool::Continuous(Style::Underline),
            ),
            ("pdf-pen-tool", "pencil", "手写", MarkTool::Pen),
            ("pdf-text-tool", "type", "添加文字批注", MarkTool::PageText),
            ("pdf-area-tool", "scan", "框选图表", MarkTool::Area),
        ] {
            tools = tools.child(
                tool(id, icon, tip)
                    .size(px(28.))
                    .debug_selector(move || id.into())
                    .selected(self.tool == tool_mode)
                    .toggled(self.tool == tool_mode)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.tool = if this.tool == tool_mode {
                            MarkTool::Select
                        } else {
                            tool_mode
                        };
                        this.reset_editor(w, cx);
                        this.selection = None;
                        w.focus(&this.focus, cx);
                        cx.notify();
                    })),
            );
        }
        let mut colors = div().flex().items_center();
        for (id, label, color) in [
            ("yellow", "黄色标注", Color::Yellow),
            ("green", "绿色标注", Color::Green),
            ("pink", "粉色标注", Color::Pink),
        ] {
            colors = colors.child(
                Button::new(id)
                    .ghost()
                    .compact()
                    .size(px(26.))
                    .min_w_0()
                    .p_0()
                    .toggled(self.color == color)
                    .accessibility_label(label)
                    .tooltip(label)
                    .child(
                        div()
                            .debug_selector(move || id.into())
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(20.))
                            .rounded_full()
                            .border_1()
                            .border_color(if self.color == color {
                                palette.foreground
                            } else {
                                rgba(0x00000000)
                            })
                            .child(div().size(px(12.)).rounded_full().bg(rgb(color.rgb()))),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.color = color;
                        cx.notify();
                    })),
            );
        }
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .child(tools)
            .child(colors.border_l_1().border_color(palette.border).pl_1())
            .child(
                tool("pdf-show-marks", "list", "标注列表")
                    .ml_auto()
                    .size(px(28.))
                    .selected(self.showing_marks())
                    .toggled(self.showing_marks())
                    .debug_selector(|| "pdf-show-marks".into())
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_marks(cx))),
            )
    }

    pub(super) fn markup_bar(&self, cx: &mut Context<Self>) -> Div {
        let palette = crate::theme::palette(!Theme::global(cx).is_dark());
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .bg(palette.surface)
            .border_b_1()
            .border_color(palette.border);
        if self.markup_open {
            panel = panel.child(self.markup_tools(cx));
        }
        if self.text_box.is_none()
            && self.editing.is_none()
            && (self.selection.is_none() || self.anchor.is_some() || self.popup.is_some())
        {
            return panel;
        }
        let can_save = self.active_page().is_some_and(|page| {
            if let Some(index) = self.editing {
                let m = &self.annotations[index];
                m.page == self.selected_page
                    && (m.style.location().is_some()
                        || page.text.text.get(m.bytes.clone()) == Some(&m.quote))
            } else {
                self.selection
                    .clone()
                    .and_then(|r| page.text.text.get(r))
                    .is_some_and(|s| !s.trim().is_empty())
            }
        });
        let mut bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .bg(palette.background)
            .when(self.markup_open, |el| {
                el.border_t_1().border_color(palette.border)
            });
        if let Some(area) = self.text_box {
            bar = bar.child(
                action("save-page-text", "保存文字")
                    .small()
                    .primary()
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.save_mark(Some(Style::PageText(area)), w, cx)
                    })),
            );
        } else if self
            .editing
            .is_some_and(|i| matches!(self.annotations[i].style, Style::PageText(_)))
        {
            bar = bar.child(
                action("edit-page-text", "编辑文字")
                    .small()
                    .on_click(cx.listener(|this, _, w, cx| {
                        if let Some(i) = this.editing {
                            this.edit_mark(i, w, cx);
                            this.body.update(cx, |s, cx| s.focus(w, cx));
                        }
                    })),
            );
        } else if can_save {
            let save_style = self
                .editing
                .map_or(Style::Highlight, |i| self.annotations[i].style);
            bar = bar.child(
                div()
                    .flex_1()
                    .min_w(px(106.))
                    .max_w(px(280.))
                    .on_action(
                        cx.listener(move |this, _: &gpui_component::input::Enter, w, cx| {
                            this.save_mark(Some(save_style), w, cx);
                        }),
                    )
                    .child(
                        Input::new(&self.comment)
                            .small()
                            .prefix(ui::icon("message-square-plus")),
                    ),
            );
            if save_style.location().is_some() {
                bar = bar.child(action("save-area", "保存批注").small().primary().on_click(
                    cx.listener(move |this, _, w, cx| this.save_mark(Some(save_style), w, cx)),
                ));
            } else {
                for (id, label, style) in [
                    ("highlight", "高亮", Style::Highlight),
                    ("underline", "下划线", Style::Underline),
                ] {
                    let label = match self.editing {
                        Some(i) if self.annotations[i].style == style => format!("保存{label}"),
                        Some(_) => format!("改为{label}"),
                        None => label.to_owned(),
                    };
                    bar = bar.child(
                        action(id, label)
                            .small()
                            .when(style == save_style, |el| el.primary())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.save_mark(Some(style), window, cx)
                            })),
                    );
                }
            }
        } else if self.editing.is_some() && self.active_page().is_some() {
            bar = bar.child("原文已变化");
        }
        if let Some(index) = self.editing {
            if let Some((target, path)) = &self.note_target {
                let target = *target;
                bar = bar.child(
                    action("pdf-insert-excerpt", "插入摘录")
                        .small()
                        .tooltip(format!("插入到 {}", path.display()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let mark = &this.annotations[index];
                            match Excerpt::new(target, mark, this.active_page()) {
                                Ok(excerpt) => cx.emit(excerpt),
                                Err(e) => {
                                    this.mark_error = Some(format!("准备摘录失败：{e}"));
                                    cx.notify();
                                }
                            }
                        })),
                );
            }
            bar = bar.child(
                tool("delete-mark", "trash", "删除标注")
                    .size(px(28.))
                    .debug_selector(|| "delete-mark".into())
                    .on_click(cx.listener(|this, _, window, cx| this.save_mark(None, window, cx))),
            );
        }
        panel.child(bar)
    }

    pub(super) fn markup_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = crate::theme::palette(!Theme::global(cx).is_dark());
        div()
            .id("pdf-annotations")
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .p_2()
            .when(self.annotations.is_empty(), |el| {
                el.child(
                    div()
                        .p_2()
                        .text_color(palette.muted)
                        .child("拖选 PDF 文字，即可添加第一条标注。"),
                )
            })
            .children(self.annotations.iter().enumerate().map(|(i, m)| {
                let style = match m.style {
                    Style::Highlight => "高亮",
                    Style::Underline => "下划线",
                    Style::Area(_) => "区域",
                    Style::PageText(_) => "文字批注",
                    Style::Ink(_) => "手写",
                };
                let page = format!("第 {} 页", i64::from(m.page) + 1);
                let first_on_page = i == 0 || self.annotations[i - 1].page != m.page;
                let content = div()
                    .whitespace_normal()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(3.))
                    .w_full()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_color(palette.muted)
                            .child(div().size(px(8.)).rounded_full().bg(rgb(m.color.rgb())))
                            .child(style),
                    )
                    .when(!m.quote.is_empty(), |el| {
                        el.child(
                            div()
                                .w_full()
                                .line_clamp(2)
                                .font_weight(FontWeight::MEDIUM)
                                .child(m.quote.clone()),
                        )
                    })
                    .when(!m.comment.is_empty(), |el| {
                        el.child(
                            div()
                                .w_full()
                                .line_clamp(2)
                                .text_color(palette.muted)
                                .child(m.comment.clone()),
                        )
                    });
                let row = Button::new(("pdf-mark", i))
                    .ghost()
                    .w_full()
                    .h_auto()
                    .px_2()
                    .py_1p5()
                    .debug_selector(move || format!("pdf-mark-{i}"))
                    .selected(self.editing == Some(i))
                    .accessibility_label(format!("{page}，{style}，{} {}", m.quote, m.comment))
                    .child(content)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if (0..this.count).contains(&this.annotations[i].page) {
                            this.navigate(this.annotations[i].page);
                            this.selected_page = this.annotations[i].page;
                            match this.annotations[i].style {
                                Style::Area(area) | Style::PageText(area) | Style::Ink(area) => {
                                    this.source_anchor =
                                        Some(SourceAnchor::area(this.selected_page, area))
                                }
                                _ => this.reveal = Some(this.annotations[i].bytes.clone()),
                            }
                        }
                        this.selection = None;
                        this.edit_mark(i, w, cx);
                    }));
                div()
                    .when(first_on_page, |el| {
                        el.child(
                            div()
                                .px_2()
                                .pt_2()
                                .pb_1()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(palette.foreground)
                                .child(page),
                        )
                    })
                    .child(row)
            }))
    }
}
