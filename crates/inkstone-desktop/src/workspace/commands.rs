//! Stable command IDs are persisted in preferences; they are not array positions.

use super::ui::NameMode;
use super::*;

macro_rules! commands {
    ($( $name:ident = $id:literal, $label:literal, $shortcut:literal; )*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(usize)]
        enum CommandId { $( $name = $id, )* }

        impl CommandId {
            fn from_id(id: usize) -> Option<Self> {
                match id {
                    $( $id => Some(Self::$name), )*
                    _ => None,
                }
            }
        }

        pub(super) const COMMANDS: &[(usize, &str, &str)] = &[
            $( (CommandId::$name as usize, $label, $shortcut), )*
        ];
    };
}

commands! {
    NewNote = 0, "新建笔记", "Ctrl+N";
    OpenVault = 1, "打开另一个笔记库", "Ctrl+Shift+O";
    QuickOpen = 2, "快速切换", "Ctrl+O";
    FullSearch = 3, "搜索所有文件", "Ctrl+Shift+F";
    Save = 4, "保存当前笔记", "Ctrl+S";
    SaveAll = 117, "保存全部", "";
    CloseTab = 5, "关闭当前标签页", "Ctrl+W";
    ToggleReading = 6, "切换阅读视图", "Ctrl+E";
    ToggleSource = 7, "切换源码模式", "";
    Rename = 8, "重命名文件", "F2";
    CreateFolder = 9, "创建文件夹", "";
    Trash = 10, "删除当前文件", "";
    SaveCopy = 11, "另存为副本", "";
    ToggleLeft = 12, "切换左侧栏", "";
    ToggleRight = 13, "切换右侧栏", "Ctrl+Shift+R";
    Settings = 14, "打开设置", "Ctrl+,";
    Bookmark = 15, "为当前文件添加 / 移除书签", "";
    Recovery = 16, "文件恢复（草稿、历史、回收站、同步备份）", "";
    Reopen = 17, "重新打开已关闭标签页", "Ctrl+Shift+T";
    Reveal = 18, "在文件管理器中显示", "";
    CopyPath = 19, "复制文件路径", "";
    Back = 20, "返回", "Alt+Left";
    Forward = 21, "前进", "Alt+Right";
    Theme = 22, "切换浅色 / 深色主题", "";
    FindReplace = 23, "查找并替换", "Ctrl+H";
    Bold = 24, "切换粗体", "Ctrl+B";
    Italic = 25, "切换斜体", "Ctrl+I";
    WikiLink = 26, "插入内部链接", "";
    Pin = 27, "固定 / 取消固定标签页", "";
    Attach = 30, "插入附件", "";
    SplitRight = 31, "向右分屏", "Ctrl+\\";
    SplitDown = 32, "向下分屏", "";
    CloseSplit = 33, "关闭分屏", "";
    NewTab = 34, "新建标签页", "Ctrl+T";
    ToggleTask = 35, "切换任务状态", "Ctrl+L";
    ToggleFold = 36, "折叠 / 展开当前标题或列表", "";
    FoldAll = 37, "折叠所有标题和列表", "";
    UnfoldAll = 38, "展开所有标题和列表", "";
    Palette = 39, "打开命令面板", "Ctrl+P";
    NextTab = 40, "下一个标签页", "Ctrl+Tab";
    PreviousTab = 41, "上一个标签页", "Ctrl+Shift+Tab";
    Duplicate = 42, "复制当前笔记", "";
    Strike = 45, "切换删除线", "";
    Highlight = 46, "切换高亮", "";
    InlineCode = 47, "切换行内代码", "";
    Quote = 48, "切换引用", "";
    Bullet = 49, "切换无序列表", "";
    Numbered = 50, "切换有序列表", "";
    CodeBlock = 51, "插入代码块", "";
    Paragraph = 52, "设为正文", "";
    Heading1 = 53, "设为一级标题", "";
    Heading2 = 54, "设为二级标题", "";
    Heading3 = 55, "设为三级标题", "";
    Heading4 = 56, "设为四级标题", "";
    Heading5 = 57, "设为五级标题", "";
    Heading6 = 58, "设为六级标题", "";
    MarkdownLink = 59, "插入 Markdown 链接", "Ctrl+K";
    InsertTable = 60, "插入表格", "";
    AddRow = 61, "表格：在下方插入行", "";
    DeleteRow = 62, "表格：删除当前行", "";
    AddColumn = 63, "表格：在右侧插入列", "";
    DeleteColumn = 64, "表格：删除当前列", "";
    AlignLeft = 65, "表格：当前列左对齐", "";
    AlignCenter = 66, "表格：当前列居中", "";
    AlignRight = 67, "表格：当前列右对齐", "";
    CloseOthers = 68, "关闭其他标签页", "";
    CloseRight = 69, "关闭右侧标签页", "";
    CloseUnpinned = 70, "关闭所有未固定标签页", "";
    Callout = 71, "插入 Callout 提示块", "";
    Footnote = 72, "插入脚注", "";
    EditFootnote = 73, "编辑光标处的脚注", "";
    RevealInTree = 74, "在文件列表中显示当前文件", "";
    SelectNext = 79, "选择下一个相同文本", "Ctrl+D";
    SelectAll = 80, "选择所有相同文本", "Ctrl+Shift+L";
    MoveUp = 81, "上移当前行", "Alt+Up";
    MoveDown = 82, "下移当前行", "Alt+Down";
    CopyUp = 83, "向上复制当前行", "Alt+Shift+Up";
    CopyDown = 84, "向下复制当前行", "Alt+Shift+Down";
    OpenInTab = 85, "在新标签页中打开当前笔记", "";
    Tab1 = 86, "切换到第 1 个标签页", "Ctrl+1";
    Tab2 = 87, "切换到第 2 个标签页", "Ctrl+2";
    Tab3 = 88, "切换到第 3 个标签页", "Ctrl+3";
    Tab4 = 89, "切换到第 4 个标签页", "Ctrl+4";
    Tab5 = 90, "切换到第 5 个标签页", "Ctrl+5";
    Tab6 = 91, "切换到第 6 个标签页", "Ctrl+6";
    Tab7 = 92, "切换到第 7 个标签页", "Ctrl+7";
    Tab8 = 93, "切换到第 8 个标签页", "Ctrl+8";
    TabLast = 94, "切换到最后一个标签页", "Ctrl+9";
    DeleteLine = 95, "删除当前行", "Ctrl+Shift+K";
    SelectLine = 96, "选中当前行", "Alt+L";
    Comment = 98, "切换注释", "Ctrl+/";
    History = 99, "查看当前笔记版本历史", "";
    Conflict = 100, "比较并处理外部修改", "";
    Backup = 101, "备份当前笔记库", "";
    Restore = 102, "从备份恢复为新笔记库", "";
    ExportMarkdown = 103, "导出 Markdown 与关联笔记、附件", "";
    ExportHtml = 104, "导出 HTML（浏览器打印 / PDF）", "";
    Attachments = 105, "附件管理：引用、预览与清理", "";
    LinkHealth = 106, "检查本地链接健康", "";
    ReplaceAll = 107, "全库文本替换（先预览）", "";
    Focus = 109, "切换专注模式", "";
    Capture = 110, "快速记录（时间命名的新笔记）", "";
    TableEditor = 111, "可视化编辑光标所在表格", "";
    AgentAsk = 112, "发送当前笔记、PDF 或选区给 Agent", "";
    AgentPolish = 113, "Agent 润色选区或当前笔记", "";
    AgentSummary = 114, "Agent 摘要选区或当前笔记", "";
    NumberHeadings = 115, "切换当前文章标题自动编号", "";
    CleanupImages = 116, "清理未使用的图片（先预览）", "";
}

pub(super) fn command(id: usize) -> Option<&'static (usize, &'static str, &'static str)> {
    COMMANDS.iter().find(|entry| entry.0 == id)
}

impl Workspace {
    fn toggle_heading_numbering(&mut self, cx: &mut Context<Self>) {
        let Some(pane) = self.current_pane() else {
            return;
        };
        let path = pane.read(cx).current_path.clone();
        if path.as_os_str().is_empty() {
            self.notifications
                .publish("请先保存文章，再开启标题自动编号。".into());
            cx.notify();
            return;
        }
        let enabled = !self.ui.prefs.numbered_notes.remove(&path);
        if enabled {
            self.ui.prefs.numbered_notes.insert(path.clone());
        }
        let panes: Vec<_> = self
            .tabs
            .iter()
            .map(|t| t.pane.clone())
            .chain(self.views.split.iter().map(|s| s.pane.clone()))
            .collect();
        for pane in panes {
            pane.update(cx, |p, cx| {
                if p.current_path == path {
                    p.set_heading_numbering(enabled, cx);
                }
            });
        }
        self.persist_workspace(cx);
        cx.notify();
    }
    pub(super) fn filtered_commands(&self, cx: &App) -> Vec<(usize, &'static str, &'static str)> {
        let query = self.ui.command.read(cx).value().to_lowercase();
        COMMANDS
            .iter()
            .copied()
            .filter(|(_, text, shortcut)| {
                text.to_lowercase().contains(&query) || shortcut.to_lowercase().contains(&query)
            })
            .collect()
    }
    pub(super) fn open_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.command_open = true;
        self.ui.selected = 0;
        self.ui.command.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }
    pub(super) fn cycle_tab(
        &mut self,
        backwards: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.is_empty() {
            return;
        }
        let n = self.tabs.len();
        let i = self.active.unwrap_or(0);
        self.activate_tab((i + if backwards { n - 1 } else { 1 }) % n, window, cx);
    }
    fn wrap_selection(
        &mut self,
        left: &str,
        right: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ui.name_mode.is_some()
            || self.ui.quick_open
            || self.ui.settings
            || self.ui.property_focus.contains_focused(window, cx)
        {
            return;
        }
        if !self.ensure_active_note(window, cx) {
            return;
        }
        let Some(pane) = self.current_pane() else {
            return;
        };
        pane.update(cx, |pane, cx| {
            pane.reading = false;
            pane.editor.update(cx, |state, cx| {
                let range = state.selected_range();
                let text = state.value();
                if let Some(edit) =
                    inkstone_core::markdown_edit::inline_format(&text, range, left, right)
                {
                    state.apply_source_edit(
                        edit.range,
                        &edit.replacement,
                        edit.selection,
                        window,
                        cx,
                    );
                }
                state.focus(window, cx);
            });
            cx.notify();
        });
    }
    fn format_block(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.ui.name_mode.is_some()
            || self.ui.quick_open
            || self.ui.settings
            || self.ui.property_focus.contains_focused(window, cx)
            || !self.ensure_active_note(window, cx)
        {
            return;
        }
        use inkstone_core::markdown_edit::BlockFormat;
        let format = match id {
            48 => BlockFormat::Quote,
            49 => BlockFormat::Bullet,
            50 => BlockFormat::Numbered,
            51 => BlockFormat::Code,
            52 => BlockFormat::Heading(0),
            71 => BlockFormat::Callout,
            _ => BlockFormat::Heading((id - 52) as u8),
        };
        if let Some(pane) = self.current_pane() {
            pane.update(cx, |p, cx| {
                p.reading = false;
                p.editor.update(cx, |s, cx| {
                    if let Some(edit) = inkstone_core::markdown_edit::block_format(
                        &s.value(),
                        s.selected_range(),
                        format,
                    ) {
                        s.apply_source_edit(
                            edit.range,
                            &edit.replacement,
                            edit.selection,
                            window,
                            cx,
                        );
                        s.focus(window, cx);
                    }
                });
                cx.notify();
            });
        }
    }
    fn insert_footnote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ui.name_mode.is_some()
            || self.ui.quick_open
            || self.ui.settings
            || self.ui.property_focus.contains_focused(window, cx)
            || !self.ensure_active_note(window, cx)
        {
            return;
        }
        if let Some(pane) = self.current_pane() {
            pane.update(cx, |p, cx| {
                let mut inserted = false;
                p.editor.update(cx, |s, cx| {
                    if let Some(edit) = inkstone_core::markdown_edit::insert_footnote(
                        &s.value(),
                        s.selected_range(),
                    ) && s.apply_source_edit(
                        edit.range,
                        &edit.replacement,
                        edit.selection,
                        window,
                        cx,
                    ) {
                        p.reading = false;
                        inserted = true;
                        s.focus(window, cx);
                    }
                });
                if inserted {
                    p.open_new_footnote(window, cx);
                }
                cx.notify();
            });
        }
    }
    fn insert_link(&mut self, wiki: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.ui.name_mode.is_some()
            || self.ui.quick_open
            || self.ui.settings
            || self.ui.property_focus.contains_focused(window, cx)
            || !self.ensure_active_note(window, cx)
        {
            return;
        }
        if let Some(pane) = self.current_pane() {
            pane.update(cx, |p, cx| {
                p.reading = false;
                p.editor.update(cx, |s, cx| {
                    if let Some(edit) = inkstone_core::markdown_edit::insert_link(
                        &s.value(),
                        s.selected_range(),
                        wiki,
                    ) {
                        let applied = s.apply_source_edit(
                            edit.range,
                            &edit.replacement,
                            edit.selection,
                            window,
                            cx,
                        );
                        if applied && wiki {
                            s.request_completions(window, cx);
                        }
                        s.focus(window, cx);
                    }
                });
                cx.notify();
            });
        }
    }
    fn edit_table(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.ui.name_mode.is_some()
            || self.ui.quick_open
            || self.ui.settings
            || self.ui.property_focus.contains_focused(window, cx)
        {
            return;
        }
        if id == 60 && !self.ensure_active_note(window, cx) {
            return;
        }
        use inkstone_core::tables::Operation;
        let operation = match id {
            60 => Operation::Insert,
            61 => Operation::AddRow,
            62 => Operation::RemoveRow,
            63 => Operation::AddColumn,
            64 => Operation::RemoveColumn,
            65 => Operation::Left,
            66 => Operation::Center,
            _ => Operation::Right,
        };
        let mut applied = false;
        if let Some(pane) = self.current_pane() {
            pane.update(cx, |p, cx| {
                p.editor.update(cx, |s, cx| {
                    if let Some(edit) =
                        inkstone_core::tables::edit(&s.value(), s.selected_range(), operation)
                    {
                        applied = s.apply_source_edit(
                            edit.range,
                            &edit.replacement,
                            edit.selection,
                            window,
                            cx,
                        );
                        s.focus(window, cx);
                    }
                });
                if applied {
                    p.reading = false;
                }
                cx.notify();
            });
        }
        if !applied {
            self.notifications.publish(
                "请在独立表格的单元格中操作，并完成输入法组词；结构编辑暂支持最多 10 万个单元格。"
                    .into(),
            );
        }
    }
    pub(super) fn execute_command(
        &mut self,
        id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.command_open = false;
        use CommandId as Cmd;
        let Some(command) = Cmd::from_id(id) else {
            return;
        };
        match command {
            Cmd::AgentAsk | Cmd::AgentPolish | Cmd::AgentSummary => self.open_agent(id, window, cx),
            Cmd::NumberHeadings => self.toggle_heading_numbering(cx),
            Cmd::CleanupImages => self.open_unused_image_cleanup(window, cx),
            Cmd::NewNote => self.focus_new(window, cx),
            Cmd::OpenVault => self.choose_vault(window, cx),
            Cmd::QuickOpen => self.focus_search(false, window, cx),
            Cmd::FullSearch => self.focus_search(true, window, cx),
            Cmd::Save => self.save_current(window, cx),
            Cmd::SaveAll => self.save_all(window, cx),
            Cmd::CloseTab => self.close_tab(window, cx),
            Cmd::ToggleReading | Cmd::ToggleSource => {
                if let Some(pane) = self.current_pane() {
                    pane.update(cx, |pane, cx| {
                        if command == Cmd::ToggleReading {
                            pane.reading = !pane.reading;
                        } else {
                            pane.reading = false;
                            pane.live = !pane.live;
                        }
                        pane.focus_view(window, cx);
                        cx.notify();
                    });
                }
            }
            Cmd::Rename => self.prompt_name(NameMode::Rename, window, cx),
            Cmd::CreateFolder => self.prompt_name(NameMode::Folder, window, cx),
            Cmd::Trash => self.manage_note(true, window, cx),
            Cmd::SaveCopy => self.save_copy(window, cx),
            Cmd::ToggleLeft => {
                self.ui.prefs.left_open = self.ui.focus_mode || !self.ui.prefs.left_open;
                self.ui.focus_mode = false;
            }
            Cmd::ToggleRight => {
                self.ui.prefs.right_open = self.ui.focus_mode || !self.ui.prefs.right_open;
                self.ui.focus_mode = false;
            }
            Cmd::Focus => self.ui.focus_mode = !self.ui.focus_mode,
            Cmd::Capture => self.quick_capture(window, cx),
            Cmd::TableEditor => self.open_table_editor(window, cx),
            Cmd::Settings => {
                self.prepare_file_settings(window, cx);
                self.ui.settings = true;
                window.focus(&self.ui.modal_focus, cx);
            }
            Cmd::Bookmark => {
                if let Some(path) = self
                    .active
                    .and_then(|i| self.tabs.get(i))
                    .map(|t| t.path.clone())
                {
                    if self.ui.prefs.bookmarks.contains(&path) {
                        self.ui.prefs.bookmarks.retain(|p| p != &path);
                    } else {
                        self.ui.prefs.bookmarks.push(path);
                    }
                }
            }
            Cmd::Recovery => self.show_recovery_hub(window, cx),
            Cmd::History => self.open_history(window, cx),
            Cmd::Conflict => self.open_conflict_review(window, cx),
            Cmd::Backup => self.request_backup(window, cx),
            Cmd::Restore => self.choose_backup_restore(window, cx),
            Cmd::Attachments => self.open_attachment_manager(window, cx),
            Cmd::LinkHealth => self.open_link_health(window, cx),
            Cmd::ReplaceAll => self.open_bulk_edit(window, cx),
            Cmd::ExportMarkdown => {
                self.choose_export(inkstone_core::vault::export::Format::Markdown, window, cx)
            }
            Cmd::ExportHtml => {
                self.choose_export(inkstone_core::vault::export::Format::Html, window, cx)
            }
            Cmd::Reopen => {
                if let Some(closed) = self.ui.closed.pop() {
                    self.open_note_with_view(closed.view.path.clone(), Some(closed), window, cx);
                }
            }
            Cmd::Reveal => {
                if let Some(v) = &self.vault {
                    let path = self
                        .active
                        .and_then(|i| self.tabs.get(i))
                        .map(|t| v.root.join(&t.path))
                        .unwrap_or(v.root.clone());
                    cx.reveal_path(&path);
                }
            }
            Cmd::CopyPath => {
                if let Some(t) = self.active.and_then(|i| self.tabs.get(i)) {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        t.path.to_string_lossy().to_string(),
                    ));
                }
            }
            Cmd::Back => self.navigate(false, window, cx),
            Cmd::Forward => self.navigate(true, window, cx),
            Cmd::Theme => {
                let theme = if self.ui.prefs.light {
                    inkstone_core::preferences::ThemeMode::Dark
                } else {
                    inkstone_core::preferences::ThemeMode::Light
                };
                self.set_theme(theme, window, cx);
            }
            Cmd::FindReplace => {
                if let Some(pane) = self.current_pane() {
                    pane.update(cx, |pane, cx| {
                        pane.reading = false;
                        pane.editor.update(cx, |s, cx| {
                            s.open_search(true, cx);
                            s.focus(window, cx);
                        });
                        cx.notify();
                    });
                }
            }
            Cmd::Bold => self.wrap_selection("**", "**", window, cx),
            Cmd::Italic => self.wrap_selection("*", "*", window, cx),
            Cmd::WikiLink => self.insert_link(true, window, cx),
            Cmd::Pin => {
                if self.views.secondary_focused
                    && let Some(split) = &mut self.views.split
                {
                    split.pinned = !split.pinned;
                } else if let Some(tab) = self.active.and_then(|i| self.tabs.get_mut(i)) {
                    tab.pinned = !tab.pinned;
                }
            }
            Cmd::Attach => self.choose_attachments(window, cx),
            Cmd::SplitRight => self.split_active(false, window, cx),
            Cmd::SplitDown => self.split_active(true, window, cx),
            Cmd::CloseSplit => self.close_split(window, cx),
            Cmd::NewTab => self.new_blank(window, cx),
            Cmd::ToggleTask => {
                if self.ui.name_mode.is_none()
                    && !self.ui.quick_open
                    && !self.ui.settings
                    && !self.ui.property_focus.contains_focused(window, cx)
                    && self.ensure_active_note(window, cx)
                    && let Some(pane) = self.current_pane()
                {
                    pane.update(cx, |p, cx| p.toggle_task_line(window, cx));
                }
            }
            Cmd::ToggleFold | Cmd::FoldAll | Cmd::UnfoldAll => {
                if let Some(pane) = self.current_pane() {
                    pane.update(cx, |p, cx| {
                        p.fold_sections(
                            match command {
                                Cmd::FoldAll => Some(true),
                                Cmd::UnfoldAll => Some(false),
                                _ => None,
                            },
                            window,
                            cx,
                        )
                    });
                }
            }
            Cmd::Palette => self.open_commands(window, cx),
            Cmd::NextTab => self.cycle_tab(false, window, cx),
            Cmd::PreviousTab => self.cycle_tab(true, window, cx),
            Cmd::Duplicate => self.duplicate_current(window, cx),
            Cmd::Strike => self.wrap_selection("~~", "~~", window, cx),
            Cmd::Highlight => self.wrap_selection("==", "==", window, cx),
            Cmd::InlineCode => self.wrap_selection("`", "`", window, cx),
            Cmd::Quote
            | Cmd::Bullet
            | Cmd::Numbered
            | Cmd::CodeBlock
            | Cmd::Paragraph
            | Cmd::Heading1
            | Cmd::Heading2
            | Cmd::Heading3
            | Cmd::Heading4
            | Cmd::Heading5
            | Cmd::Heading6 => self.format_block(id, window, cx),
            Cmd::MarkdownLink => self.insert_link(false, window, cx),
            Cmd::InsertTable
            | Cmd::AddRow
            | Cmd::DeleteRow
            | Cmd::AddColumn
            | Cmd::DeleteColumn
            | Cmd::AlignLeft
            | Cmd::AlignCenter
            | Cmd::AlignRight => self.edit_table(id, window, cx),
            Cmd::CloseOthers | Cmd::CloseRight | Cmd::CloseUnpinned => self.close_tab_group(
                self.active.and_then(|i| self.tabs.get(i)).map(|t| t.id),
                id - Cmd::CloseOthers as usize,
                window,
                cx,
            ),
            Cmd::Callout => self.format_block(id, window, cx),
            Cmd::Footnote => self.insert_footnote(window, cx),
            Cmd::EditFootnote => {
                if let Some(pane) = self.current_pane() {
                    pane.update(cx, |p, cx| {
                        p.open_footnote(window, cx);
                    });
                }
            }
            Cmd::RevealInTree => {
                self.ui.focus_mode = false;
                self.ui.prefs.left_open = true;
                self.ui.left_mode = 0;
                self.reveal_current_file(cx);
            }
            Cmd::SelectNext | Cmd::SelectAll => {
                if let Some(pane) = self.current_pane() {
                    pane.update(cx, |pane, cx| {
                        if !pane.reading {
                            pane.editor.update(cx, |editor, cx| {
                                if command == Cmd::SelectNext {
                                    editor.select_next_occurrence(
                                        &gpui_base::input::SelectNextOccurrence,
                                        window,
                                        cx,
                                    );
                                } else {
                                    editor.select_all_occurrences(
                                        &gpui_base::input::SelectAllOccurrences,
                                        window,
                                        cx,
                                    );
                                }
                                editor.focus(window, cx);
                            });
                        }
                    });
                }
            }
            Cmd::MoveUp | Cmd::MoveDown => {
                if let Some(pane) = self.current_pane() {
                    pane.update(cx, |pane, cx| {
                        pane.move_lines(command == Cmd::MoveDown, window, cx)
                    });
                }
            }
            Cmd::CopyUp | Cmd::CopyDown => {
                if let Some(pane) = self.current_pane() {
                    pane.update(cx, |pane, cx| {
                        pane.copy_lines(command == Cmd::CopyDown, window, cx)
                    });
                }
            }
            Cmd::OpenInTab => self.open_current_note_in_new_tab(window, cx),
            Cmd::Comment => {
                if let Some(pane) = self.current_pane() {
                    pane.update(cx, |pane, cx| {
                        if !pane.reading {
                            pane.editor.update(cx, |editor, cx| {
                                editor.apply_selection_transform(
                                    inkstone_core::comments::toggle,
                                    window,
                                    cx,
                                );
                                editor.focus(window, cx);
                            });
                        }
                    });
                }
            }
            Cmd::DeleteLine | Cmd::SelectLine => {
                if let Some(pane) = self.current_pane() {
                    pane.update(cx, |pane, cx| {
                        if !pane.reading {
                            pane.editor.update(cx, |editor, cx| {
                                if command == Cmd::DeleteLine {
                                    editor.delete_lines(window, cx);
                                } else {
                                    editor.select_lines(window, cx);
                                }
                                editor.focus(window, cx);
                            });
                        }
                    });
                }
            }
            Cmd::Tab1
            | Cmd::Tab2
            | Cmd::Tab3
            | Cmd::Tab4
            | Cmd::Tab5
            | Cmd::Tab6
            | Cmd::Tab7
            | Cmd::Tab8
            | Cmd::TabLast => {
                let index = if command == Cmd::TabLast {
                    self.tabs.len().checked_sub(1)
                } else {
                    (id - (Cmd::Tab1 as usize) < self.tabs.len()).then_some(id - Cmd::Tab1 as usize)
                };
                if let Some(index) = index {
                    self.focus_primary(index, window, cx);
                }
            }
        }
        self.persist_workspace(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    #[test]
    fn command_ids_round_trip_without_reusing_retired_slots() {
        for &(id, _, _) in COMMANDS {
            assert_eq!(CommandId::from_id(id).unwrap() as usize, id);
        }
        for id in [28, 29, 43, 44, 75, 76, 77, 78, 97, 108, usize::MAX] {
            assert_eq!(CommandId::from_id(id), None);
        }
    }

    #[gpui::test]
    fn command_buttons_render_with_keyboard_selection(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| w.open_commands(window, cx))
            .unwrap();
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.simulate_resize(size(px(1000.), px(600.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        handle
            .update(&mut visual, |w, window, cx| {
                w.ui.command
                    .update(cx, |s, cx| s.set_value("专注", window, cx));
            })
            .unwrap();
        visual.update(|window, cx| window.draw(cx).clear(cx));
    }

    #[test]
    fn menu_labels_follow_stable_ids_across_removed_commands() {
        assert_eq!(command(31).unwrap().1, "向右分屏");
        assert_eq!(command(32).unwrap().1, "向下分屏");
        assert_eq!(command(42).unwrap().1, "复制当前笔记");
        assert_eq!(command(98).unwrap().1, "切换注释");
        assert!(command(28).is_none());
        assert!(command(usize::MAX).is_none());
        let ids: std::collections::HashSet<_> = COMMANDS.iter().map(|entry| entry.0).collect();
        assert_eq!(ids.len(), COMMANDS.len());
    }
}
