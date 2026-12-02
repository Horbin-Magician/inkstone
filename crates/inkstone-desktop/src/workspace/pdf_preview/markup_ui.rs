use super::*;

pub(super) fn action(id: &'static str, label: impl Into<SharedString>) -> Button {
    let label = label.into();
    Button::new(id)
        .ghost()
        .compact()
        .accessibility_label(label.clone())
        .child(div().debug_selector(move || id.into()).child(label))
}

#[derive(Clone, Copy)]
pub(super) enum MarkPopup {
    Quick(Point<f32>),
    Edit(Point<f32>),
}

pub(super) fn page_point(position: Point<Pixels>, page: Bounds<Pixels>) -> Point<f32> {
    let local = position - page.origin;
    point(local.x / page.size.width, local.y / page.size.height)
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
                let popup = self.popup;
                self.reset_editor(window, cx);
                if let Some(saved) = selected
                    && let Some(index) = self.annotations.iter().position(|m| m.same_target(&saved))
                {
                    self.popup = popup;
                    self.edit_mark(index, window, cx);
                    self.text_box = None;
                }
                self.mark_error = None;
            }
            Err(e) => self.mark_error = Some(format!("保存标记失败：{e}")),
        }
        cx.notify();
    }

    // Coordinates are relative to the scroll viewport, including when the page is centered at low zoom.
    fn popup_target(&self, width: f32, viewport: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
        let mark = self.editing.map(|i| &self.annotations[i]);
        let Some(page) = self.active_page() else {
            // Keep sidebar actions available for an annotation whose page cannot be loaded.
            return mark
                .filter(|m| {
                    !(0..self.count).contains(&m.page)
                        || self.pages.get(&m.page).is_some_and(Result::is_err)
                })
                .map(|_| Bounds::new(viewport.center(), Default::default()));
        };
        let page_size = size(px(width), px(width / page.aspect));
        let origin = self.scroll.offset()
            + point(
                ((viewport.size.width - page_size.width) * 0.5).max(px(0.)),
                px(self.layout.as_ref()?.top(self.selected_page, width)),
            );
        if let Some(MarkPopup::Quick(at) | MarkPopup::Edit(at)) = self.popup {
            let pos = origin + point(page_size.width * at.x, page_size.height * at.y);
            return viewport
                .contains(&pos)
                .then(|| Bounds::new(pos, Default::default()));
        }

        let page_bounds = Bounds::new(origin, page_size);
        let region = if let Some(area) = self.text_box.or(mark.and_then(|m| m.style.location())) {
            area.bounds(page_bounds)
        } else {
            page.text
                .boxes(mark?.bytes.clone(), page_bounds)
                .next()
                .unwrap_or(Bounds::new(viewport.center(), Default::default()))
        };
        viewport
            .intersects(&region)
            .then(|| viewport.intersect(&region))
    }

    pub(super) fn mark_popup(&self, width: f32, cx: &Context<Self>) -> Option<impl IntoElement> {
        let viewport = self.scroll.bounds().size;
        let target = self.popup_target(width, Bounds::new(Point::default(), viewport))?;
        let palette = crate::theme::palette(!Theme::global(cx).is_dark());
        let gap = px(8.);
        let available = (viewport.width - gap * 2.).max(px(1.));
        let compact = available < px(212.);
        let menu_width = if matches!(self.popup, Some(MarkPopup::Quick(_))) {
            if compact { px(96.) } else { px(212.) }
        } else if self.text_box.is_some()
            || self
                .editing
                .is_some_and(|i| matches!(self.annotations[i].style, Style::PageText(_)))
        {
            if self.editing.is_none() {
                px(88.)
            } else if self.note_target.is_none() {
                px(128.)
            } else {
                px(208.)
            }
        } else if self.editing.is_some() && self.note_target.is_some() {
            px(494.)
        } else {
            px(410.)
        }
        .min(available);
        let left = (target.center().x - menu_width * 0.5)
            .clamp(gap, (viewport.width - menu_width - gap).max(gap));
        let mut above = target.top() - gap;
        let mut below = viewport.height - target.bottom() - gap;
        if above.max(below) < px(90.) {
            above = target.center().y - gap;
            below = viewport.height - target.center().y - gap;
        }
        let place_above = above >= px(90.) || above >= below;
        let menu = div()
            .id("pdf-mark-popup")
            .debug_selector(|| "pdf-mark-popup".into())
            .absolute()
            .occlude()
            .cursor_default()
            .w(menu_width)
            .left(left)
            .when(place_above, |el| el.bottom(viewport.height - above))
            .when(!place_above, |el| el.top(viewport.height - below))
            .max_h((if place_above { above } else { below }).max(px(0.)))
            .overflow_y_scroll()
            .rounded_lg()
            .shadow_md()
            .border_1()
            .border_color(palette.border)
            .bg(palette.background)
            .text_color(palette.foreground);
        Some(menu.child(if let Some(MarkPopup::Quick(at)) = self.popup {
            self.selection_tools(at, compact, cx)
        } else {
            self.mark_editor(cx)
        }))
    }

    fn selection_tools(&self, at: Point<f32>, compact: bool, cx: &Context<Self>) -> Div {
        let palette = crate::theme::palette(!Theme::global(cx).is_dark());
        let mut menu = div().flex().items_center().justify_center().h(px(32.));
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
                    move |this, _, w, cx| {
                        this.popup = Some(MarkPopup::Edit(at));
                        this.comment.update(cx, |input, cx| input.focus(w, cx));
                        cx.notify();
                    },
                )),
            )
    }

    pub(super) fn markup_tools(&self, cx: &Context<Self>) -> Div {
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
            .flex_shrink_0()
            .bg(palette.surface)
            .border_b_1()
            .border_color(palette.border)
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

    fn mark_editor(&self, cx: &Context<Self>) -> Div {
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
            .py_1();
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
