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
        let viewport_top = (-f32::from(scroll.y) - page_top).max(0.);
        let y = at.y * width / aspect;
        let top = if y - 40. >= viewport_top {
            y - 40.
        } else {
            y + 8.
        };
        let palette = crate::theme::palette(!Theme::global(cx).is_dark());
        let mut menu = div()
            .absolute()
            .occlude()
            .flex()
            .gap_1()
            .p_1()
            .rounded_md()
            .shadow_md()
            .border_1()
            .border_color(palette.border)
            .bg(palette.background)
            .text_color(palette.foreground)
            .left(px((at.x * width).clamp(left, (right - 164.).max(left))))
            .top(px(top.min((width / aspect - 36.).max(0.))))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for (id, label, style) in [
            ("local-highlight", "高亮", Style::Highlight),
            ("local-underline", "下划线", Style::Underline),
        ] {
            menu =
                menu.child(action(id, label).on_click(
                    cx.listener(move |this, _, w, cx| this.save_mark(Some(style), w, cx)),
                ));
        }
        menu.child(
            action("local-comment", "批注").on_click(cx.listener(|this, _, w, cx| {
                this.markup_open = true;
                this.popup = None;
                this.comment.update(cx, |input, cx| input.focus(w, cx));
                cx.notify();
            })),
        )
    }

    pub(super) fn markup_bar(&self, cx: &mut Context<Self>) -> Div {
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
        let palette = crate::theme::palette(!Theme::global(cx).is_dark());
        let mut bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .bg(palette.surface)
            .border_b_1()
            .border_color(palette.border)
            .text_color(palette.muted)
            .px_2()
            .py_1()
            .flex_shrink_0();
        if self.markup_open {
            for (id, label, tool) in [
                (
                    "lock-highlight",
                    "连续高亮",
                    MarkTool::Continuous(Style::Highlight),
                ),
                (
                    "lock-underline",
                    "连续下划线",
                    MarkTool::Continuous(Style::Underline),
                ),
                ("pdf-pen-tool", "手写", MarkTool::Pen),
                ("pdf-text-tool", "文字批注", MarkTool::PageText),
                ("pdf-area-tool", "框选图表", MarkTool::Area),
            ] {
                bar = bar.child(
                    action(id, label)
                        .selected(self.tool == tool)
                        .toggled(self.tool == tool)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.tool = if this.tool == tool {
                                MarkTool::Select
                            } else {
                                tool
                            };
                            this.reset_editor(w, cx);
                            this.selection = None;
                            w.focus(&this.focus, cx);
                            cx.notify();
                        })),
                );
            }
            for (id, label, color) in [
                ("yellow", "黄", Color::Yellow),
                ("green", "绿", Color::Green),
                ("pink", "粉", Color::Pink),
            ] {
                bar = bar.child(
                    Button::new(id)
                        .ghost()
                        .compact()
                        .selected(self.color == color)
                        .toggled(self.color == color)
                        .accessibility_label(format!("{label}色标注"))
                        .tooltip(format!("{label}色"))
                        .child(
                            div()
                                .debug_selector(move || id.into())
                                .rounded_full()
                                .size(px(18.))
                                .bg(rgb(color.rgb()))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(rgb(0x182129))
                                .when(self.color == color, |el| el.child("✓")),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.color = color;
                            cx.notify();
                        })),
                );
            }
        }
        if let Some(area) = self.text_box {
            bar = bar.child(action("save-page-text", "保存文字").on_click(cx.listener(
                move |this, _, w, cx| this.save_mark(Some(Style::PageText(area)), w, cx),
            )));
        } else if self
            .editing
            .is_some_and(|i| matches!(self.annotations[i].style, Style::PageText(_)))
        {
            bar = bar.child(action("edit-page-text", "编辑文字").on_click(cx.listener(
                |this, _, w, cx| {
                    if let Some(i) = this.editing {
                        this.edit_mark(i, w, cx);
                        this.body.update(cx, |s, cx| s.focus(w, cx));
                    }
                },
            )));
        } else if can_save {
            bar = bar.child(Input::new(&self.comment).w(px(150.)));
            let spatial = self
                .editing
                .map(|i| self.annotations[i].style)
                .filter(|s| s.location().is_some());
            if let Some(style) = spatial {
                bar = bar.child(
                    action(
                        "save-area",
                        if matches!(style, Style::Ink(_)) {
                            "保存手写批注"
                        } else {
                            "保存区域批注"
                        },
                    )
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.save_mark(Some(style), w, cx)),
                    ),
                );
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
                    bar = bar.child(action(id, label).on_click(cx.listener(
                        move |this, _, window, cx| this.save_mark(Some(style), window, cx),
                    )));
                }
            }
        } else if self.editing.is_none() {
            bar = bar.child(if self.tool == MarkTool::Pen {
                "在页面上拖动书写"
            } else if self.tool == MarkTool::PageText {
                "点击页面放置文字"
            } else if self.tool == MarkTool::Area {
                "拖动以框选图表"
            } else if matches!(self.tool, MarkTool::Continuous(_)) {
                "拖选文字以连续标注"
            } else {
                "拖选文字以添加标注"
            });
        } else if self.active_page().is_some() {
            bar = bar.child("原文已变化");
        }
        if let Some(index) = self.editing {
            if let Some((target, path)) = &self.note_target {
                let target = *target;
                bar = bar.child(
                    action("pdf-insert-excerpt", "插入摘录")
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
                action("delete-mark", "删除标记")
                    .on_click(cx.listener(|this, _, window, cx| this.save_mark(None, window, cx))),
            );
        }
        bar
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
                        .child("选中原文后可添加标注"),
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
                div()
                    .id(("pdf-mark", i))
                    .debug_selector(move || format!("pdf-mark-{i}"))
                    .cursor_pointer()
                    .border_l_2()
                    .border_color(rgb(m.color.rgb()))
                    .px_2()
                    .py_1()
                    .my_1()
                    .hover(move |el| el.bg(palette.hover))
                    .when(self.editing == Some(i), |el| el.bg(palette.selected))
                    .child(div().text_color(palette.muted).child(format!(
                        "第 {} 页 · {}",
                        i64::from(m.page) + 1,
                        style
                    )))
                    .when(!m.quote.is_empty(), |el| {
                        el.child(
                            div()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .child(m.quote.clone()),
                        )
                    })
                    .when(!m.comment.is_empty(), |el| {
                        el.child(div().child(m.comment.clone()))
                    })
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
                    }))
            }))
    }
}
