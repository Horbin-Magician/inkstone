//! Sharing controls sit above the review queue. Show the frozen target even
//! when the user has switched documents since granting access.
use super::super::ui::icon;
use super::*;
use crate::theme::{MIN_UI_FONT_SIZE, Palette};
use gpui_component::{
    Disableable, Sizable,
    button::{Button, ButtonVariants},
    menu::{DropdownMenu, PopupMenuItem},
};

const MODES: [(Mode, &str, &str); 4] = [
    (Mode::Current, "file-text", "当前文件或选区"),
    (Mode::Notes, "list", "指定笔记或 PDF"),
    (Mode::Folder, "folder", "指定文件夹"),
    (Mode::Vault, "library", "整个笔记库"),
];

fn bridge_path() -> Option<PathBuf> {
    let binary = format!("inkstone-mcp{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .map(|path| path.with_file_name(binary))
}

fn registration_command(path: &std::path::Path, claude: bool) -> String {
    let program = if claude {
        "claude mcp add --scope local --transport stdio"
    } else {
        "codex mcp add"
    };
    // POSIX shells and PowerShell both accept single quoted arguments. The
    // embedded quote escape differs, including in macOS bundle paths.
    let escape = if cfg!(windows) { "''" } else { "'\\''" };
    let path = path.to_string_lossy().replace('\'', escape);
    format!("{program} inkstone -- '{path}'")
}

impl Workspace {
    fn copy_connection_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.entity().downgrade();
        Button::new("mcp-setup")
            .ghost()
            .xsmall()
            .label("接入")
            .accessibility_label("复制 MCP 接入命令")
            .child(icon("chevron-down"))
            .dropdown_menu(move |mut menu, _, _| {
                for (title, claude) in [("复制 Codex 命令", false), ("复制 Claude Code 命令", true)]
                {
                    let weak = weak.clone();
                    menu = menu.item(PopupMenuItem::new(title).on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            if let Some(path) = bridge_path().filter(|path| path.is_file()) {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    registration_command(&path, claude),
                                ));
                                let message = if claude {
                                    "已复制命令，请在使用 Claude Code 的项目目录运行，再重启客户端。"
                                } else {
                                    "已复制命令，请在终端运行，再重启 Codex。"
                                };
                                this.notifications.publish(message.into());
                                this.sharing.error.clear();
                            } else {
                                this.sharing.error =
                                    "未找到 inkstone-mcp，请将它安装在墨砚程序旁。".into();
                            }
                            cx.notify();
                        });
                    }));
                }
                menu
            })
    }

    fn sharing_scope_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.entity().downgrade();
        let selected = self.sharing.mode;
        let (_, symbol, name) = MODES.iter().find(|(mode, _, _)| *mode == selected).unwrap();
        let standalone = self.standalone;
        Button::new("mcp-scope")
            .small()
            .w_full()
            .min_w_0()
            .justify_start()
            .icon(icon(symbol))
            .label(*name)
            .child(div().flex_1())
            .child(icon("chevron-down"))
            .disabled(standalone)
            .dropdown_menu(move |mut menu, _, _| {
                for (mode, symbol, name) in MODES {
                    let weak = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(name)
                            .icon(icon(symbol))
                            .checked(selected == mode)
                            .on_click(move |_, _, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    if this.sharing.status_label().is_none() {
                                        this.sharing.mode = mode;
                                        this.sharing.error.clear();
                                        cx.notify();
                                    }
                                });
                            }),
                    );
                }
                menu
            })
    }

    fn sharing_options(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        let mode = self.sharing.mode;
        let target = self.sharing_target(cx);
        let can_start =
            self.vault.is_some() && !self.loading && (mode != Mode::Current || target.is_ok());
        let mut body = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.sharing_scope_menu(cx));
        if mode == Mode::Current {
            let label = target
                .as_ref()
                .map_or_else(|error| error.to_string(), Target::label);
            let hint = match &target {
                Ok(t) if t.reader_page.is_some() => "仅共享划选的 PDF 文字，不含附件属性。",
                Ok(t) if t.selection.is_some() => "仅共享所选文字，包含未保存的编辑。",
                Ok(t) if is_pdf(&t.path) => "共享论文内容与附件属性，优先使用解析稿。PDF 只读。",
                _ => "共享此刻的内容，包含未保存的编辑。",
            };
            body = body
                .child(div().text_color(colors.foreground).child(label))
                .when(target.is_ok(), |view| {
                    view.child(div().text_color(colors.muted).child(hint))
                });
        } else {
            let hint = match mode {
                Mode::Folder => "输入库内文件夹路径，只共享已保存的内容。",
                Mode::Notes => "用逗号分隔库内路径，只共享已保存的内容。",
                _ => "将共享全库中已保存的笔记和 PDF。",
            };
            body = body
                .child(
                    div()
                        .text_color(if mode == Mode::Vault {
                            colors.warning
                        } else {
                            colors.muted
                        })
                        .child(hint),
                )
                .when(mode != Mode::Vault, |view| {
                    view.child(Input::new(&self.sharing.paths).small().w_full())
                });
        }
        body.when(
            mode != Mode::Current || !self.sharing.exclusions.read(cx).value().is_empty(),
            |view| view.child(Input::new(&self.sharing.exclusions).small().w_full()),
        )
        .child(
            Button::new("mcp-start")
                .debug_selector(|| "mcp-start".into())
                .primary()
                .small()
                .w_full()
                .label("开始共享")
                .disabled(!can_start)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.begin_sharing(target.as_ref().ok(), window, cx)
                })),
        )
        .child(
            div()
                .text_color(colors.muted)
                .child("首次调用时需确认连接。外部工具提交的修改由你审阅。"),
        )
    }

    fn sharing_clients(&self, grant: &Grant, colors: Palette, cx: &mut Context<Self>) -> Div {
        let mut view = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_color(colors.foreground)
                    .child(grant.label.clone()),
            )
            .child(div().text_color(colors.muted).child(format!(
                "已共享 {} 个文件的快照。内容变化后请重新共享。",
                grant.snapshot.note_count()
            )))
            .when(grant.clients.is_empty(), |v| {
                v.child(
                    div()
                        .text_color(colors.muted)
                        .child("等待客户端调用 MCP 工具…"),
                )
            });
        for (&id, client) in &grant.clients {
            let pending = client.approve.is_some();
            let mut row = div()
                .flex()
                .flex_col()
                .gap_1p5()
                .pt_2()
                .border_t_1()
                .border_color(colors.border)
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(client.name.clone()),
                );
            if pending {
                row = row.child(
                    div()
                        .text_color(colors.muted)
                        .child("允许读取快照、打开来源并提交提案？名称由客户端提供，请核对请求。"),
                );
            }
            view = view.child(
                row.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .when(!pending, |v| {
                            v.child(div().text_color(colors.accent).child("已连接"))
                        })
                        .child(div().flex_1())
                        .child(
                            Button::new(("mcp-disconnect", id as usize))
                                .debug_selector(move || format!("mcp-disconnect-{id}"))
                                .ghost()
                                .small()
                                .label(if pending { "拒绝" } else { "断开" })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.sharing.disconnect(id);
                                    cx.notify();
                                })),
                        )
                        .when(pending, |v| {
                            v.child(
                                Button::new(("mcp-allow", id as usize))
                                    .debug_selector(move || format!("mcp-allow-{id}"))
                                    .primary()
                                    .small()
                                    .label("允许")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.sharing.approve(id);
                                        cx.notify();
                                    })),
                            )
                        }),
                ),
            );
        }
        view.when(!grant.recent.is_empty(), |v| {
            v.child(
                Button::new("mcp-recent")
                    .ghost()
                    .small()
                    .justify_start()
                    .label("最近调用")
                    .icon(icon(if grant.show_recent {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(grant) = this.sharing.grant.as_mut() {
                            grant.show_recent = !grant.show_recent;
                            cx.notify();
                        }
                    })),
            )
            .when(grant.show_recent, |body| {
                body.children(
                    grant
                        .recent
                        .iter()
                        .map(|entry| div().text_color(colors.muted).child(entry.clone())),
                )
            })
        })
    }

    pub(in crate::workspace) fn sharing_panel(&self, cx: &mut Context<Self>) -> Div {
        let colors = crate::theme::palette(self.ui.prefs.light);
        let active = self.sharing.status_label().is_some();
        let header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("MCP 共享"))
            .child(div().flex_1())
            .child(self.copy_connection_menu(cx));
        let body = match &self.sharing.grant {
            Some(grant) => self.sharing_clients(grant, colors, cx),
            None if active => div().text_color(colors.muted).child("正在准备共享快照…"),
            None => self.sharing_options(colors, cx),
        };
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_2()
            .pb_3()
            .border_b_1()
            .border_color(colors.border)
            .text_size(px(MIN_UI_FONT_SIZE))
            .child(header)
            .when(active, |v| {
                v.child(
                    Button::new("mcp-stop")
                        .debug_selector(|| "mcp-stop".into())
                        .small()
                        .w_full()
                        .icon(icon("stop"))
                        .label(if self.sharing.grant.is_some() {
                            "停止共享"
                        } else {
                            "取消准备"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sharing.stop();
                            cx.notify();
                        })),
                )
            })
            .child(body)
            .when(!self.sharing.error.is_empty(), |v| {
                v.child(
                    div()
                        .text_color(colors.danger)
                        .child(self.sharing.error.clone()),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::registration_command;
    use std::path::Path;

    #[test]
    fn registration_keeps_the_install_path_in_one_argument() {
        let path = Path::new("O'Neil/墨砚 Test/inkstone-mcp");
        let quoted = if cfg!(windows) {
            "'O''Neil/墨砚 Test/inkstone-mcp'"
        } else {
            r#"'O'\''Neil/墨砚 Test/inkstone-mcp'"#
        };
        assert_eq!(
            registration_command(path, false),
            format!("codex mcp add inkstone -- {quoted}")
        );
        assert_eq!(
            registration_command(path, true),
            format!("claude mcp add --scope local --transport stdio inkstone -- {quoted}")
        );
    }
}
