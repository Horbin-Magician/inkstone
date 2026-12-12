use super::*;
use gpui_component::{Disableable, button::Button};
use inkstone_pdf::{ParseOptions, ParsedDocument, Stage, xberg};
use std::path::Path;

enum Conversion {
    Existing,
    Missing(Vec<&'static str>),
    Ready {
        attachment: tempfile::NamedTempFile,
        stamp: std::time::SystemTime,
        attachment_stamp: Option<(std::time::SystemTime, u64)>,
    },
}

impl Workspace {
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

    pub(super) fn parse_pdf(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.show_background_tasks(window, cx);
        self.queue_pdf_parse(path, false, cx);
    }

    pub(super) fn queue_pdf_parse(
        &mut self,
        path: PathBuf,
        automatic: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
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
                let components = app_dir().join("components");
                if automatic {
                    if attachment_stamp.is_some() {
                        return Ok(Conversion::Existing);
                    }
                    let missing = options.missing_components(&components);
                    if !missing.is_empty() {
                        return Ok(Conversion::Missing(missing));
                    }
                }
                let staged = tempfile::tempdir()?;
                let document = inkstone_pdf::convert(
                    &full,
                    &components,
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
                Ok(Conversion::Ready {
                    attachment,
                    stamp,
                    attachment_stamp,
                })
            },
            move |this, result, _| {
                let (attachment, stamp, attachment_stamp) = match result? {
                    Conversion::Existing => return Ok(()),
                    Conversion::Missing(components) => {
                        this.ui.pdf_download_notice = true;
                        anyhow::bail!(
                            "尚未下载{}。点击「重试」下载并解析。",
                            components.join("、")
                        );
                    }
                    Conversion::Ready {
                        attachment,
                        stamp,
                        attachment_stamp,
                    } => (attachment, stamp, attachment_stamp),
                };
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
                anyhow::ensure!(
                    this.file_writes.can_start_exclusive_operation(),
                    "正在处理文件，请稍后重试"
                );
                let output = publish_markdown(
                    vault,
                    &attachment_path,
                    attachment,
                    attachment_stamp.is_some(),
                    |candidate| this.tabs.iter().any(|tab| tab.path == candidate),
                )?;
                this.refresh_requested = true;
                if output == attachment_path {
                    this.notifications
                        .publish(format!("已生成 Markdown 附件 · {}", target.display()));
                } else {
                    this.structure_changed = true;
                    this.schedule_auto_sync(true);
                    this.notifications
                        .publish(format!("保留原附件，新解析稿已另存为 {}", output.display()));
                }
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
        let auto = self.settings_row(
            "pdf-auto-import",
            "自动处理新导入的 PDF",
            "识别元信息并生成 Markdown 附件。缺少组件时提醒下载。",
            settings_ui::setting_switch("pdf-auto-import-switch")
                .accessibility_label("自动处理新导入的 PDF")
                .checked(prefs.pdf_auto_import)
                .on_click(cx.listener(|this, value: &bool, _, cx| {
                    this.ui.prefs.pdf_auto_import = *value;
                    this.persist_workspace(cx);
                    cx.notify();
                })),
            false,
            14.,
        );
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
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(self.settings_nav(cx))
            .child(
                self.settings_content()
                    .gap_2()
                    .child(self.settings_title("PDF 解析"))
                    .child(self.settings_group("导入", vec![auto]))
                    .child(self.settings_group("本地组件", vec![engine]))
                    .child(self.settings_group("按需模型 · 首次解析时下载", options)),
            )
            .into_any_element()
    }
}

// A previously generated attachment may have become a hand-edited note.
// Never replace it, including when two windows finish their first parse together.
fn publish_markdown(
    vault: &Vault,
    attachment: &Path,
    mut staged: tempfile::NamedTempFile,
    existing: bool,
    reserved: impl Fn(&Path) -> bool,
) -> anyhow::Result<PathBuf> {
    if !existing {
        staged.persist_noclobber(vault.path(attachment)?)?;
        return Ok(attachment.to_owned());
    }
    let stem = inkstone_core::properties::copy_stem(attachment);
    for serial in 1u64.. {
        let path = attachment.with_file_name(format!("{stem}-{serial}.md"));
        if reserved(&path) {
            continue;
        }
        match staged.persist_noclobber(vault.path(&path)?) {
            Ok(_) => return Ok(path),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => staged = e.file,
            Err(e) => return Err(e.into()),
        }
    }
    unreachable!()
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
    fn reparse_keeps_edits_and_never_clobbers_another_writer() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        std::fs::create_dir(&root).unwrap();
        let vault = Vault::open(&root, dir.path().join("recovery")).unwrap();
        let path = inkstone_core::properties::parsed_markdown(Path::new("paper.pdf"));
        let staged = || {
            let file = tempfile::NamedTempFile::new_in(&root).unwrap();
            std::fs::write(file.path(), "new").unwrap();
            file
        };
        assert_eq!(
            publish_markdown(&vault, &path, staged(), false, |_| false).unwrap(),
            path
        );
        std::fs::write(root.join(&path), "edited").unwrap();
        assert!(publish_markdown(&vault, &path, staged(), false, |_| false).is_err());
        std::fs::write(root.join("paper-解析稿-1.md"), "other").unwrap();
        let output = publish_markdown(&vault, &path, staged(), true, |p| {
            p == Path::new("paper-解析稿-2.md")
        })
        .unwrap();
        assert_eq!(output, Path::new("paper-解析稿-3.md"));
        assert_eq!(vault.read(&output).unwrap().unwrap(), "new");
        assert_eq!(vault.read(&path).unwrap().unwrap(), "edited");
        assert_eq!(
            std::fs::read(root.join("paper-解析稿-1.md")).unwrap(),
            b"other"
        );
    }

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
    fn pdf_import_respects_preferences_and_reports_missing_components(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("vault");
        std::fs::create_dir(&root).unwrap();
        let source = temp.path().join("paper.PDF");
        std::fs::write(
            &source,
            include_bytes!("../../tests/fixtures/two-pages.pdf"),
        )
        .unwrap();
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, win, cx| w.load_vault(root.clone(), win, cx))
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, win, cx| {
                assert!(w.ui.prefs.pdf_auto_import);
                w.ui.prefs.pdf_auto_import = false;
                w.import_tree_files(vec![source.clone()], PathBuf::new(), win, cx);
            })
            .unwrap();
        cx.run_until_parked();
        assert!(root.join("paper.PDF").exists());
        assert!(!inkstone_core::properties::sidecar(&root.join("paper.PDF")).exists());
        handle
            .update(cx, |w, win, cx| {
                assert!(!w.ui.pdf_download_notice);
                w.ui.prefs.pdf_auto_import = true;
                let new = temp.path().join("new.PDF");
                std::fs::copy(&source, &new).unwrap();
                w.import_tree_files(vec![new], PathBuf::new(), win, cx);
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, _, _| {
                assert!(w.ui.pdf_download_notice);
                assert!(!w.ui.background_tasks_open);
            })
            .unwrap();
        assert!(!inkstone_core::properties::parsed_markdown(&root.join("new.PDF")).exists());
    }

    #[gpui::test]
    #[ignore = "requires packaged PDFium and the pinned platform CLI"]
    fn imported_pdf_generates_metadata_and_markdown(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("vault");
        std::fs::create_dir(&root).unwrap();
        let pdf = PathBuf::from("论文.pdf");
        std::fs::write(
            temp.path().join(&pdf),
            include_bytes!("../../tests/fixtures/two-pages.pdf"),
        )
        .unwrap();
        xberg::install(&app_dir().join("components"), || Ok(())).unwrap();
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, win, cx| w.load_vault(root.clone(), win, cx))
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, win, cx| {
                w.ui.prefs.pdf_layout = false;
                w.ui.prefs.pdf_tables = false;
                w.import_tree_files(vec![temp.path().join(&pdf)], PathBuf::new(), win, cx);
            })
            .unwrap();
        cx.run_until_parked();
        let metadata =
            std::fs::read_to_string(inkstone_core::properties::sidecar(&root.join(&pdf))).unwrap();
        assert!(metadata.contains("page_count: 2"));
        let output =
            std::fs::read_to_string(inkstone_core::properties::parsed_markdown(&root.join(pdf)))
                .unwrap();
        assert!(output.contains("Inkstone reader") && output.contains("INKSTONE notes"));
    }
}
