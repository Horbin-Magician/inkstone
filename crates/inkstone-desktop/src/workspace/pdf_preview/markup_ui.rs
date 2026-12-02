use super::*;

fn action(id: &'static str, label: impl Into<SharedString>) -> Button {
    let label = label.into();
    Button::new(id)
        .ghost()
        .compact()
        .accessibility_label(label.clone())
        .child(div().debug_selector(move || id.into()).child(label))
}

fn popup_button(id: &'static str, icon: &'static str, label: impl Into<SharedString>) -> Button {
    tool(id, icon, label)
        .small()
        .w(px(30.))
        .h(px(30.))
        .debug_selector(move || id.into())
}

pub(super) fn page_point(position: Point<Pixels>, page: Bounds<Pixels>) -> Point<f32> {
    let local = position - page.origin;
    point(local.x / page.size.width, local.y / page.size.height)
}

impl Reader {
    pub(super) fn reset_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focused_area = None;
        self.text_box = None;
        self.popup = None;
        self.comment_open = false;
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
        self.comment_open = !mark.comment.is_empty();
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
        let page = self.active_page()?;
        let page_size = size(px(width), px(width / page.aspect));
        let origin = self.scroll.offset()
            + point(
                ((viewport.size.width - page_size.width) * 0.5).max(px(0.)),
                px(self.layout.as_ref()?.top(self.selected_page, width)),
            );
        if let Some(at) = self.popup {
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
        let mark = self.editing.map(|i| &self.annotations[i]);
        let style = self
            .text_box
            .map(Style::PageText)
            .or(mark.map(|m| m.style))
            .unwrap_or(Style::Highlight);
        let has_excerpt = mark.is_some() && self.note_target.is_some();
        // Keep each toolbar as wide as its controls; allow wrapping when the pane is narrower.
        let tools_width = match style {
            Style::Highlight | Style::Underline => 192.,
            Style::PageText(_) => 164.,
            Style::Ink(_) | Style::Area(_) => 128.,
        } + if mark.is_some() { 32. } else { 0. }
            + if has_excerpt { 32. } else { 0. };
        let menu_width = px(tools_width)
            .max(if self.comment_open { px(268.) } else { px(0.) })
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
            .rounded(px(10.))
            .shadow_md()
            .border_1()
            .border_color(palette.border)
            .bg(palette.background)
            .text_color(palette.foreground);
        Some(menu.child(self.mark_editor(style, cx)))
    }

    // Changing the mark's appearance leaves the draft comment and page text in the editor.
    fn set_appearance(&mut self, index: usize, style: Style, color: Color, cx: &mut Context<Self>) {
        let old = &self.annotations[index];
        if old.style == style && old.color == color {
            return;
        }
        let updated = Mark {
            style,
            color,
            ..old.clone()
        };
        match self.store.change(Some(old), Some(updated.clone())) {
            Ok(marks) => {
                self.editing = marks.iter().position(|m| m == &updated);
                self.annotations = marks;
                self.color = color;
                self.mark_error = None;
            }
            Err(e) => self.mark_error = Some(format!("保存标记失败：{e}")),
        }
        cx.notify();
    }

    fn mark_colors(&self, cx: &Context<Self>) -> Div {
        let palette = crate::theme::palette(!Theme::global(cx).is_dark());
        let mut colors = div().flex().items_center();
        for (id, label, color) in [
            ("popup-yellow", "黄色标注", Color::Yellow),
            ("popup-green", "绿色标注", Color::Green),
            ("popup-pink", "粉色标注", Color::Pink),
        ] {
            let selected = self.color == color;
            colors = colors.child(
                Button::new(id)
                    .ghost()
                    .compact()
                    .size(px(24.))
                    .min_w_0()
                    .p_0()
                    .toggled(selected)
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
                            .border_color(if selected {
                                palette.foreground
                            } else {
                                rgba(0)
                            })
                            .child(div().size(px(14.)).rounded_full().bg(rgb(color.rgb()))),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(i) = this.editing {
                            this.set_appearance(i, this.annotations[i].style, color, cx);
                        } else {
                            this.color = color;
                            cx.notify();
                        }
                    })),
            );
        }
        colors
    }

    fn mark_editor(&self, style: Style, cx: &Context<Self>) -> Div {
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
            .justify_center()
            .gap(px(2.))
            .p(px(4.));
        if let Some(area) = self.text_box {
            bar = bar.child(
                action("save-page-text", "保存文字")
                    .small()
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.save_mark(Some(Style::PageText(area)), w, cx)
                    })),
            );
        } else if matches!(style, Style::PageText(_)) {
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
        } else if can_save && style.location().is_none() {
            let mut styles = div().flex().items_center();
            for (id, icon, label, choice) in [
                ("highlight", "highlighter", "高亮", Style::Highlight),
                ("underline", "underline", "下划线", Style::Underline),
            ] {
                let selected = self.editing.is_some() && style == choice;
                styles = styles.child(
                    popup_button(id, icon, label)
                        .selected(selected)
                        .toggled(selected)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if let Some(i) = this.editing {
                                this.set_appearance(i, choice, this.color, cx);
                            } else {
                                this.save_mark(Some(choice), w, cx);
                            }
                        })),
                );
            }
            bar = bar.child(styles);
        }
        if can_save || self.text_box.is_some() {
            bar = bar.child(
                self.mark_colors(cx)
                    .px(px(3.))
                    .when(
                        style.location().is_none() || matches!(style, Style::PageText(_)),
                        |el| el.border_l_1(),
                    )
                    .when(
                        !matches!(style, Style::PageText(_)) || self.editing.is_some(),
                        |el| el.border_r_1(),
                    )
                    .border_color(palette.border),
            );
            if !matches!(style, Style::PageText(_)) {
                bar = bar.child(
                    popup_button("local-comment", "message-square-plus", "批注")
                        .selected(self.comment_open)
                        .toggled(self.comment_open)
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.comment_open = !this.comment_open;
                            if this.comment_open {
                                this.comment.update(cx, |input, cx| input.focus(w, cx));
                            } else {
                                w.focus(&this.focus, cx);
                            }
                            cx.notify();
                        })),
                );
            }
        } else if self.editing.is_some() && self.active_page().is_some() {
            bar = bar.child("原文已变化");
        }
        if let Some(index) = self.editing {
            if let Some((target, path)) = &self.note_target {
                let target = *target;
                bar = bar.child(
                    popup_button(
                        "pdf-insert-excerpt",
                        "quote",
                        format!("插入摘录到 {}", path.display()),
                    )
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
                popup_button("delete-mark", "trash", "删除标注")
                    .text_color(palette.muted)
                    .on_click(cx.listener(|this, _, window, cx| this.save_mark(None, window, cx))),
            );
        }
        div().flex().flex_col().child(bar).when(
            self.comment_open && can_save && !matches!(style, Style::PageText(_)),
            |el| {
                el.child(
                    div()
                        .debug_selector(|| "popup-comment-field".into())
                        .flex()
                        .items_center()
                        .gap_1()
                        .p(px(5.))
                        .border_t_1()
                        .border_color(palette.border)
                        .bg(palette.surface)
                        .rounded_b(px(9.))
                        .on_action(cx.listener(
                            move |this, _: &gpui_component::input::Enter, w, cx| {
                                this.save_mark(Some(style), w, cx);
                            },
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&self.comment).small()),
                        )
                        .child(
                            popup_button("save-comment", "check", "保存批注（Enter）").on_click(
                                cx.listener(move |this, _, w, cx| {
                                    this.save_mark(Some(style), w, cx)
                                }),
                            ),
                        ),
                )
            },
        )
    }
}
