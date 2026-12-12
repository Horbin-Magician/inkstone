//! Agent settings, conversation and proposal review views.
use super::*;

impl Workspace {
    pub(in crate::workspace) fn agent_settings_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.agent.busy();
        let mut rows = vec![
            self.settings_row(
                "agent-current-config",
                "当前配置",
                "切换要编辑和使用的模型配置。",
                self.agent_model_menu(
                    Button::new("agent-settings-model")
                        .h(px(32.))
                        .disabled(busy)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(self.agent_model_name())
                                .child(icon("chevrons-up-down")),
                        ),
                    false,
                    cx,
                ),
                false,
                16.,
            ),
        ];
        for (i, (id, title, description)) in [
            ("agent-config-name", "配置名称", "用于区分多个模型配置。"),
            (
                "agent-config-url",
                "服务地址",
                "模型服务的 API 基础地址，包含 /v1。",
            ),
            ("agent-config-model", "模型", "需要支持流式回复与工具调用。"),
            (
                "agent-config-key",
                "API Key",
                "密钥在本机以明文独立保存，不随笔记同步。",
            ),
            (
                "agent-config-context",
                "上下文容量",
                "单位为 token，包含输入与输出。",
            ),
            (
                "agent-config-output",
                "输出上限",
                "每次请求的最大输出 token，包含推理 token。",
            ),
            (
                "agent-config-excluded",
                "排除目录",
                "库内相对路径，以逗号分隔；对所有范围生效。",
            ),
            (
                "agent-web-key",
                "DeepSeek 联网 API Key",
                "用于网页搜索与读取，所有模型共用；留空时仅 DeepSeek 官方模型复用模型密钥。按调用计费，密钥在本机独立保存。",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            rows.push(self.settings_row(
                id,
                title,
                description,
                Input::new(&self.agent.fields[i]).w(px(320.)).disabled(busy),
                true,
                16.,
            ));
        }
        let actions = self
            .settings_target("agent-actions", div())
            .flex()
            .flex_wrap()
            .gap_2()
            .child(
                Button::new("agent-save-config")
                    .primary()
                    .label("保存配置")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.agent_save_settings(w, cx);
                    })),
            )
            .child(
                Button::new("agent-test-config")
                    .label("测试连接与工具")
                    .disabled(busy || self.vault.is_none())
                    .on_click(cx.listener(|this, _, w, cx| this.agent_test_model(w, cx))),
            )
            .child(
                Button::new("agent-add-config")
                    .label("新增配置")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.agent.settings.models.push(ModelConfig {
                            id: Session::default().id,
                            ..Default::default()
                        });
                        this.agent.settings.selected = this.agent.settings.models.len() - 1;
                        this.agent.fill_fields(w, cx);
                        cx.notify();
                    })),
            );
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(self.settings_nav(cx))
            .child(
                self.settings_content()
                    .gap_2()
                    .child(self.settings_title("Agent"))
                    .child(self.settings_group("模型与权限", rows))
                    .child(
                        div()
                            .w_full()
                            .max_w(px(700.))
                            .mx_auto()
                            .px_4()
                            .child(actions),
                    )
                    .when(busy, |panel| panel.child("Agent 正在运行，请稍候。"))
                    .when(!self.agent.error.is_empty(), |panel| {
                        panel.child(self.agent.error.clone())
                    }),
            )
            .into_any_element()
    }

    fn agent_model_name(&self) -> String {
        let name = &self.agent.settings.models[self.agent.settings.selected].name;
        if name.trim().is_empty() {
            "未命名配置".into()
        } else {
            name.clone()
        }
    }
    fn agent_model_menu(&self, button: Button, manage: bool, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        let selected = self.agent.settings.selected;
        let names: Vec<_> = self
            .agent
            .settings
            .models
            .iter()
            .map(|m| m.name.clone())
            .collect();
        button
            .dropdown_menu(move |mut menu, _, _| {
                for (i, name) in names.iter().enumerate() {
                    let weak = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(if name.trim().is_empty() {
                            "未命名配置".to_string()
                        } else {
                            name.clone()
                        })
                        .checked(i == selected)
                        .on_click(move |_, window, cx| {
                            let _ =
                                weak.update(cx, |this, cx| this.agent_select_model(i, window, cx));
                        }),
                    );
                }
                if manage {
                    let weak = weak.clone();
                    menu = menu.separator().item(
                        PopupMenuItem::new("管理模型配置…")
                            .icon(icon("settings"))
                            .on_click(move |_, window, cx| {
                                let _ = weak
                                    .update(cx, |this, cx| this.open_agent_settings(window, cx));
                            }),
                    );
                }
                menu
            })
            .into_any_element()
    }
    fn agent_header(&self, colors: crate::theme::Palette, cx: &mut Context<Self>) -> Div {
        let busy = self.agent.busy();
        let session = self.agent.session();
        let title = if session.title.trim().is_empty() {
            "新对话".to_string()
        } else {
            session.title.clone()
        };
        let status = if busy {
            Some(state_label(&session.state))
        } else {
            match session.state {
                RunState::Failed
                | RunState::Cancelled
                | RunState::Interrupted
                | RunState::Limited
                | RunState::AwaitingReview
                    if !session.messages.is_empty() =>
                {
                    Some(state_label(&session.state))
                }
                _ => None,
            }
        };
        let weak = cx.entity().downgrade();
        let selected = self.agent.selected;
        let titles: Vec<_> = self
            .agent
            .sessions
            .iter()
            .map(|s| {
                if s.title.trim().is_empty() {
                    "新对话".to_string()
                } else {
                    s.title.clone()
                }
            })
            .collect();
        let history = tool("agent-sessions", "history", "会话历史")
            .disabled(busy)
            .dropdown_menu(move |mut menu, _, _| {
                menu = menu.label("最近会话").max_h(px(360.)).scrollable(true);
                // Newest first, matching how the sessions were created.
                for (i, title) in titles.iter().enumerate().rev() {
                    let weak = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(title.clone())
                            .checked(i == selected)
                            .on_click(move |_, _, cx| {
                                let _ =
                                    weak.update(cx, |this, cx| this.agent_select_session(i, cx));
                            }),
                    );
                }
                let weak = weak.clone();
                menu.separator().item(
                    PopupMenuItem::new("删除当前会话")
                        .icon(icon("trash"))
                        .on_click(move |_, _, cx| {
                            let _ = weak.update(cx, |this, cx| this.agent_delete_session(cx));
                        }),
                )
            });
        div()
            .flex()
            .items_center()
            .gap_2()
            .pl_3()
            .pr_2()
            .h(px(44.))
            .flex_shrink_0()
            .border_b_1()
            .border_color(colors.border)
            .child(icon("sparkles").text_color(colors.accent))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .when_some(status, |col, status| {
                        col.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_size(px(MIN_UI_FONT_SIZE))
                                .text_color(colors.muted)
                                .when(busy, |row| {
                                    row.child(Spinner::new().xsmall().color(colors.accent.into()))
                                })
                                .child(status),
                        )
                    }),
            )
            .child(
                tool("agent-new", "message-square-plus", "新对话")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, w, cx| this.agent_new_session(w, cx))),
            )
            .child(history)
            .child(
                tool("agent-settings", "settings", "Agent 设置")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_agent_settings(window, cx);
                    })),
            )
    }
    fn agent_empty(&self, colors: crate::theme::Palette, cx: &mut Context<Self>) -> Div {
        let mut suggestions = div().flex().flex_col().gap_2().w_full().max_w(px(320.));
        for (i, (ico, label, prompt)) in SUGGESTIONS.into_iter().enumerate() {
            suggestions = suggestions.child(
                Button::new(("agent-suggestion", i))
                    .outline()
                    .w_full()
                    .h_auto()
                    .py_2()
                    .justify_start()
                    .accessibility_label(label)
                    .icon(icon(ico).text_color(colors.accent))
                    .label(label)
                    .on_click(cx.listener(move |this, _, w, cx| this.agent_suggest(prompt, w, cx))),
            );
        }
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .px_3()
            .pt_8()
            .pb_4()
            .child(
                div()
                    .p_3()
                    .rounded(px(16.))
                    .bg(colors.selected)
                    .child(icon("sparkles").text_color(colors.accent)),
            )
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("今天想处理什么？"),
            )
            .child(
                div()
                    .text_center()
                    .text_color(colors.muted)
                    .child("阅读论文、总结笔记或润色文字，修改都会先由你审阅"),
            )
            .child(suggestions)
    }
    fn agent_message(
        &self,
        i: usize,
        message: &Message,
        thinking: bool,
        usage: Option<&serde_json::Value>,
        colors: crate::theme::Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let copy = message.text.clone();
        let group: SharedString = format!("agent-message-{i}").into();
        let copy_button = div()
            .opacity(0.)
            .group_hover(group.clone(), |s| s.opacity(1.))
            .child(
                Button::new(("agent-copy-message", i))
                    .ghost()
                    .xsmall()
                    .icon(icon("copy"))
                    .tooltip("复制")
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                    }),
            );
        if message.role == "user" {
            return div()
                .group(group)
                .flex()
                .flex_col()
                .items_end()
                .gap_1()
                .child(
                    div()
                        .max_w(relative(0.88))
                        .px_3()
                        .py_2()
                        .rounded(px(14.))
                        .bg(colors.selected)
                        .child(message.text.clone()),
                )
                .child(copy_button)
                .into_any_element();
        }
        let body = if thinking {
            div()
                .flex()
                .items_center()
                .gap_2()
                .py_1()
                .text_color(colors.muted)
                .child(Spinner::new().small().color(colors.accent.into()))
                .child(format!("{}…", state_label(&self.agent.session().state)))
                .into_any_element()
        } else if message.text.is_empty() {
            div()
                .text_color(colors.muted)
                .child("（没有文字回复）")
                .into_any_element()
        } else {
            let weak = cx.weak_entity();
            let markdown = citation_markdown(&message.text, &self.agent.session().sources);
            TextView::markdown(("agent-reply", i), markdown)
                .on_link_click(move |url, event, window, cx| {
                    if event.is_right_click() {
                        return;
                    }
                    if let Some(id) = url.strip_prefix("inkstone-citation:") {
                        let _ = weak.update(cx, |this, cx| {
                            if let Some(source) = this
                                .agent
                                .session()
                                .sources
                                .iter()
                                .find(|s| s.id == id)
                                .cloned()
                            {
                                this.agent_source(source, window, cx);
                            }
                        });
                    } else if inkstone_core::rendering::is_external_link(url) {
                        cx.open_url(url);
                    }
                })
                .selectable(true)
                .into_any_element()
        };
        div()
            .group(group)
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(px(MIN_UI_FONT_SIZE))
                    .text_color(colors.muted)
                    .child(icon("sparkles").text_color(colors.accent))
                    .child("Agent"),
            )
            .child(
                div()
                    .debug_selector(move || format!("agent-reply-body-{i}"))
                    .child(body),
            )
            .when(!thinking, |col| {
                let (stats, coverage) = if message.requests.is_empty() {
                    (
                        usage.map(usage_stats).unwrap_or_default(),
                        "最近一次请求".to_string(),
                    )
                } else {
                    task_usage(&message.requests)
                };
                col.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_h(px(22.))
                        .when(!message.text.is_empty(), |row| row.child(copy_button))
                        .when(!message.requests.is_empty(), |row| {
                            row.child(
                                div()
                                    .text_size(px(MIN_UI_FONT_SIZE))
                                    .child(coverage.clone()),
                            )
                        })
                        .when(!stats.is_empty(), |row| {
                            row.child(self.agent_usage(i, &stats, coverage, colors))
                        }),
                )
            })
            .into_any_element()
    }
    fn agent_usage(
        &self,
        i: usize,
        stats: &[(&'static str, u64)],
        coverage: String,
        colors: crate::theme::Palette,
    ) -> impl IntoElement {
        let exact = stats
            .iter()
            .map(|(label, n)| format!("{label} {n} token"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut row = div()
            .id(("agent-usage", i))
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x_2()
            .gap_y_0p5()
            .text_size(px(MIN_UI_FONT_SIZE))
            .text_color(colors.muted)
            .tooltip(move |window, cx| {
                gpui_component::tooltip::Tooltip::new(format!("{coverage}\n{exact}"))
                    .build(window, cx)
            });
        for (j, (label, n)) in stats.iter().enumerate() {
            if j > 0 {
                row = row.child(div().size(px(3.)).rounded_full().bg(colors.border));
            }
            row = row.child(
                div().flex().items_baseline().gap_1().child(*label).child(
                    div()
                        .text_color(colors.foreground)
                        .font_weight(FontWeight::MEDIUM)
                        .child(compact_tokens(*n)),
                ),
            );
        }
        row
    }
    pub(super) fn open_proposal_file(
        &mut self,
        proposal: usize,
        file: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(change) = self
            .agent
            .session()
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
                if let Some(review) = &mut this.agent.review {
                    review.lines = Some(lines);
                    cx.notify();
                }
            });
        });
        self.agent.review = Some(Review {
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
        let review = self.agent.review.as_ref().unwrap();
        let index = review.proposal;
        let proposal = &self.agent.session().proposals[index];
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
                let Some(proposal) = this.agent.session().proposals.get(index) else {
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
                                    if let Some(r) = &mut this.agent.review {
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
                                    if let Some(r) = &mut this.agent.review {
                                        r.page = (r.page + 1).min(pages - 1);
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .when(proposal.status == ProposalStatus::Pending, |row| {
                        row.child(
                            Button::new("review-apply")
                                .primary()
                                .label(format!("应用这 {} 篇修改", files.len()))
                                .disabled(self.agent.busy() || review.lines.is_none())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.close_overlays(window, cx);
                                    this.agent_apply(index, window, cx);
                                })),
                        )
                    }),
            )
            .into_any_element()
    }

    fn agent_proposal(
        &self,
        i: usize,
        proposal: &Proposal,
        colors: crate::theme::Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let busy = self.agent.busy();
        let pending = proposal.status == ProposalStatus::Pending;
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
            .debug_selector(move || format!("agent-proposal-{i}"))
            // Preserve the full card height inside the scrolling conversation.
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
                        String::from(proposal.status.clone()),
                        if pending { colors.accent } else { colors.muted },
                        if pending {
                            colors.selected
                        } else {
                            colors.hover
                        },
                    )),
            );
        let mut body = div().flex().flex_col().gap_3().p_3();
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
                            .child(
                                Button::new(("agent-history", i * 100 + j))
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
                            .id(("agent-diff", i * 100 + j))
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
                Button::new(("agent-full-review", i))
                    .debug_selector(move || format!("agent-full-review-{i}"))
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
                    .debug_selector(move || format!("agent-proposal-actions-{i}"))
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new(("agent-reject", i))
                            .ghost()
                            .small()
                            .label("拒绝")
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.agent.session_mut().proposals[i].status =
                                    ProposalStatus::Rejected;
                                this.agent.persist();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(("agent-accept", i))
                            .primary()
                            .small()
                            .icon(icon("check"))
                            .label(format!("应用这 {} 篇修改", proposal.changes.changes.len()))
                            .disabled(busy)
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.agent_apply(i, w, cx)),
                            ),
                    ),
            );
        }
        card.child(body)
    }
    fn agent_composer(&self, colors: crate::theme::Palette, cx: &mut Context<Self>) -> Div {
        let busy = self.agent.busy();
        let weak = cx.entity().downgrade();
        let scope = self.agent.scope;
        let current = self.agent_current_path(cx);
        let scope_label = if scope == 0 {
            let selected = self
                .current_pane()
                .is_some_and(|pane| !pane.read(cx).editor.read(cx).selected_range().is_empty());
            match current.as_ref().and_then(|path| path.file_name()) {
                Some(name) if selected => format!("选区 · {}", name.to_string_lossy()),
                Some(name) => name.to_string_lossy().into_owned(),
                None => "未打开文件".into(),
            }
        } else {
            SCOPES[scope].1.into()
        };
        let scope_button = Button::new("agent-scope")
            .ghost()
            .small()
            .tooltip("发送给 Agent 的资料范围")
            .disabled(busy)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .max_w(px(130.))
                    .child(icon(SCOPES[scope].0).text_color(colors.muted))
                    .child(div().truncate().child(scope_label))
                    .child(icon("chevron-down").text_color(colors.muted)),
            )
            .dropdown_menu(move |mut menu, _, _| {
                menu = menu.label("资料范围");
                for (i, (ico, label)) in SCOPES.into_iter().enumerate() {
                    let weak = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .icon(icon(ico))
                            .checked(i == scope)
                            .on_click(move |_, window, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    this.agent.scope = i;
                                    if matches!(i, 1 | 2) {
                                        window.focus(&this.agent.scope_input.focus_handle(cx), cx);
                                    }
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            });
        let model = self.agent_model_menu(
            Button::new("agent-model")
                .ghost()
                .small()
                .tooltip("切换模型配置")
                .disabled(busy)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .max_w(px(140.))
                        .child(div().truncate().child(self.agent_model_name()))
                        .child(icon("chevron-down").text_color(colors.muted)),
                ),
            true,
            cx,
        );
        let action = if busy {
            Button::new("agent-composer-stop")
                .icon(icon("stop"))
                .tooltip("停止")
                .rounded(px(10.))
                .on_click(cx.listener(|this, _, _, cx| this.agent_stop(cx)))
        } else {
            Button::new("agent-send")
                .primary()
                .icon(icon("arrow-up"))
                .tooltip("发送（Enter）")
                .rounded(px(10.))
                .disabled(self.vault.is_none())
                .on_click(cx.listener(|this, _, w, cx| this.agent_send(w, cx)))
        };
        div()
            .flex()
            .flex_col()
            .gap_1p5()
            .px_3()
            .pt_2()
            .pb_2()
            .flex_shrink_0()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .overflow_hidden()
                    .rounded(px(14.))
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.surface)
                    .shadow_xs()
                    .when(matches!(scope, 1 | 2), |card| {
                        card.child(
                            div()
                                .px_2()
                                .pt_2()
                                .child(Input::new(&self.agent.scope_input).small().disabled(busy)),
                        )
                    })
                    .child(
                        // The textarea only propagates plain Enter (submit); handling it here
                        // also stops the key from falling back to a newline insertion.
                        div()
                            .min_w_0()
                            .px_1()
                            .pt_1()
                            .on_action(cx.listener(|this, _: &Enter, w, cx| this.agent_send(w, cx)))
                            .child(Textarea::new(&self.agent.prompt).appearance(false)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_1p5()
                            .pb_1p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .child(scope_button)
                                    .child(model),
                            )
                            .child(action.flex_shrink_0().w(px(30.)).h(px(30.))),
                    ),
            )
            .child(
                div()
                    .px_1()
                    .text_size(px(MIN_UI_FONT_SIZE))
                    .text_color(colors.muted)
                    .child("Enter 发送 · Shift+Enter 换行"),
            )
    }

    pub(in crate::workspace) fn agent_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let colors = crate::theme::palette(self.ui.prefs.light);
        let busy = self.agent.busy();
        let mut panel = div()
            .id("agent-panel")
            .track_scroll(&self.agent.scroll)
            .min_w_0()
            .whitespace_normal()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_3()
            .py_3()
            .gap_4();
        let session = self.agent.session();
        if session.messages.is_empty() {
            panel = panel.child(self.agent_empty(colors, cx));
        }
        let last = session.messages.len().saturating_sub(1);
        for (i, message) in session.messages.iter().enumerate() {
            let thinking = busy && i == last && message.role != "user" && message.text.is_empty();
            // Usage belongs to the latest request, so it sits under the latest reply.
            let usage = session.usage.as_ref().filter(|_| i == last);
            panel = panel.child(self.agent_message(i, message, thinking, usage, colors, cx));
        }
        if !session.tools.is_empty() {
            let open = self.agent.show_tools;
            let mut log = div().flex().flex_col().gap_1().child(
                Button::new("agent-toggle-log")
                    .debug_selector(|| "agent-toggle-log".into())
                    .ghost()
                    .justify_start()
                    .accessibility_label(if open {
                        "收起工具调用记录"
                    } else {
                        "展开工具调用记录"
                    })
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .py_1()
                    .text_size(px(MIN_UI_FONT_SIZE))
                    .text_color(colors.muted)
                    .cursor_pointer()
                    .child(icon(if open {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    }))
                    .child(icon("wrench"))
                    .child(format!("调用了 {} 次工具", session.tools.len()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.agent.show_tools = !this.agent.show_tools;
                        cx.notify();
                    })),
            );
            if open {
                for (name, result) in &session.tools {
                    log = log.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .ml_2()
                            .pl_3()
                            .border_l_2()
                            .border_color(colors.border)
                            .text_size(px(MIN_UI_FONT_SIZE))
                            .child(div().font_weight(FontWeight::MEDIUM).child(name.clone()))
                            .child(div().text_color(colors.muted).child(excerpt(result, 240))),
                    );
                }
            }
            panel = panel.child(log);
        }
        if !session.sources.is_empty() {
            let mut chips = div().flex().flex_wrap().gap_1p5();
            for (i, source) in session.sources.iter().enumerate() {
                let name = source
                    .path
                    .file_stem()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| source.path.display().to_string());
                let tip = format!(
                    "{}{}",
                    source.path.display(),
                    if source.unsaved {
                        "（编辑器快照）"
                    } else {
                        ""
                    }
                );
                let source = source.clone();
                chips = chips.child(
                    Button::new(("agent-source", i))
                        .outline()
                        .xsmall()
                        .icon(icon("file-text"))
                        .label(format!("{} · {name}", source.id))
                        .tooltip(tip)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.agent_source(source.clone(), w, cx)
                        })),
                );
            }
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .text_size(px(MIN_UI_FONT_SIZE))
                            .text_color(colors.muted)
                            .child(format!("引用来源 · {}", session.sources.len())),
                    )
                    .child(chips),
            );
        }
        for (i, proposal) in session.proposals.iter().enumerate() {
            panel = panel.child(self.agent_proposal(i, proposal, colors, cx));
        }
        if !self.agent.error.is_empty() {
            let ok = self.agent.error == PROBE_OK;
            panel = panel.child(
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .pl_3()
                    .pr_1()
                    .py_1()
                    .rounded(px(10.))
                    .bg(colors.surface)
                    .border_1()
                    .border_color(colors.border)
                    .child(div().pt_1p5().child(
                        icon(if ok { "circle-check" } else { "circle-alert" }).text_color(if ok {
                            colors.accent
                        } else {
                            colors.danger
                        }),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .py_1()
                            .child(self.agent.error.clone()),
                    )
                    .child(
                        Button::new("agent-dismiss-error")
                            .ghost()
                            .xsmall()
                            .icon(icon("x"))
                            .tooltip("关闭")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.agent.error.clear();
                                cx.notify();
                            })),
                    ),
            );
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .text_sm()
            .whitespace_normal()
            .text_color(colors.foreground)
            .bg(colors.background)
            .child(self.agent_header(colors, cx))
            .child(panel)
            .child(self.agent_composer(colors, cx))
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
pub(super) fn citation_markdown(text: &str, sources: &[Source]) -> String {
    use markdown_parser::mdast::Node;
    static CITATION: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\[(S[0-9]+(?:-[0-9]+)?)\]").unwrap());
    if sources.is_empty() || !CITATION.is_match(text) {
        return text.to_owned();
    }
    let Ok(root) = markdown_parser::to_mdast(text, &inkstone_core::syntax::options()) else {
        return text.to_owned();
    };
    // Insert destinations only into ordinary prose, preserving code and authored links.
    let mut stack = vec![&root];
    let mut output = String::new();
    let mut cursor = 0;
    while let Some(node) = stack.pop() {
        match node {
            Node::Text(t) => {
                let Some(position) = &t.position else {
                    continue;
                };
                let start = position.start.offset;
                for captures in CITATION.captures_iter(&text[start..position.end.offset]) {
                    let id = &captures[1];
                    let token = captures.get(0).unwrap();
                    let escaped = text[..start + token.start()]
                        .bytes()
                        .rev()
                        .take_while(|b| *b == b'\\')
                        .count()
                        % 2
                        == 1;
                    if !escaped && sources.iter().any(|s| s.id == id) {
                        let end = start + token.end();
                        output.push_str(&text[cursor..end]);
                        output.push_str(&format!("(inkstone-citation:{id})"));
                        cursor = end;
                    }
                }
            }
            Node::Link(_) | Node::LinkReference(_) => (),
            _ => {
                if let Some(children) = node.children() {
                    stack.extend(children.iter().rev());
                }
            }
        }
    }
    output.push_str(&text[cursor..]);
    output
}

pub(super) fn task_usage(
    requests: &[Option<serde_json::Value>],
) -> (Vec<(&'static str, u64)>, String) {
    let mut totals: Vec<(&str, u64)> = Vec::new();
    let mut reported = 0;
    for usage in requests.iter().flatten() {
        let stats = usage_stats(usage);
        if stats.is_empty() {
            continue;
        }
        reported += 1;
        for (label, value) in stats {
            if let Some((_, total)) = totals.iter_mut().find(|(key, _)| *key == label) {
                *total = total.saturating_add(value);
            } else {
                totals.push((label, value));
            }
        }
    }
    let label = if reported == 0 {
        format!("{} 次请求 · 用量未知", requests.len())
    } else {
        format!("已报告用量 {reported}/{} 次", requests.len())
    };
    (totals, label)
}

/// Reads token counts from either Responses or Chat Completions usage objects.
pub(super) fn usage_stats(usage: &serde_json::Value) -> Vec<(&'static str, u64)> {
    let field = |paths: &[&str]| {
        paths
            .iter()
            .find_map(|path| usage.pointer(path).and_then(serde_json::Value::as_u64))
    };
    let input = field(&["/input_tokens", "/prompt_tokens"]);
    let output = field(&["/output_tokens", "/completion_tokens"]);
    [
        ("输入", input),
        (
            "缓存",
            field(&[
                "/input_tokens_details/cached_tokens",
                "/prompt_tokens_details/cached_tokens",
            ]),
        ),
        ("输出", output),
        (
            "推理",
            field(&[
                "/output_tokens_details/reasoning_tokens",
                "/completion_tokens_details/reasoning_tokens",
            ]),
        ),
        (
            "合计",
            field(&["/total_tokens"]).or(input.zip(output).map(|(a, b)| a.saturating_add(b))),
        ),
    ]
    .into_iter()
    .filter_map(|(label, n)| n.filter(|&n| n > 0 || label == "输出").map(|n| (label, n)))
    .collect()
}
pub(super) fn compact_tokens(n: u64) -> String {
    let scaled = |n: u64, unit: f64, suffix: &str| {
        let value = n as f64 / unit;
        if value < 10. {
            format!("{:.1}{suffix}", value).replace(".0", "")
        } else {
            format!("{:.0}{suffix}", value)
        }
    };
    match n {
        0..1_000 => n.to_string(),
        1_000..999_500 => scaled(n, 1e3, "K"),
        _ => scaled(n, 1e6, "M"),
    }
}
pub(super) fn excerpt(text: &str, limit: usize) -> String {
    let text = text.trim();
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.into(),
    }
}
fn state_label(state: &RunState) -> &'static str {
    match state {
        RunState::Preparing => "准备中",
        RunState::Requesting => "正在生成",
        RunState::Reading => "读取资料",
        RunState::AwaitingReview => "等待审阅",
        RunState::Applying => "正在应用",
        RunState::Completed => "已完成",
        RunState::Failed => "失败或部分失败",
        RunState::Cancelled => "已停止",
        RunState::Interrupted => "上次任务中断",
        RunState::Limited => "已达执行上限，可继续",
    }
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
