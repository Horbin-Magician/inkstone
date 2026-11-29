use super::*;
use gpui_component::{
    Disableable,
    button::{Button, ButtonVariants},
};
use std::path::Path;

impl Workspace {
    pub(super) fn open_pdf_parse(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ui.settings = true;
        self.select_settings_tab(11, window, cx);
        self.ui.parse_target = Some(path);
        window.focus(&self.ui.modal_focus, cx);
        cx.notify();
    }

    fn choose_parse_pdf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let generation = self.generation;
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择库内 PDF".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = dialog.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        // Vault roots are canonical, including the verbatim prefix on Windows.
                        let selected = paths.first().and_then(|path| path.canonicalize().ok());
                        let path = selected
                            .as_ref()
                            .and_then(|p| p.strip_prefix(&vault.root).ok())
                            .filter(|p| pdf_preview::is_pdf(p) && vault.file_path(p).is_ok());
                        if let Some(path) = path {
                            this.ui.parse_target = Some(path.to_owned());
                        } else {
                            this.notifications
                                .publish("请选择当前笔记库中的 PDF 文件".into());
                        }
                    }
                    Ok(Ok(None)) => return,
                    _ => this.notifications.publish("无法打开文件选择器".into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn install_xberg(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ui.settings = false;
        self.show_background_tasks(window, cx);
        self.enqueue_task(
            "xberg-install".into(),
            "安装 Xberg 引擎".into(),
            |progress| {
                progress.stage("下载并校验引擎")?;
                xberg::install(|| progress.check())
            },
            |this, result, _| {
                result?;
                this.notifications.publish("Xberg 引擎已就绪".into());
                Ok(())
            },
            |this, window, cx| this.install_xberg(window, cx),
            cx,
        );
    }

    fn parse_pdf(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        self.ui.settings = false;
        self.show_background_tasks(window, cx);
        let prefs = &self.ui.prefs;
        let (layout, tables, ocr) = (prefs.pdf_layout, prefs.pdf_tables, prefs.pdf_ocr);
        let formulas = prefs.pdf_formulas;
        let target = path.clone();
        let retry = path.clone();
        let folder = prefs.locations.directory(Some(&path), false);
        self.enqueue_task(
            format!("pdf-parse-{path:?}"),
            format!("解析 PDF · {}", path.display()),
            move |progress| {
                let folder = folder.map_err(anyhow::Error::msg)?;
                let full = vault.file_path(&path)?;
                let stamp = std::fs::metadata(&full)?.modified()?;
                progress.stage("准备本地引擎")?;
                xberg::install(|| progress.check())?;
                let staged = tempfile::tempdir()?;
                let records = if formulas {
                    progress.stage("定位并识别独立公式 · 首次使用时下载运行环境和模型")?;
                    formula::recognize(&full, staged.path(), || progress.check())?
                } else {
                    Vec::new()
                };
                let input = if records.is_empty() {
                    full.clone()
                } else {
                    staged.path().join("marked.pdf")
                };
                progress.stage("解析文档 · 首次使用时下载所需模型")?;
                let body = xberg::extract(&input, layout, tables, ocr, staged.path(), || {
                    progress.check()
                })?;
                let body = formula::insert(body, &records);
                let body = restore_paper_title(&full, body);
                let (body, figures) =
                    link_figures(&vault, &folder, staged.path(), body, || progress.check())?;
                Ok((folder, body, figures, stamp))
            },
            move |this, result, _| {
                let (folder, body, figures, stamp) = result?;
                let vault = this
                    .vault
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("笔记库已关闭"))?;
                anyhow::ensure!(
                    std::fs::metadata(vault.file_path(&target)?)?.modified()? == stamp,
                    "PDF 已更改，请重新解析"
                );
                let reserved: Vec<_> = this.tabs.iter().map(|t| t.path.clone()).collect();
                let note = save_note(vault, &folder, &target, &body, &reserved)?;
                if let Some(figures) = figures {
                    let _ = figures.keep();
                }
                this.changed_paths.insert(note.clone());
                this.refresh_requested = true;
                this.structure_changed = true;
                this.notifications
                    .publish(format!("已生成笔记 · {}", note.display()));
                Ok(())
            },
            move |this, w, cx| this.parse_pdf(retry.clone(), w, cx),
            cx,
        );
    }

    pub(super) fn pdf_parse_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let installed = xberg::installed();
        let engine = self.settings_row(
            "pdf-engine-row",
            "Xberg 本地引擎",
            &format!(
                "v{} · {}",
                xberg::VERSION,
                if installed {
                    "已安装，可在本机解析文档"
                } else if cfg!(windows) {
                    "可选组件，下载约 64 MB"
                } else {
                    "可选组件，下载约 55 MB"
                }
            ),
            Button::new("pdf-engine-install")
                .label(if installed {
                    "已安装"
                } else {
                    "下载引擎"
                })
                .disabled(installed)
                .on_click(cx.listener(|this, _, w, cx| this.install_xberg(w, cx))),
            false,
            14.,
        );
        let prefs = &self.ui.prefs;
        let mut options = Vec::new();
        for (id, title, hint, checked) in [
            (
                "pdf-layout-row",
                "论文版面",
                "识别标题和分栏，恢复正文顺序。约 169 MB",
                prefs.pdf_layout,
            ),
            (
                "pdf-table-row",
                "表格结构",
                "恢复行列与单元格，同时使用版面模型。约 30 MB",
                prefs.pdf_tables,
            ),
            (
                "pdf-formula-row",
                "独立公式",
                "生成可编辑 LaTeX 并保留原式截图。首次下载运行环境、版面模型和约 179 MB 的公式模型",
                prefs.pdf_formulas,
            ),
            (
                "pdf-ocr-row",
                "中文扫描识别",
                "识别扫描页中的中英文文字。约 31 MB",
                prefs.pdf_ocr,
            ),
        ] {
            let switch = settings_ui::setting_switch((ElementId::from(id), "switch"))
                .accessibility_label(title)
                .checked(checked)
                .on_click(cx.listener(move |this, value: &bool, _, cx| {
                    match id {
                        "pdf-layout-row" => {
                            this.ui.prefs.pdf_layout = *value;
                            if !value {
                                this.ui.prefs.pdf_tables = false;
                            }
                        }
                        "pdf-table-row" => {
                            this.ui.prefs.pdf_tables = *value;
                            if *value {
                                this.ui.prefs.pdf_layout = true;
                            }
                        }
                        "pdf-formula-row" => this.ui.prefs.pdf_formulas = *value,
                        _ => this.ui.prefs.pdf_ocr = *value,
                    }
                    this.persist_workspace(cx);
                    cx.notify();
                }));
            options.push(self.settings_row(id, title, hint, switch, !options.is_empty(), 12.));
        }
        let target = self.ui.parse_target.clone().or_else(|| {
            self.active
                .and_then(|i| self.tabs.get(i))
                .map(|t| t.path.clone())
                .filter(|p| pdf_preview::is_pdf(p))
        });
        let name = target
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "从当前笔记库中选择 PDF".into());
        let action = Button::new("pdf-parse-start")
            .debug_selector(|| "pdf-conversion-action".into())
            .primary()
            .label(if installed {
                "生成笔记"
            } else {
                "下载并解析"
            })
            .disabled(target.is_none() || self.vault.is_none())
            .on_click(cx.listener(move |this, _, w, cx| {
                if let Some(path) = &target {
                    this.parse_pdf(path.clone(), w, cx);
                }
            }));
        let pick = Button::new("pdf-pick")
            .label("选择文件")
            .disabled(self.vault.is_none())
            .on_click(cx.listener(|this, _, w, cx| this.choose_parse_pdf(w, cx)));
        let output = self.settings_row(
            "pdf-target-row",
            "源文件",
            &name,
            div().flex().gap_2().child(pick).child(action),
            false,
            14.,
        );
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(self.settings_nav(cx))
            .child(
                self.settings_content()
                    .gap_2()
                    .child(self.settings_title("PDF 解析"))
                    .child(self.settings_group("本地组件", vec![engine]))
                    .child(self.settings_group("输出 Markdown", vec![output]))
                    .child(self.settings_group("按需模型 · 首次解析时下载", options)),
            )
            .into_any_element()
    }
}

// Join a line-wrapped title only when the local paper record confirms every word.
fn restore_paper_title(source: &Path, mut markdown: String) -> String {
    let props = attachment_properties::AttachmentProperties::open(source);
    let Ok(Some(fields)) = props.source else {
        return markdown;
    };
    let title = inkstone_core::properties::parse(&fields)
        .into_iter()
        .find(|field| field.name == "title")
        .and_then(|field| serde_json::from_str::<String>(&field.value).ok());
    let Some(title) = title else {
        return markdown;
    };
    let mut offset = 0;
    let mut start = None;
    let mut joined = String::new();
    for line in markdown.split_inclusive('\n') {
        let text = line.trim_end();
        if let Some(part) = text.strip_prefix("# ") {
            let first = *start.get_or_insert(offset);
            if !joined.is_empty() {
                joined.push(' ');
            }
            joined.push_str(part);
            if joined.split_whitespace().eq(title.split_whitespace()) {
                markdown.replace_range(first..offset + text.len(), &format!("# {joined}"));
                break;
            }
        } else if start.is_some() && !text.is_empty() {
            break;
        }
        offset += line.len();
    }
    markdown
}

/// Commit this uniquely owned directory only after the note has been created.
fn link_figures(
    vault: &Vault,
    folder: &Path,
    staged: &Path,
    body: String,
    check: impl Fn() -> anyhow::Result<()>,
) -> anyhow::Result<(String, Option<tempfile::TempDir>)> {
    use std::sync::LazyLock;
    static FIGURE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?m)^(!\[\]|\[原式 · 第 [0-9]+ 页\])\(((?:image|formula)_[0-9]+\.(?:png|jpe?g|webp|gif|bmp|tiff?))\)\r?$")
            .unwrap()
    });
    let mut figures: Option<tempfile::TempDir> = None;
    let mut result = String::new();
    let mut offset = 0;
    for image in FIGURE.captures_iter(&body) {
        check()?;
        let name = &image[2];
        let source = staged.join(name);
        if !source.is_file() {
            continue;
        }
        if figures.is_none() {
            let parent = if folder.as_os_str().is_empty() {
                vault.root.clone()
            } else {
                vault.folder_path(folder)?
            };
            std::fs::create_dir_all(&parent)?;
            figures = Some(
                tempfile::Builder::new()
                    .prefix("PDF-figures-")
                    .tempdir_in(parent)?,
            );
        }
        let directory = figures.as_ref().unwrap().path();
        let dest = directory.join(name);
        if !dest.exists() {
            std::fs::copy(source, &dest)?;
        }
        let marker = image.get(0).unwrap();
        result.push_str(&body[offset..marker.start()]);
        result.push_str(&format!(
            "{}(./{}/{name})",
            &image[1],
            directory.file_name().unwrap().to_string_lossy()
        ));
        offset = marker.end();
    }
    if figures.is_none() {
        return Ok((body, None));
    }
    result.push_str(&body[offset..]);
    Ok((result, figures))
}

fn save_note(
    vault: &Vault,
    folder: &Path,
    source: &Path,
    body: &str,
    reserved: &[PathBuf],
) -> anyhow::Result<PathBuf> {
    use inkstone_core::locations::{LinkFormat, attachment_link};
    let stem = source
        .file_stem()
        .ok_or_else(|| anyhow::anyhow!("无效的 PDF 文件名"))?
        .to_string_lossy();
    for serial in 1.. {
        let name = if serial == 1 {
            format!("{stem}.md")
        } else {
            format!("{stem} {serial}.md")
        };
        let note = folder.join(name);
        let full = vault.path(&note)?;
        if reserved
            .iter()
            .any(|p| p.to_string_lossy().to_lowercase() == note.to_string_lossy().to_lowercase())
            || full.try_exists()?
        {
            continue;
        }
        let link = attachment_link(&note, source, &[], LinkFormat::Relative, true, false);
        match vault.create(&note, &format!("来源：{link}\n\n{body}\n")) {
            Ok(_) => return Ok(note),
            Err(VaultError::Conflict { .. }) => continue,
            Err(error) => return Err(error.into()),
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn converted_note_preserves_existing_and_unsaved_names() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        std::fs::create_dir_all(root.join("PDF")).unwrap();
        let vault = Vault::open(&root, dir.path().join("recovery")).unwrap();
        std::fs::write(root.join("论文.md"), "existing").unwrap();
        let note = save_note(
            &vault,
            Path::new(""),
            Path::new("PDF/论文.pdf"),
            "正文",
            &["论文 2.md".into()],
        )
        .unwrap();
        assert_eq!(note, Path::new("论文 3.md"));
        let text = std::fs::read_to_string(root.join(note)).unwrap();
        assert!(text.contains("论文.pdf") && text.contains("正文"));
        assert_eq!(
            std::fs::read_to_string(root.join("论文.md")).unwrap(),
            "existing"
        );
    }

    #[test]
    fn paper_title_is_joined_only_when_the_metadata_matches() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = dir.path().join("paper.pdf");
        std::fs::write(
            inkstone_core::properties::sidecar(&pdf),
            "---\ntitle: A long title\n---\n",
        )
        .unwrap();
        assert_eq!(
            restore_paper_title(&pdf, "# A long\n\n# title\n\nBody".into()),
            "# A long title\n\nBody"
        );
        let other = "# First chapter\n\n# Second chapter";
        assert_eq!(restore_paper_title(&pdf, other.into()), other);
    }

    #[test]
    fn inline_figures_resolve_and_are_rolled_back_until_the_note_is_saved() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        std::fs::create_dir(&root).unwrap();
        let vault = Vault::open(&root, dir.path().join("recovery")).unwrap();
        let staged = tempfile::tempdir().unwrap();
        std::fs::write(staged.path().join("image_0.png"), b"figure").unwrap();
        let (body, figures) = link_figures(
            &vault,
            Path::new("notes"),
            staged.path(),
            "caption

![](image_0.png)
"
            .into(),
            || Ok(()),
        )
        .unwrap();
        let target = body
            .lines()
            .last()
            .unwrap()
            .strip_prefix("![](")
            .unwrap()
            .strip_suffix(')')
            .unwrap();
        let file = root.join("notes").join(target);
        assert_eq!(std::fs::read(&file).unwrap(), b"figure");
        drop(figures);
        assert!(!file.exists());
    }

    #[test]
    #[ignore = "requires INKSTONE_FORMULA_PDF, downloads optional components"]
    fn convert_formula_paper() -> anyhow::Result<()> {
        let source = PathBuf::from(std::env::var("INKSTONE_FORMULA_PDF")?).canonicalize()?;
        let temp = tempfile::tempdir()?;
        let root = std::env::var_os("INKSTONE_FORMULA_OUTPUT")
            .map(PathBuf::from)
            .unwrap_or_else(|| temp.path().join("vault"));
        std::fs::create_dir_all(&root)?;
        let vault = Vault::open(&root, temp.path().join("recovery"))?;
        let work = tempfile::tempdir()?;
        let records = formula::recognize(&source, work.path(), || Ok(()))?;
        assert!(!records.is_empty());
        xberg::install(|| Ok(()))?;
        let body = xberg::extract(
            &work.path().join("marked.pdf"),
            true,
            true,
            false,
            work.path(),
            || Ok(()),
        )?;
        let body = restore_paper_title(&source, formula::insert(body, &records));
        let (body, assets) = link_figures(&vault, Path::new(""), work.path(), body, || Ok(()))?;
        for (offset, _) in body.match_indices("[原式 · ") {
            let end = body[..offset].trim_end().strip_suffix("$$").unwrap();
            let (_, latex) = end.rsplit_once("\n$$\n").unwrap();
            inkstone_core::graphics::prepare(
                inkstone_core::graphics::Kind::BlockMath,
                latex.trim(),
                true,
            )?;
        }
        assert_eq!(
            body.lines()
                .filter(|line| line.starts_with("[原式 · "))
                .count(),
            records.len()
        );
        for line in body.lines().filter(|line| line.starts_with("[原式 · ")) {
            let (_, link) = line.split_once("](").unwrap();
            assert!(root.join(link.trim_end_matches(')')).is_file());
        }
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join("自动识别.md"))
            .and_then(|mut file| std::io::Write::write_all(&mut file, body.as_bytes()))?;
        if let Some(dir) = assets {
            let _ = dir.keep();
        }
        Ok(())
    }

    #[gpui::test]
    fn pdf_picker_resolves_library_paths_and_rejects_external_files(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        std::fs::create_dir_all(root.join("papers")).unwrap();
        std::fs::write(root.join("paper.pdf"), b"sample").unwrap();
        std::fs::write(dir.path().join("external.pdf"), b"external").unwrap();
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, win, cx| w.load_vault(root.clone(), win, cx))
            .unwrap();
        cx.run_until_parked();
        for (selected, expected) in [
            (dir.path().join("external.pdf"), None),
            (
                root.join("papers/../paper.pdf"),
                Some(PathBuf::from("paper.pdf")),
            ),
        ] {
            handle
                .update(cx, |w, win, cx| w.choose_parse_pdf(win, cx))
                .unwrap();
            cx.simulate_path_prompt_response(|_| Some(vec![selected]));
            cx.run_until_parked();
            handle
                .update(cx, |w, _, _| assert_eq!(w.ui.parse_target, expected))
                .unwrap();
        }
    }

    #[gpui::test]
    #[ignore = "downloads the pinned platform CLI and layout models"]
    fn real_pdf_conversion_from_settings(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("vault");
        std::fs::create_dir(&root).unwrap();
        let pdf = PathBuf::from("论文.pdf");
        std::fs::write(
            root.join(&pdf),
            include_bytes!("../../tests/fixtures/two-pages.pdf"),
        )
        .unwrap();
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, win, cx| w.load_vault(root.clone(), win, cx))
            .unwrap();
        cx.run_until_parked();
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.simulate_resize(size(px(1180.), px(960.)));
        handle
            .update(&mut visual, |w, win, cx| {
                w.open_pdf_parse(pdf.clone(), win, cx)
            })
            .unwrap();
        visual.update(|win, cx| win.draw(cx).clear(cx));
        let start = visual
            .debug_bounds("pdf-conversion-action")
            .unwrap()
            .center();
        visual.simulate_click(start, Modifiers::default());
        cx.run_until_parked();
        let output = std::fs::read_to_string(root.join("论文.md")).unwrap();
        assert!(output.contains("Inkstone reader") && output.contains("INKSTONE notes"));
    }
}
