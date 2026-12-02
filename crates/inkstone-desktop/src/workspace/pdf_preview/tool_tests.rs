use super::*;
use core::prelude::v1::test;

fn open(pdf: &Path, cx: &mut TestAppContext) -> (WindowHandle<Reader>, VisualTestContext) {
    open_at_size(pdf, size(px(900.), px(700.)), cx)
}

fn open_at_size(
    pdf: &Path,
    viewport: Size<Pixels>,
    cx: &mut TestAppContext,
) -> (WindowHandle<Reader>, VisualTestContext) {
    let handle = cx.add_window(|w, cx| Reader::new(pdf.to_owned(), w, cx));
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(viewport);
    for _ in 0..300 {
        visual.executor().advance_clock(Duration::from_millis(15));
        visual.run_until_parked();
        visual.update(|w, cx| w.draw(cx).clear(cx));
        if visual.debug_bounds("pdf-page-0").is_some() {
            return (handle, visual);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("first PDF page did not render");
}
fn click(v: &mut VisualTestContext, id: &'static str) {
    v.update(|w, cx| w.draw(cx).clear(cx));
    let pos = v
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("missing {id}"))
        .center();
    v.simulate_click(pos, Modifiers::default());
}
fn fixture(dir: &Path) -> PathBuf {
    let pdf = dir.join("paper.pdf");
    std::fs::write(
        &pdf,
        include_bytes!("../../../tests/fixtures/two-pages.pdf"),
    )
    .unwrap();
    pdf
}
#[gpui::test]
fn find_controls_fit_a_narrow_reader_and_keep_keyboard_focus(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(init);
    let dir = tempfile::tempdir().unwrap();
    let (requests, _commands) = std::sync::mpsc::channel();
    let (responses, results) = async_channel::unbounded();
    let reader = cx.add_window(|w, cx| {
        Reader::with_worker(&dir.path().join("test.pdf"), requests, results, w, cx)
    });
    let mut view = VisualTestContext::from_window(reader.into(), cx);
    view.simulate_resize(size(px(320.), px(600.)));
    reader
        .update(&mut view, |r, w, cx| r.open_find(w, cx))
        .unwrap();
    view.update(|w, cx| w.draw(cx).clear(cx));
    view.simulate_input("test");
    let generation = reader
        .read_with(&view, |r, cx| {
            assert_eq!(r.query.read(cx).value().as_ref(), "test");
            r.generation
        })
        .unwrap();
    responses
        .try_send(Response::Matches(
            generation,
            Ok(vec![
                Hit {
                    page: 0,
                    bytes: 0..4,
                },
                Hit {
                    page: 0,
                    bytes: 8..12,
                },
            ]),
        ))
        .unwrap();
    view.run_until_parked();
    view.update(|w, cx| w.draw(cx).clear(cx));
    let field = view.debug_bounds("pdf-find").unwrap();
    assert!(field.left() >= px(0.) && field.right() <= px(320.));
    for id in ["prev-match", "next-match", "close-find"] {
        assert!(field.contains(&view.debug_bounds(id).unwrap().center()));
    }
    let markup = view.debug_bounds("pdf-markup-toggle").unwrap();
    assert!(field.top() <= markup.center().y && markup.center().y <= field.bottom());
    click(&mut view, "next-match");
    reader
        .update(&mut view, |r, w, cx| {
            assert_eq!(r.current, 1);
            assert!(r.query.read(cx).focus_handle(cx).is_focused(w));
        })
        .unwrap();
    view.simulate_keystrokes("shift-enter");
    reader
        .read_with(&view, |r, _| assert_eq!(r.current, 0))
        .unwrap();
    click(&mut view, "close-find");
    reader
        .update(&mut view, |r, w, _| {
            assert!(r.generation > generation);
            assert!(!r.find_open && r.hits.is_empty());
            assert!(r.focus.is_focused(w));
        })
        .unwrap();
}

#[gpui::test]
fn markdown_button_reads_attachment_and_returns_to_pdf(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir(&root).unwrap();
    let pdf = fixture(&root);
    let attachment = inkstone_core::properties::parsed_markdown(Path::new("paper.pdf"));
    let source = "$$\nx=2\n$$\n\n![原式 · 第 2 页](data:image/png;base64,AAAA)\n\n- [ ] 阅读";
    std::fs::write(root.join(&attachment), source).unwrap();
    let handle = cx.add_window(Workspace::new);
    let reader = handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, dir.path().join("recovery")).unwrap());
            w.ui.prefs.show_view_header = true;
            w.open_preview_tab(pdf.strip_prefix(&root).unwrap().into(), window, cx);
            let Some(TabPreview::Pdf(reader)) = w.tabs[w.active.unwrap()].preview.clone() else {
                panic!()
            };
            reader.update(cx, |r, _| r.zoom = 1.5);
            reader
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1200.), px(800.)));
    click(&mut visual, "pdf-reading-mode");
    for _ in 0..12 {
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
    }
    assert!(visual.debug_bounds("native-math-image-0").is_some());
    let edited = format!("{source}\n\n我的批注");
    handle
        .update(&mut visual, |w, window, cx| {
            let tab = &w.tabs[w.active.unwrap()];
            assert_eq!(tab.path, attachment);
            let pane = w.current_pane().unwrap();
            assert!(pane.read(cx).reading);
            assert_eq!(pane.read(cx).editor.read(cx).value().as_ref(), source);
            w.execute_command(6, window, cx);
            assert!(!pane.read(cx).reading);
            pane.read(cx)
                .editor
                .clone()
                .update(cx, |input, cx| input.set_value(edited.clone(), window, cx));
            w.save_all(window, cx);
        })
        .unwrap();
    visual.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(root.join(&attachment)).unwrap(),
        edited
    );
    click(&mut visual, "back-to-pdf");
    handle
        .update(&mut visual, |w, _, cx| {
            let Some(TabPreview::Pdf(active)) = &w.tabs[w.active.unwrap()].preview else {
                panic!()
            };
            assert_eq!(active.entity_id(), reader.entity_id());
            assert_eq!(active.read(cx).zoom, 1.5);
        })
        .unwrap();
    click(&mut visual, "pdf-reading-mode");
    handle
        .update(&mut visual, |w, window, cx| {
            assert_eq!(w.tabs.iter().filter(|t| t.path == attachment).count(), 1);
            assert!(w.current_pane().unwrap().read(cx).reading);
            w.split_active(true, window, cx);
            assert_eq!(
                w.views
                    .split
                    .as_ref()
                    .unwrap()
                    .pane
                    .read(cx)
                    .editor
                    .read(cx)
                    .value()
                    .as_ref(),
                edited
            );
        })
        .unwrap();
    handle
        .update(&mut visual, |w, window, cx| {
            w.manage_tree_path(
                "paper.pdf".into(),
                Some("renamed.pdf".into()),
                false,
                window,
                cx,
            );
        })
        .unwrap();
    visual.run_until_parked();
    let renamed = inkstone_core::properties::parsed_markdown(Path::new("renamed.pdf"));
    handle
        .update(&mut visual, |w, _, cx| {
            let tab = w.tabs.iter().find(|t| t.path == renamed).unwrap();
            assert_eq!(tab.save.path.borrow().as_path(), renamed);
            assert_eq!(tab.pane.read(cx).current_path, renamed);
        })
        .unwrap();
}

#[gpui::test]
#[ignore = "requires packaged PDFium beside the test executable"]
fn pdf_page_text_edits_and_reopens(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(init);
    let dir = tempfile::tempdir().unwrap();
    let pdf = fixture(dir.path());
    let (reader, mut v) = open(&pdf, cx);
    click(&mut v, "pdf-markup-toggle");
    click(&mut v, "pdf-text-tool");
    let pos = v.debug_bounds("pdf-page-0").unwrap().origin + point(px(100.), px(130.));
    v.simulate_click(pos, Modifiers::default());
    v.update(|w, cx| w.draw(cx).clear(cx));
    reader
        .update(&mut v, |r, w, cx| {
            assert!(r.text_box.is_some());
            assert!(r.body.read(cx).focus_handle(cx).is_focused(w));
        })
        .unwrap();
    v.simulate_input("旁注");
    reader
        .update(&mut v, |r, _, cx| {
            assert_eq!(r.body.read(cx).value().as_ref(), "旁注")
        })
        .unwrap();
    click(&mut v, "save-page-text");
    let marks = Store::new(&pdf).read().unwrap();
    assert_eq!(marks[0].quote, "旁注");
    let Style::PageText(area) = marks[0].style else {
        panic!()
    };
    let (_, mut reopened) = open(&pdf, cx);
    let page = reopened.debug_bounds("pdf-page-0").unwrap();
    let delta = reopened.debug_bounds("page-text-0").unwrap().origin - area.bounds(page).origin;
    assert!(delta.x.abs() < px(1.) && delta.y.abs() < px(1.));
    click(&mut reopened, "page-text-0");
    reopened.update(|w, cx| w.draw(cx).clear(cx));
    reopened.simulate_keystrokes(&crate::shortcuts::command_default("ctrl-a"));
    reopened.simulate_input("更新文字");
    click(&mut reopened, "save-page-text");
    assert_eq!(Store::new(&pdf).read().unwrap()[0].quote, "更新文字");
    click(&mut reopened, "delete-mark");
    assert!(Store::new(&pdf).read().unwrap().is_empty());
}

#[gpui::test]
#[ignore = "requires packaged PDFium beside the test executable"]
fn pdf_ink_groups_strokes_and_reopens_at_a_different_zoom(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(init);
    let dir = tempfile::tempdir().unwrap();
    let pdf = fixture(dir.path());
    let (_, mut view) = open(&pdf, cx);
    click(&mut view, "pdf-markup-toggle");
    click(&mut view, "pdf-pen-tool");
    let bounds = view.debug_bounds("pdf-page-0").unwrap();
    let a = bounds.origin + point(px(70.), px(95.));
    let b = a + point(px(45.), px(50.));
    let c = b + point(px(45.), px(-30.));
    view.simulate_mouse_down(a, MouseButton::Left, Modifiers::default());
    view.simulate_mouse_move(b, Some(MouseButton::Left), Modifiers::default());
    view.simulate_mouse_up(c, MouseButton::Left, Modifiers::default());
    view.simulate_click(a + point(px(20.), px(10.)), Modifiers::default());
    let marks = Store::new(&pdf).read().unwrap();
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].strokes[0].len(), 3);
    assert_eq!(marks[0].strokes[1].len(), 1);
    let Style::Ink(area) = marks[0].style else {
        panic!()
    };
    let (reader, mut reopened) = open(&pdf, cx);
    reader
        .update(&mut reopened, |r, _, cx| {
            r.zoom = 1.5;
            cx.notify();
        })
        .unwrap();
    for _ in 0..300 {
        reopened.executor().advance_clock(Duration::from_millis(15));
        reopened.run_until_parked();
        reopened.update(|w, cx| w.draw(cx).clear(cx));
        if reopened
            .debug_bounds("pdf-page-0")
            .is_some_and(|r| r.size.width > bounds.size.width)
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let shown = reopened.debug_bounds("pdf-page-0").unwrap();
    assert!(shown.size.width > bounds.size.width);
    let hit = shown.origin + (b - bounds.origin) * (shown.size.width / bounds.size.width);
    reopened.simulate_click(hit, Modifiers::default());
    reader
        .update(&mut reopened, |r, _, _| {
            assert_eq!(r.editing, Some(0));
            assert_eq!(r.focused_area, Some(area));
        })
        .unwrap();
    click(&mut reopened, "delete-mark");
    assert!(Store::new(&pdf).read().unwrap().is_empty());
}

#[gpui::test]
#[ignore = "requires packaged PDFium beside the test executable"]
fn jump_to_page_from_the_reading_toolbar(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(init);
    let dir = tempfile::tempdir().unwrap();
    let (reader, mut view) = open(&fixture(dir.path()), cx);
    click(&mut view, "pdf-page-number");
    view.simulate_input("3");
    view.simulate_keystrokes("enter");
    reader
        .read_with(&view, |r, _| assert_eq!(r.page, 0))
        .unwrap();
    view.simulate_keystrokes(&crate::shortcuts::command_default("ctrl-a"));
    view.simulate_input("2");
    view.simulate_keystrokes("enter");
    reader
        .read_with(&view, |r, _| assert_eq!(r.page, 1))
        .unwrap();
}

#[gpui::test]
#[ignore = "requires packaged PDFium beside the test executable"]
fn annotate_a_selection_from_reading_mode(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(init);
    let dir = tempfile::tempdir().unwrap();
    let pdf = fixture(dir.path());
    let (reader, mut view) = open(&pdf, cx);
    assert!(view.debug_bounds("pdf-pen-tool").is_none());
    let bounds = view.debug_bounds("pdf-page-0").unwrap();
    let (start, end) = reader
        .read_with(&view, |r, _| {
            let text = &r.pages[&0].as_ref().unwrap().text;
            (
                text.boxes(0..1, bounds).next().unwrap().center(),
                text.boxes(7..8, bounds).next().unwrap().center(),
            )
        })
        .unwrap();
    view.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    view.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    view.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    click(&mut view, "local-comment");
    view.update(|w, cx| w.draw(cx).clear(cx));
    assert!(view.debug_bounds("pdf-pen-tool").is_none());
    assert_eq!(view.debug_bounds("pdf-page-0").unwrap(), bounds);
    view.simulate_input("重点");
    view.simulate_keystrokes("enter");
    let marks = Store::new(&pdf).read().unwrap();
    assert_eq!(marks[0].comment, "重点");
    assert_eq!(marks[0].quote, "Inkstone");

    view.simulate_click(start, Modifiers::default());
    view.update(|w, cx| w.draw(cx).clear(cx));
    let menu = view.debug_bounds("pdf-mark-popup").unwrap();
    let viewport = reader.read_with(&view, |r, _| r.scroll.bounds()).unwrap();
    assert_eq!(view.debug_bounds("pdf-page-0").unwrap(), bounds);
    assert!(menu.left() >= viewport.left() && menu.right() <= viewport.right());
    assert!(
        (menu.top() - start.y - px(8.)).abs() < px(1.)
            || (start.y - menu.bottom() - px(8.)).abs() < px(1.)
    );
    for id in ["highlight", "underline", "delete-mark"] {
        assert!(menu.contains(&view.debug_bounds(id).unwrap().center()));
    }
    click(&mut view, "underline");
    assert_eq!(Store::new(&pdf).read().unwrap()[0].style, Style::Underline);
    view.simulate_click(start, Modifiers::default());
    view.simulate_keystrokes("escape");
    view.update(|w, cx| w.draw(cx).clear(cx));
    assert!(view.debug_bounds("pdf-mark-popup").is_none());
    click(&mut view, "pdf-markup-toggle");
    click(&mut view, "pdf-show-marks");
    click(&mut view, "pdf-mark-0");
    reader
        .read_with(&view, |r, _| assert_eq!(r.editing, Some(0)))
        .unwrap();
    click(&mut view, "pdf-show-marks");
    click(&mut view, "pdf-pen-tool");
    click(&mut view, "pdf-markup-toggle");
    reader
        .read_with(&view, |r, _| assert!(r.tool == MarkTool::Select))
        .unwrap();
}

#[gpui::test]
#[ignore = "requires packaged PDFium beside the test executable"]
fn mark_editor_fits_at_opposite_corners_of_a_narrow_reader(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(init);
    let dir = tempfile::tempdir().unwrap();
    let pdf = fixture(dir.path());
    let mark = Mark {
        style: Style::Area([0, 0, u16::MAX, u16::MAX].try_into().unwrap()),
        page: 0,
        bytes: 0..0,
        quote: String::new(),
        strokes: Vec::new(),
        color: Color::Yellow,
        comment: String::new(),
    };
    Store::new(&pdf).change(None, Some(mark)).unwrap();
    let (reader, mut view) = open_at_size(&pdf, size(px(320.), px(360.)), cx);
    let viewport = reader.read_with(&view, |r, _| r.scroll.bounds()).unwrap();
    let page = view
        .debug_bounds("pdf-page-0")
        .unwrap()
        .intersect(&viewport);
    let inset = point(px(2.), px(2.));
    for pos in [page.origin + inset, page.bottom_right() - inset] {
        view.simulate_click(pos, Modifiers::default());
        view.update(|w, cx| w.draw(cx).clear(cx));
        let menu = view.debug_bounds("pdf-mark-popup").unwrap();
        assert!(viewport.contains(&menu.origin) && viewport.contains(&menu.bottom_right()));
        if pos.y < viewport.center().y {
            assert!((menu.top() - pos.y - px(8.)).abs() < px(1.));
        } else {
            assert!((pos.y - menu.bottom() - px(8.)).abs() < px(1.));
        }
        for control in ["save-area", "delete-mark"] {
            assert!(menu.contains(&view.debug_bounds(control).unwrap().center()));
        }
    }
    click(&mut view, "delete-mark");
    assert!(Store::new(&pdf).read().unwrap().is_empty());
}
