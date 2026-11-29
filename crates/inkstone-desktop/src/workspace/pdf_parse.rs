use super::*;
use gpui_component::{
    Disableable,
    button::{Button, ButtonVariants},
};
use inkstone_pdf::{ParseOptions, ParsedDocument, Stage, xberg};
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
                xberg::install(&app_dir().join("components"), || progress.check())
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
        let options = ParseOptions {
            layout: prefs.pdf_layout,
            tables: prefs.pdf_tables,
            ocr: prefs.pdf_ocr,
            formulas: prefs.pdf_formulas,
        };
        let target = path.clone();
        let retry = path.clone();
        self.enqueue_task(
            format!("pdf-parse-{path:?}"),
            format!("解析 PDF · {}", path.display()),
            move |progress| {
                let full = vault.file_path(&path)?;
                let stamp = std::fs::metadata(&full)?.modified()?;
                let attachment_stamp =
                    attachment_version(&inkstone_core::properties::parsed_markdown(&full))?;
                let staged = tempfile::tempdir()?;
                let document = inkstone_pdf::convert(
                    &full,
                    &app_dir().join("components"),
                    staged.path(),
                    &options,
                    paper_title(&full).as_deref(),
                    |stage| {
                        let (label, fraction) = match stage {
                            Stage::PrepareEngine => ("准备本地引擎", 0.15),
                            Stage::RecognizeFormulas => {
                                ("定位并识别独立公式 · 首次使用时下载模型", 0.35)
                            }
                            Stage::ExtractDocument => ("解析文档 · 首次使用时下载所需模型", 0.65),
                        };
                        progress.report(label, Some(fraction))
                    },
                    || progress.check(),
                )?;
                progress.report("保存 Markdown 附件", Some(0.90))?;
                let attachment =
                    stage_markdown(&full, staged.path(), document, || progress.check())?;
                Ok((attachment, stamp, attachment_stamp))
            },
            move |this, result, _| {
                let (attachment, stamp, attachment_stamp) = result?;
                let vault = this
                    .vault
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("笔记库已关闭"))?;
                anyhow::ensure!(
                    std::fs::metadata(vault.file_path(&target)?)?.modified()? == stamp,
                    "PDF 已更改，请重新解析"
                );
                let attachment_path = inkstone_core::properties::parsed_markdown(&target);
                anyhow::ensure!(
                    !this.tabs.iter().any(|tab| tab.path == attachment_path
                        && (tab.save.persistence.is_dirty() || tab.save.persistence.is_saving())),
                    "Markdown 附件有待保存的编辑，请保存后重新解析"
                );
                let full = vault.path(&attachment_path)?;
                anyhow::ensure!(
                    attachment_version(&full)? == attachment_stamp,
                    "解析期间 Markdown 附件已更改，请重新解析"
                );
                attachment.persist(full)?;
                this.refresh_requested = true;
                this.notifications
                    .publish(format!("已生成 Markdown 附件 · {}", target.display()));
                Ok(())
            },
            move |this, w, cx| this.parse_pdf(retry.clone(), w, cx),
            cx,
        );
    }

    pub(super) fn pdf_parse_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let installed = xberg::installed(&app_dir().join("components"));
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
                "生成可编辑 LaTeX 并保留原式截图。首次下载版面模型和约 179 MB 的公式模型",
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
                "生成 Markdown 附件"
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

fn attachment_version(path: &Path) -> std::io::Result<Option<(std::time::SystemTime, u64)>> {
    match std::fs::metadata(path) {
        Ok(meta) => Ok(Some((meta.modified()?, meta.len()))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn paper_title(source: &Path) -> Option<String> {
    let fields = attachment_properties::AttachmentProperties::open(source)
        .source
        .ok()??;
    inkstone_core::properties::parse(&fields)
        .into_iter()
        .find(|field| field.name == "title")
        .and_then(|field| serde_json::from_str::<String>(&field.value).ok())
}

/// Stage one portable file, so replacing the Markdown also replaces all its figures.
fn stage_markdown(
    source: &Path,
    staged: &Path,
    document: ParsedDocument,
    check: impl Fn() -> anyhow::Result<()>,
) -> anyhow::Result<tempfile::NamedTempFile> {
    use base64::{engine::general_purpose::STANDARD, write::EncoderWriter};
    use std::io::Write;
    let mut file = tempfile::Builder::new()
        .prefix(".inkstone-")
        .tempfile_in(source.parent().unwrap())?;
    let body = document.markdown();
    let mut offset = 0;
    for (target, name) in document.figures() {
        check()?;
        let prefix = &body[offset..target.start];
        // Keep the original equation caption as alt text for its embedded scan.
        let line_start = prefix.rfind('\n').map_or(0, |newline| newline + 1);
        let (before, label) = prefix.split_at(line_start);
        file.write_all(before.as_bytes())?;
        if name.starts_with("formula_") && label.starts_with("[原式 · ") {
            file.write_all(b"!")?;
        }
        file.write_all(label.as_bytes())?;
        let ext = name.rsplit_once('.').unwrap().1;
        let mime = match ext {
            "jpg" => "jpeg",
            "tif" => "tiff",
            other => other,
        };
        write!(file, "data:image/{mime};base64,")?;
        let mut encoder = EncoderWriter::new(&mut file, &STANDARD);
        std::io::copy(&mut std::fs::File::open(staged.join(name))?, &mut encoder)?;
        encoder.finish()?;
        offset = target.end;
    }
    file.write_all(&body.as_bytes()[offset..])?;
    file.as_file().sync_all()?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn paper_title_reads_the_attachment_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = dir.path().join("paper.pdf");
        std::fs::write(
            inkstone_core::properties::sidecar(&pdf),
            "---\ntitle: A long title\n---\n",
        )
        .unwrap();
        assert_eq!(paper_title(&pdf).as_deref(), Some("A long title"));
    }

    #[test]
    fn attachment_embeds_figures_without_writing_a_sibling_note() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = dir.path().join("paper.pdf");
        std::fs::write(dir.path().join("image_0.png"), b"figure").unwrap();
        std::fs::write(dir.path().join("formula_1.png"), b"x").unwrap();
        let document = ParsedDocument::from_markdown(
            "caption\n![](image_0.png)\n正文 [原式 · 保留]\r\n![](formula_1.png)\n[原式 · 第 2 页](formula_1.png)".into(),
            dir.path(),
            || Ok(()),
        )
        .unwrap();
        let file = stage_markdown(&pdf, dir.path(), document, || Ok(())).unwrap();
        assert_eq!(
            std::fs::read_to_string(file.path()).unwrap(),
            "caption\n![](data:image/png;base64,ZmlndXJl)\n正文 [原式 · 保留]\r\n![](data:image/png;base64,eA==)\n![原式 · 第 2 页](data:image/png;base64,eA==)"
        );
        assert!(!dir.path().join("paper.md").exists());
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
        let work = tempfile::tempdir()?;
        let document = inkstone_pdf::convert(
            &source,
            &app_dir().join("components"),
            work.path(),
            &ParseOptions {
                layout: true,
                tables: true,
                ocr: false,
                formulas: true,
            },
            paper_title(&source).as_deref(),
            |_| Ok(()),
            || Ok(()),
        )?;
        let equations = std::fs::read_dir(work.path())?
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("formula_"))
            .count();
        assert!(equations > 0);
        let body = document.markdown();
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
            equations
        );
        stage_markdown(&root.join("paper.pdf"), work.path(), document, || Ok(()))?
            .persist(root.join("自动识别.md"))?;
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
        let output =
            std::fs::read_to_string(inkstone_core::properties::parsed_markdown(&root.join(pdf)))
                .unwrap();
        assert!(output.contains("Inkstone reader") && output.contains("INKSTONE notes"));
    }
}
