use super::super::ui::icon;
use super::*;
use crate::theme::MIN_UI_FONT_SIZE;
use gpui_component::{
    Disableable, Sizable,
    button::{Button, ButtonVariants},
    menu::{DropdownMenu, PopupMenuItem},
};

impl Workspace {
    pub(super) fn open_proposal_file(
        &mut self,
        proposal: usize,
        file: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(change) = self
            .reviews
            .proposals
            .get(proposal)
            .and_then(|p| p.changes.changes.get(file))
            .cloned()
        else {
            return;
        };
        let diff = cx
            .background_executor()
            .spawn(async move { change.unified_diff().lines().map(str::to_owned).collect() });
        let load = cx.spawn(async move |this, cx| {
            let lines = diff.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(review) = &mut this.reviews.dialog
                    && review.file == file
                    && review.proposal == proposal
                {
                    review.lines = Some(lines);
                    cx.notify();
                }
            });
        });
        self.reviews.dialog = Some(Review {
            proposal,
            file,
            page: 0,
            lines: None,
            _load: load,
        });
        window.focus(&self.ui.modal_focus, cx);
        cx.notify();
    }

    pub(in crate::workspace) fn proposal_review_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        const PAGE: usize = 100;
        let review = self.reviews.dialog.as_ref().unwrap();
        let index = review.proposal;
        let proposal = &self.reviews.proposals[index];
        let files = &proposal.changes.changes;
        let file = review.file;
        let path = files[file].path.display().to_string();
        let weak = cx.entity().downgrade();
        let file_menu = Button::new("review-file")
            .ghost()
            .min_w_0()
            .tooltip(path.clone())
            .label(path)
            .child(icon("chevron-down"))
            .dropdown_menu(move |mut menu, _, cx| {
                let Some(this) = weak.upgrade() else {
                    return menu;
                };
                let this = this.read(cx);
                let Some(proposal) = this.reviews.proposals.get(index) else {
                    return menu;
                };
                menu = menu.max_h(px(360.)).scrollable(true);
                for (i, change) in proposal.changes.changes.iter().enumerate() {
                    let weak = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(change.path.display().to_string())
                            .checked(i == file)
                            .on_click(move |_, window, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    this.open_proposal_file(index, i, window, cx)
                                });
                            }),
                    );
                }
                menu
            });
        let colors = crate::theme::palette(self.ui.prefs.light);
        let lines = review.lines.as_deref().unwrap_or_default();
        let page = review.page;
        let pages = lines.len().div_ceil(PAGE).max(1);
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(format!("文件 {}/{}", file + 1, files.len()))
                    .child(file_menu),
            )
            .child(
                div()
                    .id(SharedString::from(format!("review-diff-{file}-{page}")))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_2()
                    .bg(colors.surface)
                    .font_family(gpui_component::Theme::global(cx).mono_font_family.clone())
                    .when(review.lines.is_none(), |s| s.child("正在生成差异…"))
                    .when(review.lines.is_some() && lines.is_empty(), |s| {
                        s.child("正文内容相同")
                    })
                    .children(lines.iter().skip(page * PAGE).take(PAGE).map(|line| {
                        div()
                            .whitespace_normal()
                            .when(line.starts_with('+'), |row| row.text_color(colors.accent))
                            .when(line.starts_with('-'), |row| row.text_color(colors.danger))
                            .child(line.clone())
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .when(pages > 1, |row| {
                        row.child(
                            Button::new("review-prev")
                                .small()
                                .label("上一页")
                                .disabled(page == 0)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(r) = &mut this.reviews.dialog {
                                        r.page = r.page.saturating_sub(1);
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(format!("{}/{}", page + 1, pages))
                        .child(
                            Button::new("review-next")
                                .debug_selector(|| "review-next".into())
                                .small()
                                .label("下一页")
                                .disabled(page + 1 >= pages)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(r) = &mut this.reviews.dialog {
                                        r.page = (r.page + 1).min(pages - 1);
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .when(proposal.status == Status::Pending, |row| {
                        row.child(
                            Button::new("review-apply")
                                .primary()
                                .label(format!("应用这 {} 篇修改", files.len()))
                                .disabled(self.reviews.busy() || review.lines.is_none())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.close_overlays(window, cx);
                                    this.apply_proposal(index, window, cx);
                                })),
                        )
                    }),
            )
            .into_any_element()
    }

    fn proposal_card(
        &self,
        i: usize,
        proposal: &Proposal,
        colors: crate::theme::Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let busy = self.reviews.busy();
        let pending = proposal.status == Status::Pending;
        let light = self.ui.prefs.light;
        let (added, removed) = if light {
            (rgb(0x13803c), rgb(0xdc2638))
        } else {
            (rgb(0x3ee07b), rgb(0xff5c6a))
        };
        let (added_bg, removed_bg) = if light {
            (rgba(0x13803c1a), rgba(0xdc263818))
        } else {
            (rgba(0x3ee07b22), rgba(0xff5c6a24))
        };
        let mono = gpui_component::Theme::global(cx).mono_font_family.clone();
        let card = div()
            .debug_selector(move || format!("review-proposal-{i}"))
            // Preserve the full card height inside the scrolling list.
            .flex_shrink_0()
            .flex()
            .flex_col()
            .rounded(px(12.))
            .border_1()
            .border_color(if pending {
                colors.accent
            } else {
                colors.border
            })
            .bg(colors.background)
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .bg(colors.surface)
                    .border_b_1()
                    .border_color(colors.border)
                    .child(icon("square-pen").text_color(colors.accent))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!(
                                "修改提案 {} · {} 篇",
                                i + 1,
                                proposal.changes.changes.len()
                            )),
                    )
                    .child(pill(
                        proposal.status.label(),
                        if pending { colors.accent } else { colors.muted },
                        if pending {
                            colors.selected
                        } else {
                            colors.hover
                        },
                    )),
            );
        let mut body = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .child(
                div()
                    .text_size(px(MIN_UI_FONT_SIZE))
                    .text_color(colors.muted)
                    .child(format!("来自 {}", proposal.client)),
            )
            .when(proposal.status == Status::InEditor, |s| {
                s.child("可在编辑器中撤销，按原有设置保存。")
            })
            .when(proposal.status == Status::Interrupted, |s| {
                s.child("请核对文件和版本历史，已中断的修改无法直接重放。")
            });
        if proposal.changes.changes.len() > 1 {
            body = body.child(
                div()
                    .text_size(px(MIN_UI_FONT_SIZE))
                    .text_color(colors.muted)
                    .child("关联修改须整组接受，避免缺失链接目标。"),
            );
        }
        for (j, change) in proposal.changes.changes.iter().enumerate() {
            let diff = proposal
                .previews
                .get(j)
                .map(String::as_str)
                .unwrap_or("点击「查看完整修改」可读取这篇笔记的差异。");
            let mut lines = div().flex().flex_col().min_w_0();
            let total = diff.lines().count();
            for line in diff.lines().take(DIFF_LINES) {
                let (fg, bg) = match line.as_bytes().first() {
                    _ if line.starts_with("+++") || line.starts_with("---") => (colors.muted, None),
                    Some(b'+') => (added, Some(added_bg)),
                    Some(b'-') => (removed, Some(removed_bg)),
                    Some(b'@') => (colors.accent, None),
                    _ => (colors.foreground, None),
                };
                lines = lines.child(
                    div()
                        .px_2()
                        .text_color(fg)
                        .when_some(bg, |row, bg| row.bg(bg))
                        .child(if line.is_empty() {
                            " ".to_string()
                        } else {
                            line.to_string()
                        }),
                );
            }
            if total > DIFF_LINES {
                lines = lines.child(div().px_2().text_color(colors.muted).child(format!(
                    "……还有 {} 行未显示，完整修改仍保留。",
                    total - DIFF_LINES
                )));
            }
            let path = change.path.clone();
            let source = proposal
                .sources
                .iter()
                .find(|source| source.path == path)
                .cloned();
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon("file-text").text_color(colors.muted))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(change.path.display().to_string()),
                            )
                            .when(change.before.is_none(), |row| {
                                row.child(pill("新建", colors.accent, colors.selected))
                            })
                            .when_some(source, |row, source| {
                                row.child(
                                    Button::new(("review-source", i * 100 + j))
                                        .ghost()
                                        .xsmall()
                                        .icon(icon("locate"))
                                        .tooltip("定位读取的原文")
                                        .disabled(busy)
                                        .on_click(cx.listener(move |this, _, w, cx| {
                                            this.reveal_source(source.clone(), w, cx)
                                        })),
                                )
                            })
                            .child(
                                Button::new(("review-history", i * 100 + j))
                                    .ghost()
                                    .xsmall()
                                    .icon(icon("history"))
                                    .tooltip("查看版本历史 / 恢复")
                                    .disabled(busy)
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.open_history_path(path.clone(), w, cx)
                                    })),
                            ),
                    )
                    .when(!change.reason.trim().is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(MIN_UI_FONT_SIZE))
                                .text_color(colors.muted)
                                .child(change.reason.clone()),
                        )
                    })
                    .child(
                        div()
                            .id(("review-diff", i * 100 + j))
                            .max_h(px(280.))
                            .overflow_y_scroll()
                            .py_1()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(colors.border)
                            .bg(colors.surface)
                            .font_family(mono.clone())
                            .line_height(relative(1.5))
                            .text_size(px(MIN_UI_FONT_SIZE))
                            .child(lines),
                    ),
            );
        }
        if !proposal.changes.changes.is_empty() {
            body = body.child(
                Button::new(("review-full-review", i))
                    .debug_selector(move || format!("review-full-review-{i}"))
                    .label("查看完整修改")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_proposal_file(i, 0, window, cx)
                    })),
            );
        }
        if let Some(report) = &proposal.report {
            body = body.child(
                div()
                    .text_size(px(MIN_UI_FONT_SIZE))
                    .text_color(colors.muted)
                    .child(report_text(report)),
            );
        }
        if pending {
            body = body.child(
                div()
                    .debug_selector(move || format!("review-proposal-actions-{i}"))
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new(("review-reject", i))
                            .ghost()
                            .small()
                            .label("拒绝")
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.reviews.busy()
                                    || this
                                        .reviews
                                        .proposals
                                        .get(i)
                                        .is_none_or(|p| p.status != Status::Pending)
                                {
                                    return;
                                }
                                this.reviews.error.clear();
                                this.reviews.item_mut(i).status = Status::Rejected;
                                this.reviews.persist();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(("review-accept", i))
                            .debug_selector(move || format!("review-accept-{i}"))
                            .primary()
                            .small()
                            .icon(icon("check"))
                            .label(format!("应用这 {} 篇修改", proposal.changes.changes.len()))
                            .disabled(busy)
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.apply_proposal(i, w, cx)),
                            ),
                    ),
            );
        }
        card.child(body)
    }

    pub(in crate::workspace) fn reviews_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = crate::theme::palette(self.ui.prefs.light);
        let reviews = &self.reviews;
        let pending = reviews
            .proposals
            .iter()
            .filter(|p| p.status == Status::Pending)
            .count();
        div()
            .id("reviews-panel")
            .track_scroll(&reviews.scroll)
            .min_w_0()
            .whitespace_normal()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_3()
            .py_3()
            .gap_3()
            .child(self.sharing_panel(cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .flex_shrink_0()
                    .items_center()
                    .gap_2()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("修改审阅"))
                    .when(pending > 0, |row| {
                        row.child(pill(
                            format!("{pending} 组待审阅"),
                            colors.accent,
                            colors.selected,
                        ))
                    })
                    .child(div().flex_1())
                    .when_some(reviews.applying.clone(), |row, cancel| {
                        row.child(
                            Button::new("review-cancel")
                                .small()
                                .ghost()
                                .label("停止应用")
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cancel.store(true, Ordering::Relaxed);
                                    cx.notify();
                                })),
                        )
                    })
                    .when(
                        !reviews.busy() && reviews.proposals.len() > pending,
                        |row| {
                            row.child(
                                Button::new("review-clear")
                                    .small()
                                    .ghost()
                                    .label("清除已处理")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !this.reviews.busy() && this.reviews.dialog.is_none() {
                                            this.reviews
                                                .proposals
                                                .retain(|p| p.status == Status::Pending);
                                            this.reviews.persist();
                                            cx.notify();
                                        }
                                    })),
                            )
                        },
                    ),
            )
            .when(!reviews.error.is_empty(), |panel| {
                panel.child(
                    div()
                        .flex_shrink_0()
                        .text_color(colors.danger)
                        .child(reviews.error.clone()),
                )
            })
            .when(reviews.proposals.is_empty(), |panel| {
                panel.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(MIN_UI_FONT_SIZE))
                        .text_color(colors.muted)
                        .child("暂无修改提案。收到提案后，可在这里比较原文并选择应用或拒绝。"),
                )
            })
            .children(
                reviews
                    .proposals
                    .iter()
                    .enumerate()
                    .rev()
                    .map(|(i, p)| self.proposal_card(i, p, colors, cx)),
            )
            .into_any_element()
    }
}

const DIFF_LINES: usize = 8;
fn pill(text: impl Into<SharedString>, fg: Rgba, bg: Rgba) -> Div {
    div()
        .flex_shrink_0()
        .px_2()
        .py_0p5()
        .rounded_full()
        .text_size(px(MIN_UI_FONT_SIZE))
        .text_color(fg)
        .bg(bg)
        .child(text.into())
}
fn report_text(report: &ApplyReport) -> String {
    report
        .files
        .iter()
        .map(|(path, status)| {
            format!(
                "{}：{}",
                path.display(),
                match status {
                    ApplyStatus::Written { .. } => "已写入".into(),
                    ApplyStatus::Failed(error) => error.clone(),
                    ApplyStatus::NotExecuted => "未执行".into(),
                }
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}
