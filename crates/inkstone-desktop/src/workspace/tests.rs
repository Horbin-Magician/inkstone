use super::*;
use crate::test_support::PlatformKeys;
use core::prelude::v1::test;

#[gpui::test]
fn expanded_folder_list_opens_files_and_existing_tabs(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("folder/nested")).unwrap();
    for path in [
        "root.md",
        "folder/note2.md",
        "folder/note10.md",
        "folder/nested/image.png",
    ] {
        std::fs::write(root.path().join(path), path).unwrap();
    }
    std::fs::write(
        root.path().join("folder/note10.md"),
        "---\nstatus: 草稿\n---\n",
    )
    .unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            let vault = Vault::open(root.path(), app_dir().join("recovery")).unwrap();
            w.index = Arc::new(Index::build(&vault).unwrap());
            w.vault = Some(vault);
            w.ui.folders = vec!["folder".into()];
            w.ui.prefs.left_open = true;
            w.ui.prefs.default_reading = false;
            w.ui.prefs.auto_reveal_file = true;
            w.add_tab("root.md".into(), Some("root.md".into()), false, window, cx);
            w.sync_index_ui(cx);
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1100.), px(800.)));
    let click = |selector: &'static str, visual: &mut VisualTestContext| {
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let bounds = visual.debug_bounds(selector).unwrap();
        visual.simulate_click(bounds.center(), Modifiers::default());
        visual.run_until_parked();
    };
    click("folder-list-toggle", &mut visual);
    click("tree-name-0", &mut visual);
    handle
        .update(&mut visual, |w, _, cx| {
            assert_eq!(w.active, None);
            assert_eq!(w.main_tab(), None);
            assert_eq!(w.tabs.len(), 1);
            assert_eq!(w.ui.tree_active, Some("folder".into()));
            assert_eq!(w.tree.read(cx).depths().len(), 2);
            assert_eq!(
                w.ui.folder_files.as_ref().unwrap()[std::path::Path::new("folder")],
                [
                    PathBuf::from("folder/note2.md"),
                    PathBuf::from("folder/note10.md")
                ]
            );
        })
        .unwrap();
    click("folder-list-root", &mut visual);
    handle
        .update(&mut visual, |w, _, _| {
            assert_eq!(w.ui.tree_active, Some(PathBuf::new()));
            assert_eq!(
                w.ui.folder_files.as_ref().unwrap()[std::path::Path::new("")],
                [
                    PathBuf::from("folder/nested/image.png"),
                    PathBuf::from("folder/note2.md"),
                    PathBuf::from("folder/note10.md"),
                    PathBuf::from("root.md"),
                ]
            );
        })
        .unwrap();
    click("folder-file-0", &mut visual);
    click("property-row-0", &mut visual);
    handle
        .update(&mut visual, |w, window, cx| {
            assert!(w.ui.property_row.is_some());
            w.ui.property_value
                .update(cx, |s, cx| s.set_value("3.5", window, cx));
            w.save_property(window, cx);
            assert!(w.ui.property_row.is_none(), "{}", w.ui.property_error);
            let file = root.path().join("folder/nested/image.png");
            assert_eq!(
                attachment_properties::AttachmentProperties::open(&file).text(),
                Some("---\nrating: 3.5\n---\n")
            );
            assert_eq!(
                std::fs::read_to_string(file).unwrap(),
                "folder/nested/image.png"
            );
        })
        .unwrap();
    click("tree-name-0", &mut visual);
    click("folder-file-1", &mut visual);
    visual.update(|window, cx| window.draw(cx).clear(cx));
    assert!(visual.debug_bounds("property-row-1").is_some()); // Status and default rating.
    click("property-row-0", &mut visual);
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let sidebar = visual.debug_bounds("workspace-right-panel").unwrap();
    let editor = visual.debug_bounds("inline-property-editor").unwrap();
    assert!(sidebar.contains(&editor.center()));
    assert!(visual.debug_bounds("modal-body").is_none());
    visual.simulate_keystrokes("x");
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    assert!(visual.debug_bounds("inline-property-editor").is_none());
    assert_eq!(
        std::fs::read_to_string(root.path().join("folder/note10.md")).unwrap(),
        "---\nstatus: 草稿\n---\n"
    );
    click("property-row-0", &mut visual);
    handle
        .update(&mut visual, |w, window, cx| {
            assert!(w.ui.property_row.is_some());
            assert_eq!(w.ui.property_key.read(cx).value().as_ref(), "status");
            w.ui.property_value
                .update(cx, |s, cx| s.set_value("完成", window, cx));
        })
        .unwrap();
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    handle
        .update(&mut visual, |w, _, _| {
            assert!(w.ui.property_row.is_none(), "{}", w.ui.property_error);
            let text = std::fs::read_to_string(root.path().join("folder/note10.md")).unwrap();
            assert!(text.contains("完成"));
            assert!(w.showing_folder_list());
        })
        .unwrap();
    click("folder-file-0", &mut visual);
    handle
        .update(&mut visual, |w, _, _| {
            assert!(w.showing_folder_list());
            assert_eq!(w.tabs.len(), 1);
            assert_eq!(w.ui.right_mode, 4);
            assert!(w.ui.prefs.right_open);
        })
        .unwrap();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    assert!(visual.debug_bounds("selected-file-info").is_some());
    assert!(visual.debug_bounds("property-row-0").is_some()); // Default rating alone.
    assert!(visual.debug_bounds("property-row-1").is_none());
    let position = visual.debug_bounds("folder-file-0").unwrap().center();
    visual.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        click_count: 2,
        ..Default::default()
    });
    visual.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position,
        click_count: 2,
        ..Default::default()
    });
    visual.run_until_parked();
    handle
        .update(&mut visual, |w, _, cx| {
            assert_eq!(w.active, Some(1));
            assert_eq!(w.tabs[1].path, PathBuf::from("folder/note2.md"));
            assert!(w.tabs[1].pane.read(cx).reading);
            assert!(w.ui.folder_files.is_some());
            assert_eq!(w.main_tab(), w.active);
        })
        .unwrap();
    click("tree-name-0", &mut visual);
    click("workspace-tab-0", &mut visual);
    handle
        .update(&mut visual, |w, _, cx| {
            assert_eq!(w.active, Some(0));
            assert_eq!(w.tabs.len(), 2);
            assert!(w.tabs[0].pane.read(cx).reading);
            assert_eq!(w.ui.tree_active, Some(PathBuf::new()));
            assert!(w.ui.folder_files.is_some());
            assert_eq!(w.main_tab(), w.active);
        })
        .unwrap();
    click("folder-list-toggle", &mut visual);
    handle
        .update(&mut visual, |w, _, _| {
            assert!(w.ui.folder_files.is_none());
            assert_eq!(w.main_tab(), Some(0));
        })
        .unwrap();
}

#[gpui::test]
fn tree_drag_to_content_and_navigation_opens_new_tabs(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-tree-open-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.md"), "A").unwrap();
    std::fs::write(root.join("b.md"), "B").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            let vault = Vault::open(&root, app_dir().join("recovery")).unwrap();
            w.index = Arc::new(Index::build(&vault).unwrap());
            w.files = w.index.note_paths();
            w.vault = Some(vault);
            w.ui.prefs.left_open = true;
            w.ui.left_mode = 0;
            w.add_tab("a.md".into(), Some("A".into()), false, window, cx);
            w.sync_index_ui(cx);
            w.rebuild_sorted_tree(cx);
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1100.), px(800.)));
    // Content, tab strip, and the view navigation header all accept file drags.
    for (iteration, y) in [300., 20., 60.].into_iter().enumerate() {
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let from = visual.debug_bounds("tree-name-1").unwrap().center();
        let bounds = visual.debug_bounds("file-open-drop").unwrap();
        let to = point(bounds.center().x, bounds.top() + px(y));
        visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_move(
            from + point(px(8.), px(0.)),
            MouseButton::Left,
            Modifiers::default(),
        );
        visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        visual.run_until_parked();
        handle
            .update(&mut visual, |w, _, cx| {
                assert_eq!(w.tabs.len(), iteration + 2);
                assert_eq!(w.tabs[0].path, PathBuf::from("a.md"));
                assert_eq!(w.tabs.last().unwrap().path, PathBuf::from("b.md"));
                assert_eq!(w.active, Some(iteration + 1));
                assert_eq!(
                    w.tabs.last().unwrap().pane.read(cx).editor.read(cx).value(),
                    "B"
                );
                assert!(std::rc::Rc::ptr_eq(
                    &w.tabs[1].save,
                    &w.tabs.last().unwrap().save
                ));
                assert_ne!(w.tabs[0].pane, w.tabs.last().unwrap().pane);
            })
            .unwrap();
    }
    handle
        .update(&mut visual, |w, window, cx| {
            for (folder, generation) in [(true, w.generation), (false, w.generation + 1)] {
                w.open_dropped_file(
                    &super::left_sidebar::DraggedFile {
                        path: "a.md".into(),
                        folder,
                        generation,
                    },
                    window,
                    cx,
                );
            }
            assert_eq!(w.tabs.len(), 4);
        })
        .unwrap();
    assert_eq!(std::fs::read_to_string(root.join("a.md")).unwrap(), "A");
    assert_eq!(std::fs::read_to_string(root.join("b.md")).unwrap(), "B");
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn tree_drag_moves_closed_notes_and_folders_without_overwriting(cx: &mut TestAppContext) {
    use super::left_sidebar::DraggedFile;
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-tree-drag-{}", std::process::id()));
    std::fs::create_dir_all(root.join("folder/child")).unwrap();
    std::fs::write(root.join("a.md"), "A").unwrap();
    std::fs::write(root.join("folder/a.md"), "existing").unwrap();
    std::fs::write(root.join("folder/child/b.md"), "B").unwrap();
    std::fs::write(root.join("links.md"), "[note](a.md)").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            let vault = Vault::open(&root, app_dir().join("recovery")).unwrap();
            w.index = Arc::new(Index::build(&vault).unwrap());
            w.files = w.index.note_paths();
            w.vault = Some(vault);
            w.ui.prefs.bookmarks = vec!["a.md".into()];
            w.ui.prefs.always_update_links = true;
            w.ui.tree_active = Some("a.md".into());
            let drag = DraggedFile {
                path: "a.md".into(),
                folder: false,
                generation: w.generation,
            };
            w.drop_tree_file(&drag, std::path::Path::new("folder"), window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(root.join("a.md")).unwrap(), "A");
    assert_eq!(
        std::fs::read_to_string(root.join("folder/a.md")).unwrap(),
        "existing"
    );
    handle
        .update(cx, |w, window, cx| {
            let drag = DraggedFile {
                path: "a.md".into(),
                folder: false,
                generation: w.generation,
            };
            w.drop_tree_file(&drag, std::path::Path::new("folder/child"), window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!root.join("a.md").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("folder/child/a.md")).unwrap(),
        "A"
    );
    assert!(
        std::fs::read_to_string(root.join("links.md"))
            .unwrap()
            .contains("folder/child/a.md")
    );
    handle
        .update(cx, |w, window, cx| {
            assert!(w.tabs.is_empty());
            assert_eq!(w.ui.tree_active, Some("folder/child/a.md".into()));
            assert_eq!(
                w.ui.prefs.bookmarks,
                vec![PathBuf::from("folder/child/a.md")]
            );
            let drag = DraggedFile {
                path: "folder".into(),
                folder: true,
                generation: w.generation,
            };
            w.drop_tree_file(&drag, std::path::Path::new("folder/child"), window, cx);
            assert!(!w.file_writes.operation_active());
            let drag = DraggedFile {
                path: "folder/child".into(),
                folder: true,
                generation: w.generation + 1,
            };
            w.drop_tree_file(&drag, std::path::Path::new(""), window, cx);
            assert!(!w.file_writes.operation_active());
            let drag = DraggedFile {
                generation: w.generation,
                ..drag
            };
            w.drop_tree_file(&drag, std::path::Path::new(""), window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!root.join("folder/child").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("child/b.md")).unwrap(),
        "B"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("child/a.md")).unwrap(),
        "A"
    );
    assert!(
        std::fs::read_to_string(root.join("links.md"))
            .unwrap()
            .contains("child/a.md")
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn tree_drag_from_filename_to_folder_and_back_to_root(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-tree-drag-ui-{}", std::process::id()));
    std::fs::create_dir_all(root.join("folder")).unwrap();
    std::fs::write(root.join("a.md"), "A").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            let vault = Vault::open(&root, app_dir().join("recovery")).unwrap();
            w.index = Arc::new(Index::build(&vault).unwrap());
            w.files = w.index.note_paths();
            w.vault = Some(vault);
            w.ui.folders = vec!["folder".into()];
            w.ui.prefs.expanded_folders = vec!["folder".into()];
            w.ui.prefs.left_open = true;
            w.ui.left_mode = 0;
            w.add_tab("a.md".into(), Some("A".into()), false, window, cx);
            w.sync_index_ui(cx);
            w.rebuild_sorted_tree(cx);
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1100.), px(800.)));
    for target in ["tree-name-0", "tree-root-drop"] {
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let from = visual.debug_bounds("tree-name-1").unwrap().center();
        let to = visual.debug_bounds(target).unwrap().center();
        visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_move(
            from + point(px(8.), px(0.)),
            MouseButton::Left,
            Modifiers::default(),
        );
        visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        visual.run_until_parked();
        let expected = if target == "tree-name-0" {
            "folder/a.md"
        } else {
            "a.md"
        };
        assert_eq!(std::fs::read_to_string(root.join(expected)).unwrap(), "A");
        handle
            .update(&mut visual, |w, _, _| {
                assert_eq!(w.tabs[0].path, PathBuf::from(expected));
                assert!(w.ui.tree_name.is_none());
            })
            .unwrap();
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn restored_tab_batch_keeps_preferences_and_independent_views(cx: &mut TestAppContext) {
    use inkstone_core::preferences::{Preferences, ViewState};
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!(
        "inkstone-restore-batch-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let paths: Vec<PathBuf> = (0..12)
        .map(|i| format!("note-{}.md", i / 2).into())
        .collect();
    for path in &paths {
        std::fs::write(root.join(path), "# Heading\n\nbody text\n").unwrap();
    }
    Preferences {
        open_paths: paths.clone(),
        active_tab_index: Some(7),
        font_size: 24.,
        line_spacing: 1.8,
        tab_size: 2,
        use_tabs: false,
        fold_headings: false,
        fold_indentation: false,
        views: paths
            .iter()
            .enumerate()
            .map(|(i, path)| ViewState {
                path: path.clone(),
                live: i % 2 == 0,
                selection: (i + 2)..(i + 2),
                pinned: Some(i % 3 == 0),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
    .save(&root.join(".inkstone-workspace.json"))
    .unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| w.load_vault(root.clone(), window, cx))
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, cx| {
            assert!(!w.loading);
            assert_eq!(w.active, Some(7));
            assert_eq!(w.tabs.len(), 12);
            for (i, tab) in w.tabs.iter().enumerate() {
                assert_eq!(tab.path, paths[i]);
                assert_eq!(tab.pinned, i % 3 == 0);
                let pane = tab.pane.read(cx);
                assert_eq!(pane.font_size, 24.);
                assert_eq!(pane.line_spacing, 1.8);
                assert_eq!(pane.indentation.tab_size, 2);
                assert!(!pane.indentation.hard_tabs);
                assert!(!pane.fold_headings);
                assert!(!pane.fold_indentation);
                assert_eq!(pane.live, i % 2 == 0);
                assert_eq!(pane.editor.read(cx).selected_range(), (i + 2)..(i + 2));
                assert_eq!(pane.editor.read(cx).value(), "# Heading\n\nbody text\n");
            }
            for pair in w.tabs.chunks_exact(2) {
                assert!(std::rc::Rc::ptr_eq(&pair[0].save, &pair[1].save));
                assert_ne!(pair[0].pane.entity_id(), pair[1].pane.entity_id());
            }
        })
        .unwrap();
    handle
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn single_line_inputs_keep_text_and_caret_inside_the_frame(cx: &mut TestAppContext) {
    use gpui_component::{Sizable, Size};

    struct Probe {
        state: Entity<InputState>,
        size: Size,
    }
    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().w(px(220.)).child(
                Input::new(&self.state)
                    .with_size(self.size)
                    .prefix(div().w(px(14.)).h(px(14.)))
                    .suffix(div().w(px(32.)).h(px(20.)))
                    .cleanable(true),
            )
        }
    }

    cx.update(gpui_kit::init);
    let (probe, visual) = cx.add_window_view(|window, cx| Probe {
        state: cx.new(|cx| InputState::new(window, cx).placeholder("搜索文件名 / 全文")),
        size: Size::Medium,
    });
    for size in [Size::XSmall, Size::Small, Size::Medium, Size::Large] {
        for value in [
            "",
            "中文搜索内容 search",
            "很长的搜索文字 repeated search text",
        ] {
            probe.update(visual, |probe, cx| {
                probe.size = size;
                cx.notify();
            });
            visual.update(|window, cx| {
                let state = probe.read(cx).state.clone();
                state.update(cx, |state, cx| {
                    state.set_value(value, window, cx);
                    state.focus(window, cx);
                });
                window.draw(cx).clear(cx);
                let state = state.read(cx);
                let bounds = state.input_bounds();
                assert!(
                    bounds.size.height >= state.line_height().unwrap(),
                    "{size:?}: {bounds:?}"
                );
                assert!(bounds.size.width > px(0.));
                let caret = state.cursor_layout().unwrap().0;
                assert!(caret.top() >= bounds.top());
                assert!(caret.bottom() <= bounds.bottom());
            });
        }
    }
}
#[gpui::test]
fn replace_command_opens_the_focused_view_in_editing_mode(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.add_tab("note.md".into(), Some("text".into()), false, window, cx);
            w.split_active(false, window, cx);
            w.focus_secondary(cx);
            let primary = w.tabs[0].pane.clone();
            let secondary = w.current_pane().unwrap();
            assert_ne!(primary, secondary);
            for pane in [&primary, &secondary] {
                pane.update(cx, |pane, _| pane.reading = true);
            }
            w.execute_command(23, window, cx);
            assert!(primary.read(cx).reading);
            assert_eq!(
                primary
                    .read(cx)
                    .editor
                    .read(cx)
                    .search_activation_revision(),
                0
            );
            assert!(!secondary.read(cx).reading);
            assert_eq!(
                secondary
                    .read(cx)
                    .editor
                    .read(cx)
                    .search_activation_revision(),
                1
            );
            assert!(
                secondary
                    .read(cx)
                    .editor
                    .read(cx)
                    .search_session()
                    .replace_mode
            );
            w.focus_primary(0, window, cx);
            w.execute_command(23, window, cx);
            assert!(!primary.read(cx).reading);
            assert_eq!(
                primary
                    .read(cx)
                    .editor
                    .read(cx)
                    .search_activation_revision(),
                1
            );
            assert_eq!(
                secondary
                    .read(cx)
                    .editor
                    .read(cx)
                    .search_activation_revision(),
                1
            );
        })
        .unwrap();
}

#[gpui::test]
fn live_task_click_updates_shared_views_and_undo(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let source = "- [ ] item\nend";
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.add_tab("task.md".into(), Some(source.into()), false, window, cx);
            w.add_tab("task.md".into(), None, false, window, cx);
            w.current_pane()
                .unwrap()
                .read(cx)
                .editor
                .clone()
                .update(cx, |s, cx| {
                    s.set_selected_range(source.len()..source.len(), cx)
                });
            w.split_active(true, window, cx);
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    for _ in 0..4 {
        visual.run_until_parked();
        visual.update(|w, cx| w.draw(cx).clear(cx));
    }
    let position = visual.debug_bounds("live-task-3").unwrap().center();
    visual.simulate_click(position, Modifiers::default());
    visual.run_until_parked();
    handle
        .update(&mut visual, |w, _, cx| {
            for tab in &w.tabs {
                assert_eq!(
                    tab.pane.read(cx).editor.read(cx).value().as_ref(),
                    "- [x] item\nend"
                );
            }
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
                "- [x] item\nend"
            );
        })
        .unwrap();
    visual.simulate_platform_keystrokes("ctrl-z");
    visual.run_until_parked();
    handle
        .update(&mut visual, |w, _, cx| {
            for tab in &w.tabs {
                assert_eq!(tab.pane.read(cx).editor.read(cx).value().as_ref(), source);
            }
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
                source
            );
        })
        .unwrap();
}
#[gpui::test]
fn quick_font_wheel_updates_views_and_respects_modal(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.add_tab(
                "zoom.md".into(),
                Some("正文\n".repeat(100)),
                false,
                window,
                cx,
            );
            w.split_active(true, window, cx);
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.update(|w, cx| w.draw(cx).clear(cx));
    let position = handle
        .update(&mut visual, |w, _, cx| {
            w.views
                .split
                .as_ref()
                .unwrap()
                .pane
                .read(cx)
                .editor
                .read(cx)
                .input_bounds()
                .center()
        })
        .unwrap();
    let wheel = |y| ScrollWheelEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.), px(y))),
        modifiers: Modifiers {
            control: true,
            ..Default::default()
        },
        touch_phase: TouchPhase::Moved,
    };
    visual.simulate_event(wheel(80.));
    handle
        .update(&mut visual, |w, window, cx| {
            assert_eq!(w.ui.prefs.font_size, 16.);
            w.ui.prefs.quick_font_size = true;
            w.apply_editor_preferences(window, cx);
        })
        .unwrap();
    visual.update(|w, cx| w.draw(cx).clear(cx));
    visual.simulate_event(wheel(80.));
    handle
        .update(&mut visual, |w, _, cx| {
            assert_eq!(w.ui.prefs.font_size, 17.);
            assert_eq!(w.tabs[0].pane.read(cx).font_size, 17.);
            assert_eq!(w.views.split.as_ref().unwrap().pane.read(cx).font_size, 17.);
            w.ui.settings = true;
            cx.notify();
        })
        .unwrap();
    visual.update(|w, cx| w.draw(cx).clear(cx));
    visual.simulate_event(wheel(80.));
    handle
        .update(&mut visual, |w, window, cx| {
            assert_eq!(w.ui.prefs.font_size, 17.);
            w.ui.settings = false;
            w.ui.prefs.font_size = 30.;
            w.views.split.as_ref().unwrap().pane.update(cx, |p, cx| {
                p.reading = true;
                cx.notify();
            });
            w.apply_editor_preferences(window, cx);
        })
        .unwrap();
    visual.update(|w, cx| w.draw(cx).clear(cx));
    visual.simulate_event(wheel(80.));
    handle
        .update(&mut visual, |w, _, _| assert_eq!(w.ui.prefs.font_size, 30.))
        .unwrap();
    visual.simulate_event(wheel(-80.));
    handle
        .update(&mut visual, |w, window, cx| {
            assert_eq!(w.ui.prefs.font_size, 29.);
            w.ui.prefs.font_size = 10.;
            w.apply_editor_preferences(window, cx);
        })
        .unwrap();
    visual.update(|w, cx| w.draw(cx).clear(cx));
    let before = handle
        .update(&mut visual, |w, _, cx| {
            w.views
                .split
                .as_ref()
                .unwrap()
                .pane
                .read(cx)
                .reading_position(cx)
        })
        .unwrap();
    visual.simulate_event(wheel(-80.));
    handle
        .update(&mut visual, |w, window, cx| {
            assert_eq!(w.ui.prefs.font_size, 10.);
            assert_eq!(
                w.views
                    .split
                    .as_ref()
                    .unwrap()
                    .pane
                    .read(cx)
                    .reading_position(cx),
                before,
                "font zoom must not also scroll the reading view at the size limit"
            );
            w.ui.prefs.quick_font_size = false;
            w.apply_editor_preferences(window, cx);
        })
        .unwrap();
    visual.update(|w, cx| w.draw(cx).clear(cx));
    visual.simulate_event(wheel(-80.));
    handle
        .update(&mut visual, |w, _, cx| {
            assert_ne!(
                w.views
                    .split
                    .as_ref()
                    .unwrap()
                    .pane
                    .read(cx)
                    .reading_position(cx),
                before,
                "disabled font zoom must leave normal scrolling available"
            );
        })
        .unwrap();
}

#[gpui::test]
fn immediate_save_and_window_close_flush_committed_linked_view_edits(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    for close in [true, false] {
        let root = std::env::temp_dir().join(format!(
            "inkstone-immediate-view-save-{}-{close}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.md"), "abc").unwrap();
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| {
                w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
                w.add_tab("a.md".into(), Some("abc".into()), false, window, cx);
                w.execute_command(85, window, cx);
                w.tabs[1]
                    .pane
                    .read(cx)
                    .editor
                    .clone()
                    .update(cx, |s, cx| s.set_selected_range(1..1, cx));
                w.persist_workspace(cx);
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                // Keep the caret unchanged so preference writes cannot mask a missed text change.
                w.tabs[1].pane.read(cx).editor.clone().update(cx, |s, cx| {
                    s.replace_text_in_range(Some(0..1), "X", window, cx)
                });
                if close {
                    assert!(!w.request_window_close(window, cx));
                } else {
                    w.save_all(window, cx);
                }
                assert_eq!(w.tabs[0].save.editor.read(cx).value(), "Xbc");
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(std::fs::read_to_string(root.join("a.md")).unwrap(), "Xbc");
    }
}

#[gpui::test]
fn explicit_new_tab_link_events_open_unpinned_targets_independently(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let source = handle
        .update(cx, |w, window, cx| {
            let mut index = Index::default();
            index.update("a.md".into(), "source".into());
            index.update("b.md".into(), "intro\n\n# Target\nbody".into());
            w.index = Arc::new(index);
            w.add_tab("a.md".into(), Some("source".into()), false, window, cx);
            let source = w.tabs[0].pane.clone();
            w.add_tab(
                "b.md".into(),
                Some("intro\n\n# Target\nbody".into()),
                false,
                window,
                cx,
            );
            source
        })
        .unwrap();
    for (i, event) in [
        EditorEvent::FollowLinkInNewTab("b#Target".into()),
        EditorEvent::FollowMarkdownLinkInNewTab("b.md#Target".into()),
        EditorEvent::FollowReferenceInNewTab(inkstone_core::rendering::Reference {
            from: "a.md".into(),
            target: "b#Target".into(),
            wiki: true,
        }),
    ]
    .into_iter()
    .enumerate()
    {
        source.update(cx, |_, cx| cx.emit(event));
        cx.run_until_parked();
        handle
            .update(cx, |w, _, cx| {
                assert_eq!(w.tabs.len(), 3 + i);
                assert_eq!(w.active, Some(2 + i));
                assert!(!w.tabs[0].pinned);
                assert!(std::rc::Rc::ptr_eq(&w.tabs[1].save, &w.tabs[2 + i].save));
                assert_eq!(
                    w.tabs[1].pane.read(cx).editor.read(cx).selected_range(),
                    0..0
                );
                assert_eq!(
                    w.tabs[2 + i].pane.read(cx).editor.read(cx).selected_range(),
                    7..7
                );
            })
            .unwrap();
    }
}

#[gpui::test]
fn same_document_links_keep_the_current_duplicate_and_split(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let source = "intro\n\n# Target\nbody";
    let duplicate = handle
        .update(cx, |w, window, cx| {
            Arc::make_mut(&mut w.index).update("a.md".into(), source.into());
            w.add_tab("a.md".into(), Some(source.into()), false, window, cx);
            w.add_tab("a.md".into(), None, false, window, cx);
            let pane = w.tabs[1].pane.clone();
            pane.update(cx, |_, cx| {
                cx.emit(EditorEvent::FollowLink("a#Target".into()))
            });
            pane
        })
        .unwrap();
    cx.run_until_parked();
    let split = handle
        .update(cx, |w, window, cx| {
            assert_eq!(w.active, Some(1));
            assert_eq!(w.current_pane().unwrap().entity_id(), duplicate.entity_id());
            assert_eq!(
                w.tabs[0].pane.read(cx).editor.read(cx).selected_range(),
                0..0
            );
            assert_eq!(duplicate.read(cx).editor.read(cx).selected_range(), 7..7);
            w.split_active(true, window, cx);
            let pane = w.current_pane().unwrap();
            pane.read(cx)
                .editor
                .clone()
                .update(cx, |s, cx| s.set_selected_range(0..0, cx));
            pane.update(cx, |_, cx| {
                cx.emit(EditorEvent::FollowMarkdownLink("#Target".into()))
            });
            pane
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, cx| {
            assert_eq!(w.tabs.len(), 2);
            assert!(w.views.secondary_focused);
            assert_eq!(w.active, Some(1));
            assert_eq!(w.current_pane().unwrap().entity_id(), split.entity_id());
            assert_eq!(split.read(cx).editor.read(cx).selected_range(), 7..7);
            assert_eq!(
                w.tabs[0].pane.read(cx).editor.read(cx).selected_range(),
                0..0
            );
        })
        .unwrap();
}

#[gpui::test]
fn pinned_link_opens_an_independent_target_and_keeps_existing_selection(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let original = handle
        .update(cx, |w, window, cx| {
            let mut index = Index::default();
            index.update("a.md".into(), "[[b#Target]]".into());
            index.update("b.md".into(), "intro\n\n# Target\nbody".into());
            w.index = Arc::new(index);
            w.add_tab(
                "a.md".into(),
                Some("[[b#Target]]".into()),
                false,
                window,
                cx,
            );
            let original = w.tabs[0].pane.clone();
            w.add_tab(
                "b.md".into(),
                Some("intro\n\n# Target\nbody".into()),
                false,
                window,
                cx,
            );
            w.tabs[1]
                .pane
                .read(cx)
                .editor
                .clone()
                .update(cx, |s, cx| s.set_selected_range(0..0, cx));
            w.split_active(false, window, cx);
            w.focus_primary(0, window, cx);
            w.execute_command(27, window, cx);
            w.focus_secondary(cx);
            original.update(cx, |_, cx| {
                cx.emit(EditorEvent::FollowLink("b#Target".into()))
            });
            original
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, cx| {
            assert_eq!(w.tabs.len(), 3);
            assert_eq!(w.active, Some(2));
            assert!(w.tabs[0].pinned);
            assert_eq!(w.tabs[0].pane.entity_id(), original.entity_id());
            assert!(std::rc::Rc::ptr_eq(&w.tabs[1].save, &w.tabs[2].save));
            assert!(!w.tabs[2].pinned);
            assert_eq!(
                w.tabs[1].pane.read(cx).editor.read(cx).selected_range(),
                0..0
            );
            assert_eq!(
                w.tabs[2].pane.read(cx).editor.read(cx).selected_range(),
                7..7
            );
        })
        .unwrap();
}

#[gpui::test]
fn pinned_split_link_preserves_source_while_loading_new_target(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-pinned-link-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.md"), "source").unwrap();
    std::fs::write(root.join("b.md"), "intro\n\n# Target\nbody").unwrap();
    let handle = cx.add_window(Workspace::new);
    let source = handle
        .update(cx, |w, window, cx| {
            let vault = Vault::open(&root, app_dir().join("recovery")).unwrap();
            w.index = Arc::new(Index::build(&vault).unwrap());
            w.vault = Some(vault);
            w.add_tab("a.md".into(), Some("source".into()), false, window, cx);
            w.split_active(false, window, cx);
            w.execute_command(27, window, cx);
            let source = w.views.split.as_ref().unwrap().pane.entity_id();
            w.follow_markdown_link("a.md".into(), "b.md#Target", false, window, cx);
            assert!(w.views.secondary_focused);
            source
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, cx| {
            assert_eq!(w.tabs.len(), 2);
            assert_eq!(w.active, Some(1));
            assert!(!w.views.secondary_focused);
            let split = w.views.split.as_ref().unwrap();
            assert_eq!(split.pane.entity_id(), source);
            assert!(split.pinned);
            assert_eq!(split.pane.read(cx).editor.read(cx).value(), "source");
            assert_eq!(
                w.tabs[1].pane.read(cx).editor.read(cx).selected_range(),
                7..7
            );
        })
        .unwrap();
}

#[gpui::test]
fn pinned_views_migrate_and_restore_independently(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-view-pins-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.md"), "原文").unwrap();
    let prefs = inkstone_core::preferences::Preferences {
        open_paths: vec!["a.md".into(), "a.md".into()],
        pinned_paths: vec!["a.md".into()],
        active_tab_index: Some(1),
        views: vec![
            inkstone_core::preferences::ViewState {
                path: "a.md".into(),
                ..Default::default()
            },
            inkstone_core::preferences::ViewState {
                path: "a.md".into(),
                pinned: Some(false),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    prefs.save(&root.join(".inkstone-workspace.json")).unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| w.load_vault(root.clone(), window, cx))
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert!(w.tabs[0].pinned);
            assert!(!w.tabs[1].pinned);
            assert!(w.ui.prefs.pinned_paths.is_empty());
            w.focus_primary(0, window, cx);
            w.execute_command(27, window, cx);
            w.focus_primary(1, window, cx);
            w.execute_command(27, window, cx);
            assert!(!w.tabs[0].pinned);
            assert!(w.tabs[1].pinned);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| w.load_vault(root.clone(), window, cx))
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert!(!w.tabs[0].pinned);
            assert!(w.tabs[1].pinned);
            w.close_tab_at(0, window, cx);
            assert_eq!(w.tabs.len(), 1);
            w.close_tab_at(0, window, cx);
            assert_eq!(w.tabs.len(), 1);
            assert!(!w.tabs[0].pinned);
            w.close_tab_at(0, window, cx);
            assert!(w.tabs.is_empty());
        })
        .unwrap();
}

#[gpui::test]
fn split_pin_is_independent_and_survives_promotion(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            w.execute_command(27, window, cx);
            w.split_active(false, window, cx);
            assert!(w.tabs[0].pinned);
            assert!(!w.views.split.as_ref().unwrap().pinned);
            w.execute_command(27, window, cx);
            w.close_tab(window, cx);
            assert!(!w.views.split.as_ref().unwrap().pinned);
            assert!(w.tabs[0].pinned);
            w.focus_primary(0, window, cx);
            w.close_tab(window, cx);
            assert!(!w.tabs[0].pinned);
            w.focus_secondary(cx);
            w.execute_command(27, window, cx);
            w.focus_primary(0, window, cx);
            w.close_tab_at(0, window, cx);
            assert!(w.views.split.is_none());
            assert!(w.tabs[0].pinned);
        })
        .unwrap();
}

#[gpui::test]
fn session_restores_duplicate_note_views_and_split_after_missing_file(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root =
        std::env::temp_dir().join(format!("inkstone-duplicate-session-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.md"), "甲\n乙").unwrap();
    let prefs = inkstone_core::preferences::Preferences {
        open_paths: vec!["missing.md".into(), "a.md".into(), "a.md".into()],
        active_path: Some("a.md".into()),
        active_tab_index: Some(2),
        main_path: Some("a.md".into()),
        main_tab_index: Some(1),
        split_source_tab_index: Some(2),
        views: vec![
            inkstone_core::preferences::ViewState {
                path: "missing.md".into(),
                ..Default::default()
            },
            inkstone_core::preferences::ViewState {
                path: "a.md".into(),
                reading: true,
                selection: 0..0,
                ..Default::default()
            },
            inkstone_core::preferences::ViewState {
                path: "a.md".into(),
                live: false,
                selection: 4..4,
                ..Default::default()
            },
        ],
        split_view: Some(inkstone_core::preferences::ViewState {
            path: "a.md".into(),
            selection: 7..7,
            pinned: Some(true),
            ..Default::default()
        }),
        split_focused: true,
        ..Default::default()
    };
    prefs.save(&root.join(".inkstone-workspace.json")).unwrap();
    let handle = cx.add_window(Workspace::new);
    for _ in 0..2 {
        handle
            .update(cx, |w, window, cx| w.load_vault(root.clone(), window, cx))
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, _, cx| {
                assert_eq!(w.tabs.len(), 2);
                assert!(std::rc::Rc::ptr_eq(&w.tabs[0].save, &w.tabs[1].save));
                assert!(w.tabs[0].pane.read(cx).reading);
                assert_eq!(
                    w.tabs[0].pane.read(cx).editor.read(cx).selected_range(),
                    0..0
                );
                assert!(!w.tabs[1].pane.read(cx).reading);
                assert!(!w.tabs[1].pane.read(cx).live);
                assert_eq!(
                    w.tabs[1].pane.read(cx).editor.read(cx).selected_range(),
                    4..4
                );
                assert_eq!(w.active, Some(1));
                assert_eq!(w.main_tab(), Some(0));
                let split = w.views.split.as_ref().unwrap();
                assert_eq!(split.source, w.tabs[1].id);
                assert!(split.pinned);
                assert_eq!(split.pane.read(cx).editor.read(cx).selected_range(), 7..7);
                assert!(w.views.secondary_focused);
            })
            .unwrap();
    }
    let saved =
        inkstone_core::preferences::Preferences::load(&root.join(".inkstone-workspace.json"));
    assert_eq!(saved.main_tab_index, Some(0));
    assert_eq!(saved.split_source_tab_index, Some(1));
    assert_eq!(saved.open_paths.len(), 2);
}

#[gpui::test]
fn new_tab_command_shares_document_and_keeps_independent_view_state(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-new-view-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.md"), "甲\n乙").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.add_tab("a.md".into(), Some("甲\n乙".into()), false, window, cx);
            w.tabs[0].pane.update(cx, |p, cx| {
                p.reading = true;
                p.editor.update(cx, |s, cx| s.set_selected_range(4..4, cx));
            });
            w.execute_command(85, window, cx);
            assert_eq!(w.tabs.len(), 2);
            assert!(std::rc::Rc::ptr_eq(&w.tabs[0].save, &w.tabs[1].save));
            assert_ne!(w.tabs[0].pane.entity_id(), w.tabs[1].pane.entity_id());
            w.tabs[1].pane.update(cx, |p, cx| {
                assert!(p.reading);
                assert_eq!(p.editor.read(cx).selected_range(), 4..4);
                p.reading = false;
                p.editor
                    .update(cx, |s, cx| s.replace_text_in_range(None, "X", window, cx));
            });
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert!(w.tabs[0].pane.read(cx).reading);
            assert_eq!(
                w.tabs[0].pane.read(cx).editor.read(cx).selected_range(),
                4..4
            );
            assert_eq!(w.tabs[0].save.editor.read(cx).value(), "甲\nX乙");
            w.save_all(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(root.join("a.md")).unwrap(),
        "甲\nX乙"
    );
    handle
        .update(cx, |w, window, cx| {
            w.close_tab_at(1, window, cx);
            assert_eq!(w.tabs.len(), 1);
            assert!(w.tabs[0].pane.read(cx).reading);
        })
        .unwrap();
}

#[gpui::test]
fn new_tab_from_split_keeps_split_and_rejects_pending_composition(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.add_tab("a.md".into(), Some("one\ntwo".into()), false, window, cx);
            w.split_active(false, window, cx);
            let split = w.views.split.as_ref().unwrap().pane.clone();
            split.update(cx, |p, cx| {
                p.live = false;
                p.editor.update(cx, |s, cx| s.set_selected_range(5..5, cx));
            });
            w.execute_command(85, window, cx);
            assert_eq!(w.tabs.len(), 2);
            assert_eq!(
                w.views.split.as_ref().unwrap().pane.entity_id(),
                split.entity_id()
            );
            assert!(!w.views.secondary_focused);
            assert!(!w.tabs[1].pane.read(cx).live);
            assert_eq!(
                w.tabs[1].pane.read(cx).editor.read(cx).selected_range(),
                5..5
            );
            split.read(cx).editor.clone().update(cx, |s, cx| {
                s.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx)
            });
            w.execute_command(85, window, cx);
            assert_eq!(w.tabs.len(), 2);
            assert!(w.ui.closed.is_empty());
        })
        .unwrap();
}

#[gpui::test]
fn closed_shared_view_reopens_without_changing_the_surviving_view(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            w.tabs[0].pane.update(cx, |p, cx| {
                p.reading = true;
                p.editor.update(cx, |s, cx| s.set_selected_range(3..3, cx));
            });
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            let survivor = w.tabs[1].pane.clone();
            survivor
                .read(cx)
                .editor
                .clone()
                .update(cx, |s, cx| s.set_selected_range(6..6, cx));
            w.close_tab_at(0, window, cx);
            let editor = survivor.read(cx).editor.clone();
            editor.update(cx, |s, cx| {
                s.replace_and_mark_text_in_range(None, "你", Some(1..1), window, cx)
            });
            w.execute_command(17, window, cx);
            assert_eq!(w.tabs.len(), 1);
            assert_eq!(w.ui.closed.len(), 1);
            editor.update(cx, |s, cx| s.replace_text_in_range(None, "", window, cx));
            w.execute_command(17, window, cx);
            assert_eq!(w.tabs.len(), 2);
            assert_eq!(w.tabs[0].pane.entity_id(), survivor.entity_id());
            assert!(!survivor.read(cx).reading);
            assert_eq!(editor.read(cx).selected_range(), 6..6);
            assert!(w.tabs[1].pane.read(cx).reading);
            assert_eq!(
                w.tabs[1].pane.read(cx).editor.read(cx).selected_range(),
                3..3
            );
            assert!(std::rc::Rc::ptr_eq(&w.tabs[0].save, &w.tabs[1].save));
        })
        .unwrap();
}

#[gpui::test]
fn closing_shared_view_keeps_dirty_document_until_last_view_saves(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-shared-close-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.md"), "原文").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            w.tabs[1].pane.read(cx).editor.clone().update(cx, |s, cx| {
                s.set_selected_range(6..6, cx);
                s.replace_text_in_range(None, "X", window, cx);
            });
            w.tabs[0].save.persistence.test_set_conflict(true);
            w.tabs[0]
                .save
                .persistence
                .test_set_error(Some("验收冲突".into()));
            w.close_tab_at(1, window, cx);
            assert_eq!(w.tabs.len(), 1);
            assert_eq!(w.tabs[0].save.editor.read(cx).value(), "原文X");
            assert!(w.tabs[0].save.persistence.is_dirty());
            assert!(w.tabs[0].save.persistence.has_conflict());
            w.close_tab_at(0, window, cx);
            assert_eq!(w.tabs.len(), 1);
            w.tabs[0].save.persistence.test_set_conflict(false);
            w.tabs[0].save.persistence.test_set_error(None);
            w.close_tab_at(0, window, cx);
            assert_eq!(w.tabs.len(), 1, "last view waits for its save");
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| assert!(w.tabs.is_empty()))
        .unwrap();
    assert_eq!(std::fs::read_to_string(root.join("a.md")).unwrap(), "原文X");
}

#[gpui::test]
fn split_survives_source_view_close_and_keeps_editing_and_undo(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    for with_peer in [false, true] {
        let handle = cx.add_window(Workspace::new);
        let editor = handle
            .update(cx, |w, window, cx| {
                w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
                if with_peer {
                    w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
                }
                w.focus_primary(0, window, cx);
                w.split_active(false, window, cx);
                let pane = w.views.split.as_ref().unwrap().pane.clone();
                let editor = pane.read(cx).editor.clone();
                pane.update(cx, |p, _| p.live = false);
                editor.update(cx, |s, cx| s.set_selected_range(3..3, cx));
                w.focus_primary(0, window, cx);
                w.close_tab_at(0, window, cx);
                assert_eq!(w.tabs.len(), 1);
                if with_peer {
                    let split = w.views.split.as_ref().unwrap();
                    assert_eq!(split.source, w.tabs[0].id);
                    assert_eq!(split.pane.entity_id(), pane.entity_id());
                } else {
                    assert!(w.views.split.is_none());
                    assert_eq!(w.tabs[0].pane.entity_id(), pane.entity_id());
                }
                assert!(!pane.read(cx).live);
                assert_eq!(editor.read(cx).selected_range(), 3..3);
                editor.update(cx, |s, cx| s.focus(window, cx));
                editor
            })
            .unwrap();
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();
        visual.update(|w, cx| w.draw(cx).clear(cx));
        visual.simulate_platform_keystrokes("x");
        visual.run_until_parked();
        editor.read_with(&visual, |s, _| assert_eq!(s.value(), "原x文"));
        handle
            .update(&mut visual, |w, _, cx| {
                assert_eq!(w.tabs[0].save.editor.read(cx).value(), "原x文")
            })
            .unwrap();
        visual.simulate_platform_keystrokes("ctrl-z");
        visual.run_until_parked();
        editor.read_with(&visual, |s, _| assert_eq!(s.value(), "原文"));
    }
}

#[gpui::test]
fn shared_document_paths_follow_rename_and_recovery_copy(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-shared-path-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.md"), "原文").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            let mirror = w.tabs[1].pane.read(cx).editor.clone();
            mirror.update(cx, |s, cx| {
                s.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx)
            });
            w.manage_named_note(w.tabs[0].id, false, "renamed.md".into(), window, cx);
            assert!(!w.file_writes.operation_active());
            mirror.update(cx, |s, cx| s.replace_text_in_range(None, "", window, cx));
            w.manage_named_note(w.tabs[0].id, false, "renamed.md".into(), window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!root.join("a.md").exists());
    handle
        .update(cx, |w, window, cx| {
            assert!(
                w.tabs
                    .iter()
                    .all(|tab| tab.path == std::path::Path::new("renamed.md"))
            );
            assert_eq!(*w.tabs[0].save.path.borrow(), PathBuf::from("renamed.md"));
            w.tabs[1].pane.read(cx).editor.clone().update(cx, |s, cx| {
                s.set_selected_range(6..6, cx);
                s.replace_text_in_range(None, "X", window, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    let copy = handle
        .update(cx, |w, window, cx| {
            w.save_copy(window, cx);
            let path = w.tabs[0].path.clone();
            assert!(w.tabs.iter().all(|tab| tab.path == path));
            assert_eq!(*w.tabs[0].save.path.borrow(), path);
            path
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(root.join(&copy)).unwrap(), "原文X");
    assert_eq!(
        std::fs::read_to_string(root.join("renamed.md")).unwrap(),
        "原文"
    );
}

#[gpui::test]
fn shared_document_rename_survives_origin_view_removal(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-shared-rename-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.md"), "原文").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            w.manage_named_note(w.tabs[0].id, false, "b.md".into(), window, cx);
            w.tabs.remove(0);
            w.active = Some(0);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| {
            assert_eq!(w.tabs[0].path, PathBuf::from("b.md"));
            assert_eq!(*w.tabs[0].save.path.borrow(), PathBuf::from("b.md"));
            assert!(!w.tabs[0].save.persistence.is_saving());
        })
        .unwrap();
    assert_eq!(std::fs::read_to_string(root.join("b.md")).unwrap(), "原文");
}

#[gpui::test]
fn trashing_shared_document_closes_all_its_views(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-shared-trash-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.md"), "原文").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            w.split_active(false, window, cx);
            w.manage_named_note(w.tabs[0].id, true, String::new(), window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| {
            assert!(w.tabs.is_empty());
            assert!(w.views.split.is_none());
            assert!(w.views.main.is_none());
        })
        .unwrap();
    assert!(!root.join("a.md").exists());
}

#[gpui::test]
fn external_reload_updates_the_shared_owner_after_its_first_view_closes(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-shared-reload-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.md"), "原文").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            w.tabs.remove(0);
            w.active = Some(0);
            std::fs::write(root.join("a.md"), "外部修改").unwrap();
            w.refresh(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, cx| {
            let tab = &w.tabs[0];
            assert_eq!(tab.save.editor.read(cx).value(), "外部修改");
            assert_eq!(tab.pane.read(cx).editor.read(cx).value(), "外部修改");
            assert!(!tab.save.persistence.is_dirty());
            assert!(!tab.save.persistence.has_conflict());
        })
        .unwrap();
}

#[gpui::test]
fn shared_document_views_keep_history_after_owner_view_closes(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let (owner, mirror) = handle
        .update(cx, |w, window, cx| {
            w.add_tab("a.md".into(), Some("abc".into()), false, window, cx);
            let owner = w.tabs[0].pane.read(cx).editor.clone();
            owner.update(cx, |s, cx| s.set_selected_range(1..1, cx));
            w.add_tab(
                "a.md".into(),
                Some("stale disk text".into()),
                false,
                window,
                cx,
            );
            let mirror = w.tabs[1].pane.read(cx).editor.clone();
            assert_ne!(owner.entity_id(), mirror.entity_id());
            assert!(std::rc::Rc::ptr_eq(&w.tabs[0].save, &w.tabs[1].save));
            mirror.update(cx, |s, cx| {
                assert_eq!(s.value(), "abc");
                s.set_selected_range(3..3, cx);
                s.replace_text_in_range(None, "X", window, cx);
                s.focus(window, cx);
            });
            (owner, mirror)
        })
        .unwrap();
    cx.run_until_parked();
    owner.read_with(cx, |s, _| {
        assert_eq!(s.value(), "abcX");
        assert_eq!(s.selected_range(), 1..1);
    });
    handle
        .update(cx, |w, window, cx| {
            w.tabs.remove(0);
            w.active = Some(0);
            mirror.update(cx, |s, cx| s.focus(window, cx));
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.update(|w, cx| w.draw(cx).clear(cx));
    visual.simulate_platform_keystrokes("ctrl-z");
    visual.run_until_parked();
    mirror.read_with(&visual, |s, _| {
        assert_eq!(s.value(), "abc");
        assert_eq!(s.selected_range(), 3..3);
    });
    visual.simulate_platform_keystrokes("ctrl-y");
    visual.run_until_parked();
    mirror.read_with(&visual, |s, _| assert_eq!(s.value(), "abcX"));
    visual.simulate_platform_keystrokes("y");
    visual.run_until_parked();
    owner.read_with(&visual, |s, _| assert_eq!(s.value(), "abcXy"));
    mirror.read_with(&visual, |s, _| assert_eq!(s.value(), "abcXy"));
}

#[gpui::test]
fn shared_document_save_survives_removing_the_originating_view(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-shared-save-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.md"), "原文").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            for tab in &w.tabs {
                tab.pane
                    .read(cx)
                    .editor
                    .clone()
                    .update(cx, |s, cx| s.set_value("原文新", window, cx));
            }
            w.tabs[0].save.persistence.test_set_dirty(true);
            w.save_all(window, cx);
            assert!(w.tabs.iter().all(|tab| tab.save.persistence.is_saving()));
            // Closing one view must not orphan the document's pending save.
            w.tabs.remove(0);
            w.active = Some(0);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(root.join("a.md")).unwrap(),
        "原文新"
    );
    handle
        .update(cx, |w, window, cx| {
            let tab = &w.tabs[0];
            assert!(!tab.save.persistence.is_saving());
            assert!(!tab.save.persistence.is_dirty());
            assert!(!tab.save.persistence.has_conflict());
            assert!(tab.save.persistence.error().is_none());
            assert_eq!(tab.save.persistence.baseline().as_deref(), Some("原文新"));
            tab.pane.read(cx).editor.clone().update(cx, |s, cx| {
                s.select_all(window, cx);
                s.replace_text_in_range(None, "继续", window, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| w.save_all(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(root.join("a.md")).unwrap(), "继续");
}

#[gpui::test]
fn closing_an_unchanged_split_cannot_revert_a_new_primary_edit(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-stale-split-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.md"), "原文").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            let primary = w.tabs[0].pane.read(cx).editor.clone();
            w.split_active(false, window, cx);
            w.focus_primary(0, window, cx);
            primary.update(cx, |s, cx| {
                s.set_selected_range(6..6, cx);
                s.replace_text_in_range(None, "X", window, cx);
            });
            w.close_split(window, cx);
            assert!(w.views.split.is_none());
            assert_eq!(primary.read(cx).value(), "原文X");
            assert!(!w.request_window_close(window, cx));
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(root.join("a.md")).unwrap(), "原文X");
}

#[gpui::test]
fn unchanged_primary_cannot_overwrite_a_new_split_edit(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            let primary = w.tabs[0].pane.read(cx).editor.clone();
            w.split_active(false, window, cx);
            let mirror = w.views.split.as_ref().unwrap().pane.read(cx).editor.clone();
            mirror.update(cx, |s, cx| {
                s.set_selected_range(6..6, cx);
                s.replace_text_in_range(None, "X", window, cx);
            });
            w.sync_to_split(w.tabs[0].id, window, cx);
            assert_eq!(mirror.read(cx).value(), "原文X");
            w.close_split(window, cx);
            assert_eq!(primary.read(cx).value(), "原文X");
        })
        .unwrap();
}

#[gpui::test]
fn primary_composition_stays_local_until_commit(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let (primary, mirror) = handle
        .update(cx, |w, window, cx| {
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            let primary = w.tabs[0].pane.read(cx).editor.clone();
            w.split_active(false, window, cx);
            let mirror = w.views.split.as_ref().unwrap().pane.read(cx).editor.clone();
            w.focus_primary(0, window, cx);
            primary.update(cx, |s, cx| {
                s.set_selected_range(6..6, cx);
                s.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx);
            });
            w.sync_to_split(w.tabs[0].id, window, cx);
            (primary, mirror)
        })
        .unwrap();
    cx.run_until_parked();
    mirror.read_with(cx, |s, _| assert_eq!(s.value(), "原文"));
    handle
        .update(cx, |_, window, cx| {
            primary.update(cx, |s, cx| s.replace_text_in_range(None, "", window, cx));
        })
        .unwrap();
    cx.run_until_parked();
    mirror.read_with(cx, |s, _| assert_eq!(s.value(), "原文"));
    handle
        .update(cx, |_, window, cx| {
            primary.update(cx, |s, cx| {
                s.replace_and_mark_text_in_range(None, "你", Some(1..1), window, cx)
            });
        })
        .unwrap();
    cx.run_until_parked();
    mirror.read_with(cx, |s, _| assert_eq!(s.value(), "原文"));
    handle
        .update(cx, |_, window, cx| {
            primary.update(cx, |s, cx| s.unmark_text(window, cx));
        })
        .unwrap();
    cx.run_until_parked();
    mirror.read_with(cx, |s, _| assert_eq!(s.value(), "原文你"));
    handle
        .update(cx, |_, window, cx| {
            primary.update(cx, |s, cx| s.undo(&gpui_component::input::Undo, window, cx));
        })
        .unwrap();
    cx.run_until_parked();
    mirror.read_with(cx, |s, _| assert_eq!(s.value(), "原文"));
}

#[gpui::test]
fn split_creation_waits_for_committed_text(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            let editor = w.tabs[0].pane.read(cx).editor.clone();
            editor.update(cx, |s, cx| {
                s.set_selected_range(6..6, cx);
                s.replace_and_mark_text_in_range(None, "你", Some(1..1), window, cx);
            });
            w.split_active(false, window, cx);
            assert!(w.views.split.is_none());
            assert!(editor.update(cx, |s, cx| s.marked_text_range(window, cx).is_some()));
            editor.update(cx, |s, cx| s.unmark_text(window, cx));
            w.split_active(false, window, cx);
            let split = w.views.split.as_ref().unwrap();
            assert_eq!(split.pane.read(cx).editor.read(cx).value(), "原文你");
        })
        .unwrap();
}

#[gpui::test]
fn split_unmark_commits_and_saves_without_an_additional_text_edit(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-split-unmark-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.md"), "原文").unwrap();
    let handle = cx.add_window(Workspace::new);
    let editor = handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            w.split_active(false, window, cx);
            let editor = w.views.split.as_ref().unwrap().pane.read(cx).editor.clone();
            editor.update(cx, |s, cx| {
                s.set_selected_range(6..6, cx);
                s.replace_and_mark_text_in_range(None, "你", Some(1..1), window, cx);
            });
            w.save_all(window, cx);
            editor
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(root.join("a.md")).unwrap(), "原文");
    handle
        .update(cx, |w, window, cx| {
            assert_eq!(w.tabs[0].pane.read(cx).editor.read(cx).value(), "原文");
            editor.update(cx, |s, cx| s.unmark_text(window, cx));
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert_eq!(w.tabs[0].pane.read(cx).editor.read(cx).value(), "原文你");
            assert!(w.tabs[0].save.persistence.is_dirty());
            w.save_all(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(root.join("a.md")).unwrap(),
        "原文你"
    );
    handle
        .update(cx, |w, window, cx| {
            let owner = w.tabs[0].pane.read(cx).editor.clone();
            owner.update(cx, |s, cx| s.undo(&gpui_component::input::Undo, window, cx));
        })
        .unwrap();
    cx.run_until_parked();
    editor.read_with(cx, |s, _| assert_eq!(s.value(), "原文"));
}
#[gpui::test]
fn split_undo_groups_continuous_typing_but_keeps_paste_separate(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let editor = handle
        .update(cx, |w, window, cx| {
            w.add_tab("a.md".into(), Some(String::new()), false, window, cx);
            w.split_active(false, window, cx);
            w.views.split.as_ref().unwrap().pane.read(cx).editor.clone()
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.update(|w, cx| w.draw(cx).clear(cx));
    visual.simulate_platform_keystrokes("a b c");
    visual.run_until_parked();
    editor.read_with(&visual, |s, _| assert_eq!(s.value(), "abc"));
    visual.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("X".into())));
    visual.simulate_platform_keystrokes("ctrl-v");
    visual.run_until_parked();
    editor.read_with(&visual, |s, _| assert_eq!(s.value(), "abcX"));
    visual.simulate_platform_keystrokes("ctrl-z");
    visual.run_until_parked();
    editor.read_with(&visual, |s, _| assert_eq!(s.value(), "abc"));
    visual.simulate_platform_keystrokes("ctrl-z");
    visual.run_until_parked();
    editor.read_with(&visual, |s, _| assert_eq!(s.value(), ""));
    visual.simulate_platform_keystrokes("ctrl-y ctrl-y");
    visual.run_until_parked();
    handle
        .update(&mut visual, |w, _, cx| {
            assert_eq!(editor.read(cx).value(), "abcX");
            assert_eq!(w.tabs[0].pane.read(cx).editor.read(cx).value(), "abcX");
        })
        .unwrap();
}
#[gpui::test]
fn split_multiple_carets_survive_undo_redo_and_further_input(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let editor = handle
        .update(cx, |w, window, cx| {
            w.add_tab("a.md".into(), Some("中\n文".into()), false, window, cx);
            w.split_active(false, window, cx);
            let editor = w.views.split.as_ref().unwrap().pane.read(cx).editor.clone();
            editor.update(cx, |s, cx| {
                s.set_selected_range(3..3, cx);
                s.focus(window, cx);
            });
            editor
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.update(|w, cx| w.draw(cx).clear(cx));
    visual.simulate_platform_keystrokes("ctrl-alt-down");
    visual.simulate_input("😀");
    visual.run_until_parked();
    visual.simulate_platform_keystrokes("ctrl-z");
    visual.run_until_parked();
    editor.read_with(&visual, |s, _| {
        assert_eq!(s.value(), "中\n文");
        assert!(s.has_multiple_selections());
    });
    visual.simulate_platform_keystrokes("ctrl-y");
    visual.run_until_parked();
    visual.simulate_input("Y");
    visual.run_until_parked();
    handle
        .update(&mut visual, |w, _, cx| {
            assert_eq!(editor.read(cx).value(), "中😀Y\n文😀Y");
            assert!(editor.read(cx).has_multiple_selections());
            assert_eq!(
                w.tabs[0].pane.read(cx).editor.read(cx).value(),
                "中😀Y\n文😀Y"
            );
            assert!(w.views.secondary_focused);
        })
        .unwrap();
}
#[gpui::test]
fn background_counts_from_split_do_not_change_active_view(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.add_tab(
                "long.md".into(),
                Some("word ".repeat(3000)),
                false,
                window,
                cx,
            );
            w.split_active(false, window, cx);
            w.views.split.as_ref().unwrap().pane.update(cx, |p, cx| {
                p.text_counts(cx);
            });
            w.focus_primary(0, window, cx);
            assert!(!w.views.secondary_focused);
        })
        .unwrap();
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| assert!(!w.views.secondary_focused))
        .unwrap();
}
#[gpui::test]
fn fonts_restore_across_vault_and_theme_changes(cx: &mut TestAppContext) {
    use inkstone_core::preferences::{Preferences, ThemeMode};
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-font-session-{}", std::process::id()));
    let first = root.join("first");
    let second = root.join("second");
    for vault in [&first, &second] {
        std::fs::create_dir_all(vault).unwrap();
        std::fs::write(vault.join("note.md"), "中文😀\n原文").unwrap();
    }
    let handle = cx.add_window(Workspace::new);
    let font = handle
        .update(cx, |w, _, _| {
            let font = w.ui.default_fonts.0.to_string();
            // TestPlatform has no font enumeration; use its already resolved interface family.
            w.ui.available_fonts = Arc::new(vec![font.clone()]);
            font
        })
        .unwrap();
    for (vault, custom) in [(&first, true), (&second, false)] {
        Preferences {
            theme: if custom {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            },
            interface_font: if custom { font.clone() } else { String::new() },
            text_font: if custom { font.clone() } else { String::new() },
            monospace_font: if custom { font.clone() } else { String::new() },
            open_paths: vec!["note.md".into()],
            ..Default::default()
        }
        .save(&vault.join(".inkstone-workspace.json"))
        .unwrap();
    }
    for (vault, custom) in [(&first, true), (&second, false), (&first, true)] {
        handle
            .update(cx, |w, window, cx| w.load_vault(vault.clone(), window, cx))
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                assert_eq!(w.tabs.len(), 1);
                let expected = if custom { font.as_str() } else { "" };
                for selector in &w.ui.font_selects {
                    assert_eq!(
                        selector.read(cx).selected_value().map(String::as_str),
                        Some(expected)
                    );
                }
                assert_eq!(w.ui.prefs.text_font, expected);
                assert_eq!(
                    w.tabs[0].pane.read(cx).text_font,
                    w.resolved_text_font(expected)
                );
                w.execute_command(22, window, cx);
                assert_eq!(
                    w.tabs[0].pane.read(cx).text_font,
                    w.resolved_text_font(expected)
                );
                assert_eq!(
                    w.tabs[0].pane.read(cx).editor.read(cx).value().as_ref(),
                    "中文😀\n原文"
                );
                w.watcher = None;
                w.persist_workspace(cx);
            })
            .unwrap();
        cx.run_until_parked();
        let saved = Preferences::load(&vault.join(".inkstone-workspace.json"));
        assert_eq!(saved.text_font, if custom { font.as_str() } else { "" });
        assert_eq!(
            std::fs::read_to_string(vault.join("note.md")).unwrap(),
            "中文😀\n原文"
        );
    }
}
#[gpui::test]
fn font_search_supports_mouse_and_keyboard_without_crossing_roles(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let name = handle
        .update(cx, |w, window, cx| {
            w.ui.settings = true;
            w.ui.settings_tab = 5;
            let name = ".SystemUIFont".to_string();
            // TestPlatform does not enumerate installed fonts; the virtual system family is portable.
            w.ui.available_fonts = Arc::new(vec![name.clone()]);
            for select in &w.ui.font_selects {
                select.update(cx, |state, cx| {
                    state.set_items(
                        gpui_component::select::SearchableVec::new(vec![
                            appearance::FontChoice {
                                name: String::new(),
                                missing: false,
                            },
                            appearance::FontChoice {
                                name: name.clone(),
                                missing: false,
                            },
                        ]),
                        window,
                        cx,
                    );
                });
            }
            window.focus(&w.ui.font_selects[1].read(cx).focus_handle(cx), cx);
            name
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1100.), px(800.)));
    visual.update(|w, cx| w.draw(cx).clear(cx));
    let trigger = visual.debug_bounds("font-text-trigger").unwrap();
    assert_eq!(trigger.size.width, px(240.));
    let content = handle
        .update(&mut visual, |w, _, _| w.ui.settings_scroll.bounds())
        .unwrap();
    assert!(trigger.left() >= content.center().x);
    visual.simulate_click(trigger.center(), Modifiers::default());
    visual.update(|w, cx| w.draw(cx).clear(cx));
    visual.simulate_input(&name);
    visual.run_until_parked();
    visual.update(|w, cx| w.draw(cx).clear(cx));
    visual.simulate_platform_keystrokes("enter");
    handle
        .update(&mut visual, |w, window, cx| {
            assert_eq!(w.ui.prefs.text_font, name);
            assert!(w.ui.prefs.interface_font.is_empty());
            assert!(w.ui.prefs.monospace_font.is_empty());
            window.focus(&w.ui.font_selects[0].read(cx).focus_handle(cx), cx);
        })
        .unwrap();
    visual.simulate_platform_keystrokes("down");
    visual.update(|w, cx| w.draw(cx).clear(cx));
    visual.simulate_input("默认");
    visual.run_until_parked();
    visual.update(|w, cx| w.draw(cx).clear(cx));
    visual.simulate_platform_keystrokes("enter");
    handle
        .update(&mut visual, |w, _, _| {
            assert!(w.ui.prefs.interface_font.is_empty());
            assert_eq!(w.ui.prefs.text_font, name);
        })
        .unwrap();
}
#[gpui::test]
fn font_preferences_reach_split_views_and_missing_fonts_fall_back(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            let chosen = w.ui.available_fonts.first().cloned().unwrap_or_default();
            w.ui.prefs.interface_font = chosen.clone();
            w.ui.prefs.text_font = chosen.clone();
            w.ui.prefs.monospace_font = chosen;
            w.add_tab("a.md".into(), Some("中文😀".into()), false, window, cx);
            w.split_active(false, window, cx);
            let expected = w.resolved_text_font(&w.ui.prefs.text_font);
            assert_eq!(w.tabs[0].pane.read(cx).text_font, expected);
            assert_eq!(
                w.views.split.as_ref().unwrap().pane.read(cx).text_font,
                expected
            );
            assert_eq!(
                gpui_component::Theme::global(cx).font_family,
                w.resolved_font(&w.ui.prefs.interface_font, &w.ui.default_fonts.0)
            );
            assert_eq!(
                gpui_component::Theme::global(cx).mono_font_family,
                w.resolved_font(&w.ui.prefs.monospace_font, &w.ui.default_fonts.1)
            );
            w.ui.prefs.text_font = "inkstone-nonexistent-font-123".into();
            w.apply_editor_preferences(window, cx);
            assert_eq!(w.tabs[0].pane.read(cx).text_font, w.ui.default_fonts.0);
            assert_eq!(
                w.tabs[0].pane.read(cx).editor.read(cx).value().as_ref(),
                "中文😀"
            );
        })
        .unwrap();
}
#[gpui::test]
fn text_font_resolution_skips_uninstalled_families(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, _, _| {
            let system = w.ui.default_fonts.0.clone();
            w.ui.available_fonts = Arc::new(vec!["PingFang SC".into()]);
            // Neither the configured nor the Windows fallback is installed.
            // The platform UI family stays resolvable, so bold spans keep
            // their weight instead of dropping to a default-weight fallback.
            assert_eq!(w.resolved_text_font(""), system);
            assert_eq!(w.resolved_text_font("Inkstone Missing Font"), system);
            // An installed CJK fallback wins over the system family.
            w.ui.available_fonts =
                Arc::new(vec!["PingFang SC".into(), "Microsoft YaHei UI".into()]);
            assert_eq!(w.resolved_text_font("").as_ref(), "Microsoft YaHei UI");
            // An installed user choice wins over every fallback.
            assert_eq!(w.resolved_text_font("pingfang sc").as_ref(), "PingFang SC");
        })
        .unwrap();
}
#[gpui::test]
fn system_theme_updates_views_but_respects_manual_override(cx: &mut TestAppContext) {
    use inkstone_core::preferences::ThemeMode;
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.add_tab("a.md".into(), Some("# A".into()), false, window, cx);
            w.split_active(false, window, cx);
            w.set_theme(ThemeMode::Dark, window, cx);
            w.update_system_theme(true, window, cx);
            assert!(!w.ui.prefs.light);
            w.set_theme(ThemeMode::System, window, cx);
            for light in [false, true] {
                w.update_system_theme(light, window, cx);
                assert_eq!(w.ui.prefs.light, light);
                assert_eq!(w.tabs[0].pane.read(cx).light, light);
                assert_eq!(w.views.split.as_ref().unwrap().pane.read(cx).light, light);
            }
            w.execute_command(22, window, cx);
            assert_eq!(w.ui.prefs.theme, ThemeMode::Dark);
            w.update_system_theme(true, window, cx);
            assert!(!w.ui.prefs.light);
            assert_eq!(
                w.tabs[0].pane.read(cx).editor.read(cx).value().as_ref(),
                "# A"
            );
        })
        .unwrap();
}
#[gpui::test]
fn settings_content_scrolls_inside_short_windows(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.bind_keys([KeyBinding::new("escape", ClosePalette, None)]);
    });
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.ui.settings = true;
            window.focus(&w.ui.modal_focus, cx);
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1000.), px(420.)));
    visual.update(|w, cx| w.draw(cx).clear(cx));
    handle
        .update(&mut visual, |w, _, _| {
            let scroll = &w.ui.settings_scroll;
            let bounds = scroll.bounds();
            assert!(
                bounds.size.height > px(80.) && bounds.bottom() <= px(404.),
                "{bounds:?}"
            );
            assert!(
                scroll.max_offset().y > px(0.),
                "settings must overflow vertically"
            );
            scroll.scroll_to_bottom();
        })
        .unwrap();
    visual.update(|w, cx| w.draw(cx).clear(cx));
    handle
        .update(&mut visual, |w, _, _| {
            let scroll = &w.ui.settings_scroll;
            let last = scroll.bounds_for_item(scroll.children_count() - 1).unwrap();
            assert!(last.bottom() + scroll.offset().y <= scroll.bounds().bottom() + px(1.));
            assert!(last.top() + scroll.offset().y >= scroll.bounds().top());
        })
        .unwrap();
    for tab in 1..7 {
        handle
            .update(&mut visual, |w, _, _| {
                w.ui.settings_tab = tab;
                w.ui.settings_scroll.set_offset(Point::default());
            })
            .unwrap();
        visual.update(|w, cx| w.draw(cx).clear(cx));
        handle
            .update(&mut visual, |w, _, _| {
                let bounds = w.ui.settings_scroll.bounds();
                assert!(
                    bounds.size.height > px(0.) && bounds.bottom() <= px(404.),
                    "tab {tab}: {bounds:?}"
                );
            })
            .unwrap();
    }
    visual.simulate_platform_keystrokes("escape");
    handle
        .update(&mut visual, |w, _, _| assert!(!w.ui.settings))
        .unwrap();
}
#[gpui::test]
fn editor_settings_update_existing_and_new_split_views(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.add_tab("a.md".into(), Some("- 中文".into()), false, window, cx);
            let a = w.current_pane().unwrap();
            w.ui.prefs.use_tabs = false;
            w.ui.prefs.tab_size = 6;
            w.ui.prefs.line_spacing = 2.;
            w.apply_editor_preferences(window, cx);
            w.split_active(false, window, cx);
            assert_eq!(
                w.views
                    .split
                    .as_ref()
                    .unwrap()
                    .pane
                    .read(cx)
                    .indentation
                    .tab_size,
                6
            );
            w.ui.tab_width.update(cx, |_, cx| {
                cx.emit(gpui_component::slider::SliderEvent::Change(2f32.into()))
            });
            w.ui.font_size_slider.update(cx, |_, cx| {
                cx.emit(gpui_component::slider::SliderEvent::Change(10f32.into()))
            });
            assert_eq!(a.read(cx).editor.read(cx).value().as_ref(), "- 中文");
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, cx| {
            assert_eq!(w.ui.prefs.tab_size, 2);
            assert_eq!(w.ui.prefs.font_size, 10.);
            for pane in [&w.tabs[0].pane, &w.views.split.as_ref().unwrap().pane] {
                assert_eq!(pane.read(cx).indentation.tab_size, 2);
                assert!(!pane.read(cx).indentation.hard_tabs);
                assert_eq!(pane.read(cx).font_size, 10.);
                assert_eq!(pane.read(cx).line_spacing, 2.);
            }
        })
        .unwrap();
}
#[gpui::test]
fn default_view_applies_to_opened_notes_but_preserves_new_and_restored_views(
    cx: &mut TestAppContext,
) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.add_tab("a.md".into(), Some("# A".into()), false, window, cx);
            let a = w.current_pane().unwrap();
            w.set_default_view(true, cx);
            assert!(!a.read(cx).reading);
            w.add_tab("b.md".into(), Some("# B".into()), false, window, cx);
            let b = w.current_pane().unwrap();
            assert!(b.read(cx).reading);
            w.split_active(false, window, cx);
            assert!(w.views.split.as_ref().unwrap().pane.read(cx).reading);
            w.set_default_view(false, cx);
            assert!(b.read(cx).reading);
            assert!(w.views.split.as_ref().unwrap().pane.read(cx).reading);
            w.set_default_view(true, cx);
            Workspace::restore_view_state(
                &b,
                &inkstone_core::preferences::ViewState {
                    reading: false,
                    ..Default::default()
                },
                cx,
            );
            assert!(!b.read(cx).reading);
            w.add_tab("new.md".into(), None, true, window, cx);
            assert!(!w.current_pane().unwrap().read(cx).reading);
            assert_eq!(a.read(cx).editor.read(cx).value().as_ref(), "# A");
            assert_eq!(b.read(cx).editor.read(cx).value().as_ref(), "# B");
        })
        .unwrap();
}
#[gpui::test]
fn default_editing_mode_updates_open_views_and_preserves_reading_state(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.ui.prefs.default_live_preview = false;
            w.add_tab("a.md".into(), Some("# A".into()), false, window, cx);
            let a = w.current_pane().unwrap();
            assert!(!a.read(cx).live);
            w.execute_command(7, window, cx);
            w.apply_editor_preferences(window, cx);
            assert!(a.read(cx).live);
            w.add_tab("b.md".into(), Some("# B".into()), false, window, cx);
            assert!(!w.current_pane().unwrap().read(cx).live);
            assert!(a.read(cx).live);
            w.split_active(false, window, cx);
            a.update(cx, |pane, _| pane.reading = true);
            w.set_default_editing_mode(true, cx);
            assert!(a.read(cx).reading && a.read(cx).live);
            assert!(w.views.split.as_ref().unwrap().pane.read(cx).live);
            w.set_default_editing_mode(false, cx);
            assert!(a.read(cx).reading && !a.read(cx).live);
            assert!(!w.views.split.as_ref().unwrap().pane.read(cx).live);
            Workspace::restore_view_state(
                &a,
                &inkstone_core::preferences::ViewState {
                    reading: true,
                    live: true,
                    ..Default::default()
                },
                cx,
            );
            assert!(a.read(cx).live);
            assert!(!w.ui.prefs.default_live_preview);
            assert_eq!(a.read(cx).editor.read(cx).value().as_ref(), "# A");
        })
        .unwrap();
}
#[gpui::test]
fn search_validation_reports_inline_errors_without_overwriting_other_status(
    cx: &mut TestAppContext,
) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.fulltext = true;
            w.search
                .update(cx, |s, cx| s.set_value("/[bad/", window, cx));
            w.run_search(cx);
            assert!(!w.ui.search_error.is_empty());
            assert_eq!(w.notifications.text(), w.ui.search_error);
            assert!(!w.ui.search_loading);
            assert!(!w.ui.search_has_more);
            w.search
                .update(cx, |s, cx| s.set_value("valid", window, cx));
            w.run_search(cx);
            assert!(w.ui.search_error.is_empty());
            assert!(w.notifications.text().is_empty());
            w.search
                .update(cx, |s, cx| s.set_value("(broken", window, cx));
            w.run_search(cx);
            assert!(!w.ui.search_error.is_empty());
            w.notifications.publish("保存冲突待处理".into());
            w.search
                .update(cx, |s, cx| s.set_value("valid", window, cx));
            w.run_search(cx);
            assert!(w.ui.search_error.is_empty());
            assert_eq!(w.notifications.text(), "保存冲突待处理");
        })
        .unwrap();
}
#[gpui::test]
fn search_loads_beyond_two_hundred_and_resets_for_new_query(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            Arc::make_mut(&mut w.index).update("many.md".into(), "hit\n".repeat(450));
            w.fulltext = true;
            w.search.update(cx, |s, cx| s.set_value("hit", window, cx));
            w.run_search(cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, cx| {
            assert_eq!(w.search_results.len(), 200);
            assert!(w.ui.search_has_more);
            w.load_more_search(cx);
            w.load_more_search(cx);
            assert_eq!(w.ui.search_limit, 400);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, cx| {
            assert_eq!(w.search_results.len(), 400);
            w.load_more_search(cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert_eq!(w.search_results.len(), 450);
            assert!(!w.ui.search_has_more);
            w.search
                .update(cx, |s, cx| s.set_value("missing", window, cx));
            w.run_search(cx);
            assert_eq!(w.ui.search_limit, 200);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| {
            assert!(w.search_results.is_empty());
            assert!(!w.ui.search_loading);
        })
        .unwrap();
}
#[gpui::test]
fn grouped_search_collapses_rows_and_header_opens_first_match(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let source = "前言😀 alpha\n下一行 alpha\n";
    handle
        .update(cx, |w, window, cx| {
            w.add_tab("a.md".into(), Some(source.into()), false, window, cx);
            Arc::make_mut(&mut w.index).update("a.md".into(), source.into());
            Arc::make_mut(&mut w.index).update("b.md".into(), "alpha".into());
            w.fulltext = true;
            w.ui.left_mode = 1;
            w.search
                .update(cx, |s, cx| s.set_value("alpha", window, cx));
            w.run_search(cx);
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1100.), px(650.)));
    for _ in 0..3 {
        visual.run_until_parked();
        visual.update(|w, cx| w.draw(cx).clear(cx));
    }
    let expanded = handle
        .update(&mut visual, |w, _, cx| {
            assert_eq!(w.search_results.len(), 3);
            assert!(w.ui.search_group_scroll.bounds_for_item(2).is_none());
            let height =
                w.ui.search_group_scroll
                    .bounds_for_item(0)
                    .unwrap()
                    .size
                    .height;
            w.ui.search_collapsed.insert("a.md".into());
            cx.notify();
            height
        })
        .unwrap();
    for _ in 0..3 {
        visual.run_until_parked();
        visual.update(|w, cx| w.draw(cx).clear(cx));
    }
    let click = handle
        .update(&mut visual, |w, _, _| {
            let bounds = w.ui.search_group_scroll.bounds_for_item(0).unwrap();
            assert!(bounds.size.height < expanded);
            bounds.origin + point(px(70.), px(14.))
        })
        .unwrap();
    visual.simulate_click(click, Modifiers::default());
    visual.run_until_parked();
    handle
        .update(&mut visual, |w, window, cx| {
            assert_eq!(
                w.current_pane().unwrap().read(cx).editor.read(cx).cursor(),
                source.find("alpha").unwrap()
            );
            w.search
                .update(cx, |s, cx| s.set_value("changed", window, cx));
            w.run_search(cx);
            assert!(w.ui.search_collapsed.is_empty());
        })
        .unwrap();
}
#[gpui::test]
fn fulltext_case_setting_changes_background_results(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            Arc::make_mut(&mut w.index).update("note.md".into(), "Alpha\nalpha".into());
            w.fulltext = true;
            w.search
                .update(cx, |s, cx| s.set_value("Alpha", window, cx));
            w.run_search(cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, cx| {
            assert_eq!(w.search_results.len(), 2);
            w.ui.prefs.search_case_sensitive = true;
            w.run_search(cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| {
            assert_eq!(w.search_results.len(), 1);
            assert_eq!(w.search_results[0].line, 1);
        })
        .unwrap();
}
#[gpui::test]
fn quick_switch_queries_do_not_replace_fulltext_search(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.focus_search(true, window, cx);
            w.search.update(cx, |s, cx| {
                s.set_value("content:work file:note", window, cx)
            });
            w.run_search(cx);
            w.focus_search(false, window, cx);
            assert!(w.search.read(cx).value().is_empty());
            w.search
                .update(cx, |s, cx| s.set_value("filename query", window, cx));
            w.run_search(cx);
            w.close_overlays(window, cx);
            assert_eq!(w.search.read(cx).value().as_ref(), "content:work file:note");
            assert!(w.fulltext);
            w.focus_search(false, window, cx);
            assert_eq!(w.ui.prefs.search_query, "content:work file:note");
            w.focus_search(false, window, cx);
            w.add_tab("note.md".into(), Some("body".into()), false, window, cx);
            assert_eq!(w.search.read(cx).value().as_ref(), "content:work file:note");
        })
        .unwrap();
}
#[gpui::test]
fn property_list_conversion_preserves_scalar_commas_and_pending_items(cx: &mut TestAppContext) {
    use inkstone_core::properties::Kind;
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.add_tab(
                "note.md".into(),
                Some("---\naliases: 'Smith, John'\n---\nbody".into()),
                false,
                window,
                cx,
            );
            w.edit_property("aliases", "\"Smith, John\"", window, cx);
            assert_eq!(w.property_list_values(cx).unwrap(), ["Smith, John"]);
            w.save_property(window, cx);
            let editor = w.current_pane().unwrap().read(cx).editor.clone();
            assert_eq!(
                inkstone_core::index::parse(&editor.read(cx).value()).aliases,
                ["Smith, John"]
            );
            w.edit_property("", "", window, cx);
            w.ui.property_key
                .update(cx, |s, cx| s.set_value("custom", window, cx));
            w.ui.property_value
                .update(cx, |s, cx| s.set_value("One, two", window, cx));
            w.change_property_kind(Kind::List, window, cx);
            assert_eq!(w.property_list_values(cx).unwrap(), ["One, two"]);
            w.ui.property_list_entry
                .update(cx, |s, cx| s.set_value("未确认的项目", window, cx));
            w.change_property_kind(Kind::Text, window, cx);
            assert!(
                w.ui.property_value
                    .read(cx)
                    .value()
                    .contains("未确认的项目")
            );
            assert!(w.ui.property_list_entry.read(cx).value().is_empty());
            w.close_overlays(window, cx);
            assert!(!editor.read(cx).value().contains("custom:"));
        })
        .unwrap();
}
#[gpui::test]
fn property_list_items_add_remove_save_and_undo_without_losing_punctuation(
    cx: &mut TestAppContext,
) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            let source = "---\naliases: [原始]\n---\n正文";
            w.add_tab("note.md".into(), Some(source.into()), false, window, cx);
            w.edit_property("aliases", "[\"原始\"]", window, cx);
            w.ui.property_list_entry
                .update(cx, |s, cx| s.set_value("Smith, John", window, cx));
            assert!(w.add_property_list_item(window, cx));
            assert_eq!(w.property_list_values(cx).unwrap(), ["原始", "Smith, John"]);
            w.remove_property_list_item(0, window, cx);
            w.ui.property_list_entry
                .update(cx, |s, cx| s.set_value("含\"引号\"的项目", window, cx));
            w.save_property(window, cx);
            let editor = w.current_pane().unwrap().read(cx).editor.clone();
            assert_eq!(
                inkstone_core::index::parse(&editor.read(cx).value()).aliases,
                ["Smith, John", "含\"引号\"的项目"]
            );
            editor.update(cx, |s, cx| s.undo(&gpui_component::input::Undo, window, cx));
            assert_eq!(editor.read(cx).value().as_ref(), source);
            w.edit_property("aliases", "[\"原始\"]", window, cx);
            w.remove_property_list_item(0, window, cx);
            w.close_overlays(window, cx);
            assert_eq!(editor.read(cx).value().as_ref(), source);
        })
        .unwrap();
}
#[gpui::test]
fn property_calendar_syncs_manual_values_and_saves_selected_dates(cx: &mut TestAppContext) {
    use gpui_component::date_picker::{DatePickerEvent, DateTime};
    use inkstone_core::properties::Kind;
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.add_tab(
                "note.md".into(),
                Some("---\ndate: '2024-02-29'\n---\nbody".into()),
                false,
                window,
                cx,
            );
            w.ui.prefs.property_types.insert("date".into(), Kind::Date);
            w.edit_property("date", "\"2024-02-29\"", window, cx);
            assert_eq!(
                w.ui.property_dates[0]
                    .read(cx)
                    .date_time()
                    .start()
                    .unwrap()
                    .date(),
                chrono::NaiveDate::from_ymd_opt(2024, 2, 29).unwrap()
            );
            let selected = chrono::NaiveDate::from_ymd_opt(2026, 10, 1)
                .unwrap()
                .and_hms_opt(12, 34, 56)
                .unwrap();
            w.ui.property_dates[0].update(cx, |_, cx| {
                cx.emit(DatePickerEvent::Change(DateTime::Single(Some(selected))))
            });
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert_eq!(w.ui.property_value.read(cx).value().as_ref(), "2026-10-01");
            w.save_property(window, cx);
            assert!(
                w.current_pane()
                    .unwrap()
                    .read(cx)
                    .editor
                    .read(cx)
                    .value()
                    .contains("date: \"2026-10-01\"")
            );
            w.ui.prefs
                .property_types
                .insert("date".into(), Kind::DateTime);
            w.edit_property("date", "\"2026-10-01T12:34:56\"", window, cx);
            assert_eq!(
                w.ui.property_dates[1]
                    .read(cx)
                    .date_time()
                    .start()
                    .unwrap()
                    .format("%H:%M:%S")
                    .to_string(),
                "12:34:56"
            );
            w.accept_property_date(1, DateTime::Single(None), window, cx);
            assert!(w.ui.property_value.read(cx).value().is_empty());
            w.close_overlays(window, cx);
            w.accept_property_date(
                1,
                DateTime::Single(Some(chrono::Local::now().naive_local())),
                window,
                cx,
            );
            assert!(w.ui.property_value.read(cx).value().is_empty());
        })
        .unwrap();
}
#[gpui::test]
fn property_types_preserve_numeric_text_and_validate_conversions(cx: &mut TestAppContext) {
    use inkstone_core::properties::Kind;
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            let source = "---\ncode: '123'\n---\nbody";
            w.add_tab("note.md".into(), Some(source.into()), false, window, cx);
            w.edit_property("code", "\"123\"", window, cx);
            w.save_property(window, cx);
            let editor = w.current_pane().unwrap().read(cx).editor.clone();
            assert!(editor.read(cx).value().contains("code: \"123\""));
            assert_eq!(w.ui.prefs.property_types["code"], Kind::Text);
            w.edit_property("code", "\"123\"", window, cx);
            w.ui.property_kind = Kind::Number;
            w.save_property(window, cx);
            assert!(editor.read(cx).value().contains("code: 123"));
            assert_eq!(w.ui.prefs.property_types["code"], Kind::Number);
            w.edit_property("code", "123", window, cx);
            w.ui.property_value
                .update(cx, |s, cx| s.set_value("not a number", window, cx));
            w.save_property(window, cx);
            assert!(w.ui.property_row.is_some());
            assert!(editor.read(cx).value().contains("code: 123"));
            assert_eq!(w.ui.property_error, "请输入有效数字。");
            w.edit_property("code", "123", window, cx);
            assert!(w.ui.property_error.is_empty());
        })
        .unwrap();
}
#[gpui::test]
fn property_rename_delete_undo_and_stale_dialog(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            let source = "---\nold: value\nother: keep\n---\n正文";
            w.add_tab("note.md".into(), Some(source.into()), false, window, cx);
            let editor = w.current_pane().unwrap().read(cx).editor.clone();
            w.edit_property("old", "value", window, cx);
            w.ui.property_key
                .update(cx, |s, cx| s.set_value("new", window, cx));
            w.save_property(window, cx);
            assert!(!editor.read(cx).value().contains("old:"));
            assert!(editor.read(cx).value().contains("new:"));
            editor.update(cx, |s, cx| s.undo(&gpui_component::input::Undo, window, cx));
            assert_eq!(editor.read(cx).value().as_ref(), source);
            w.edit_property("old", "value", window, cx);
            w.delete_property(window, cx);
            assert_eq!(
                editor.read(cx).value().as_ref(),
                "---\nother: keep\n---\n正文"
            );
            editor.update(cx, |s, cx| s.undo(&gpui_component::input::Undo, window, cx));
            assert_eq!(editor.read(cx).value().as_ref(), source);
            w.edit_property("old", "value", window, cx);
            editor.update(cx, |s, cx| {
                s.replace_all(format!("{source}外部变化"), window, cx)
            });
            w.delete_property(window, cx);
            assert!(w.ui.property_row.is_some());
            assert_eq!(
                editor.read(cx).value().as_ref(),
                format!("{source}外部变化")
            );
            assert!(w.notifications.text().contains("笔记已变更"));
            assert_eq!(w.ui.property_error, w.notifications.text());
        })
        .unwrap();
}
#[gpui::test]
fn property_editor_preserves_multiline_aliases_and_rejects_invalid_lists(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            let source = "---\naliases:\n  - 'Smith, John'\n  - 中文\n---\n正文😀";
            w.add_tab("note.md".into(), Some(source.into()), false, window, cx);
            let property = inkstone_core::properties::parse(source).remove(0);
            w.edit_property(&property.name, &property.value, window, cx);
            assert!(w.ui.property_value.read(cx).value().contains("Smith, John"));
            w.save_property(window, cx);
            assert!(w.ui.property_row.is_none());
            let editor = w.current_pane().unwrap().read(cx).editor.clone();
            assert_eq!(
                inkstone_core::index::parse(&editor.read(cx).value()).aliases,
                ["Smith, John", "中文"]
            );
            editor.update(cx, |s, cx| s.undo(&gpui_component::input::Undo, window, cx));
            assert_eq!(editor.read(cx).value().as_ref(), source);
            w.edit_property("aliases", "[broken", window, cx);
            w.save_property(window, cx);
            assert!(w.ui.property_row.is_some());
            assert_eq!(editor.read(cx).value().as_ref(), source);
        })
        .unwrap();
}
#[gpui::test]
fn reading_quote_link_opens_its_source_relative_note(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    for (case, source, target) in [
        (0, "> [前往](../other.md)\n", "other.md"),
        (1, "> [前往](../name%5Cpart.md#Target)\n", r"name\part.md"),
    ] {
        if case == 1 && !cfg!(unix) {
            continue;
        }
        let handle = cx.add_window(Workspace::new);
        let root = std::env::temp_dir().join(format!(
            "inkstone-reading-link-{}-{case}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("folder")).unwrap();
        std::fs::write(root.join("folder/root.md"), source).unwrap();
        std::fs::write(root.join(target), "# Target\n\n目的地").unwrap();
        if case == 1 {
            std::fs::create_dir_all(root.join("name")).unwrap();
            std::fs::write(root.join("name/part.md"), "# Target\n\n另一文件").unwrap();
        }
        handle
            .update(cx, |w, window, cx| {
                let vault = Vault::open(&root, app_dir().join("recovery")).unwrap();
                w.index = Arc::new(Index::build(&vault).unwrap());
                w.vault = Some(vault);
                w.add_tab(
                    "folder/root.md".into(),
                    Some(source.into()),
                    false,
                    window,
                    cx,
                );
                w.tabs[0].pane.update(cx, |p, cx| {
                    p.reading = true;
                    p.focus_view(window, cx);
                    cx.notify();
                });
            })
            .unwrap();
        cx.run_until_parked();
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.simulate_resize(size(px(1200.), px(820.)));
        visual.update(|w, cx| w.draw(cx).clear(cx));
        visual.run_until_parked();
        visual.update(|w, cx| w.draw(cx).clear(cx));
        let bounds = handle
            .update(&mut visual, |w, _, cx| {
                w.tabs[0].pane.read(cx).reading_bounds(cx)
            })
            .unwrap();
        visual.simulate_click(
            bounds.origin + point(px(28.), px(10.)),
            Modifiers::default(),
        );
        visual.run_until_parked();
        handle
            .update(&mut visual, |w, _, _| {
                assert_eq!(
                    w.tabs[w.active.unwrap()].path,
                    PathBuf::from(target),
                    "bounds={bounds:?}; status={}",
                    w.notifications.text()
                )
            })
            .unwrap();
        visual.run_until_parked();
        std::fs::remove_dir_all(root).unwrap();
    }
}
#[gpui::test]
fn file_location_settings_control_note_and_attachment_writes(cx: &mut TestAppContext) {
    use inkstone_core::locations::Location;
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let root = std::env::temp_dir().join(format!("inkstone-file-locations-{}", std::process::id()));
    std::fs::create_dir_all(root.join("project")).unwrap();
    std::fs::write(root.join("project/start.md"), "").unwrap();
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.add_tab(
                "project/start.md".into(),
                Some("".into()),
                false,
                window,
                cx,
            );
            w.ui.prefs.locations.notes = Location::Current;
            w.focus_new(window, cx);
            w.name.update(cx, |s, cx| s.set_value("未命名", window, cx));
            w.submit_name(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(root.join("project/未命名.md").is_file());
    handle
        .update(cx, |w, window, cx| {
            w.ui.prefs.locations.attachments = Location::Subfolder;
            w.ui.prefs.locations.attachment_folder = "media".into();
            w.paste_image("image.png".into(), b"fixture".to_vec(), window, cx);
            w.current_pane()
                .unwrap()
                .read(cx)
                .editor
                .clone()
                .update(cx, |s, cx| {
                    s.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx)
                });
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert_eq!(w.file_writes.pending(), 1);
            let editor = w.current_pane().unwrap().read(cx).editor.clone();
            assert_eq!(editor.read(cx).value(), "ni");
            editor.update(cx, |s, cx| s.replace_text_in_range(None, "你", window, cx));
        })
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(60));
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            let text = w.tabs[w.active.unwrap()]
                .pane
                .read(cx)
                .editor
                .read(cx)
                .value();
            assert!(text.contains("![[image.png]]"));
            assert!(
                text.contains('你'),
                "attachment insertion must preserve committed input"
            );
            assert_eq!(w.file_writes.pending(), 0);
            assert!(
                w.tree_files
                    .contains(&PathBuf::from("project/media/image.png"))
            );
            w.save_all(window, cx);
            w.ui.prefs.locations.notes = Location::Folder;
            w.ui.prefs.locations.note_folder = "inbox".into();
            w.focus_new(window, cx);
            w.name.update(cx, |s, cx| s.set_value("未命名", window, cx));
            w.submit_name(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(root.join("inbox/未命名.md").is_file());
    assert_eq!(
        std::fs::read(root.join("project/media/image.png")).unwrap(),
        b"fixture"
    );
    handle
        .update(cx, |w, window, cx| {
            let count = w.tabs.len();
            w.ui.prefs.locations.note_folder = "../outside".into();
            w.focus_new(window, cx);
            assert_eq!(w.tabs.len(), count);
            assert!(w.notifications.text().contains("库内文件夹"));
        })
        .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn duplicate_opens_snapshot_without_retargeting_original_tab(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let root = std::env::temp_dir().join(format!("inkstone-duplicate-ui-{}", std::process::id()));
    std::fs::create_dir_all(root.join("folder")).unwrap();
    std::fs::write(root.join("folder/source.md"), "original").unwrap();
    let original = handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.add_tab(
                "folder/source.md".into(),
                Some("original".into()),
                false,
                window,
                cx,
            );
            let id = w.tabs[0].id;
            w.tabs[0].pane.read(cx).editor.clone().update(cx, |s, cx| {
                s.set_selected_range(8..8, cx);
                s.replace(" 新编辑😀", window, cx);
            });
            w.duplicate_current(window, cx);
            assert_eq!(w.file_writes.pending(), 1);
            id
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, cx| {
            assert_eq!(w.file_writes.pending(), 0);
            assert_eq!(w.tabs.len(), 2);
            let old = w.tabs.iter().find(|t| t.id == original).unwrap();
            assert_eq!(old.path, PathBuf::from("folder/source.md"));
            assert_eq!(old.save.persistence.baseline().as_deref(), Some("original"));
            assert_eq!(
                old.pane.read(cx).editor.read(cx).value(),
                "original 新编辑😀"
            );
            let copy = &w.tabs[w.active.unwrap()];
            assert_eq!(copy.path, PathBuf::from("folder/source 副本.md"));
            assert!(w.tree_files.contains(&copy.path));
            assert!(w.index.notes.contains_key(&copy.path));
            assert_eq!(
                copy.save.persistence.baseline().as_deref(),
                Some("original 新编辑😀")
            );
            assert_eq!(
                std::fs::read_to_string(root.join(&copy.path)).unwrap(),
                "original 新编辑😀"
            );
            assert_eq!(
                std::fs::read_to_string(root.join("folder/source.md")).unwrap(),
                "original"
            );
        })
        .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn explorer_sort_preserves_folders_selection_and_reacts_to_dates(cx: &mut TestAppContext) {
    use inkstone_core::file_order::SortBy;
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, _, cx| {
            let mut index = Index::default();
            index.update("note10.md".into(), "ten".into());
            index.update("note2.md".into(), "two".into());
            let old = std::time::SystemTime::UNIX_EPOCH;
            Arc::make_mut(
                index
                    .notes
                    .get_mut(std::path::Path::new("note10.md"))
                    .unwrap(),
            )
            .times
            .modified = Some(old);
            Arc::make_mut(
                index
                    .notes
                    .get_mut(std::path::Path::new("note2.md"))
                    .unwrap(),
            )
            .times
            .modified = Some(old + Duration::from_secs(10));
            w.index = Arc::new(index);
            w.ui.folders = vec!["Folder".into()];
            w.sync_index_ui(cx);
            assert!(w.tree.read(cx).entry(0).unwrap().item().is_folder());
            assert_eq!(
                w.tree.read(cx).entry(1).unwrap().item().label.as_ref(),
                "note2.md"
            );
            w.tree
                .update(cx, |tree, cx| tree.set_selected_index(Some(2), cx));
            w.ui.prefs.sort_descending = true;
            w.rebuild_sorted_tree(cx);
            assert!(w.tree.read(cx).entry(0).unwrap().item().is_folder());
            assert_eq!(
                w.tree.read(cx).entry(1).unwrap().item().label.as_ref(),
                "note10.md"
            );
            assert_eq!(
                w.tree.read(cx).selected_item().unwrap().label.as_ref(),
                "note10.md"
            );
            w.ui.prefs.sort_by = SortBy::Modified;
            w.sync_index_ui(cx);
            assert_eq!(
                w.tree.read(cx).entry(1).unwrap().item().label.as_ref(),
                "note2.md"
            );
            Arc::make_mut(
                Arc::make_mut(&mut w.index)
                    .notes
                    .get_mut(std::path::Path::new("note10.md"))
                    .unwrap(),
            )
            .times
            .modified = Some(old + Duration::from_secs(20));
            w.sync_index_ui(cx);
            assert_eq!(
                w.tree.read(cx).entry(1).unwrap().item().label.as_ref(),
                "note10.md"
            );
            assert_eq!(
                w.tree.read(cx).selected_item().unwrap().label.as_ref(),
                "note10.md"
            );
        })
        .unwrap();
}

#[gpui::test]
fn explorer_rebuild_preserves_large_nested_expansion_and_selection(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, _, cx| {
            for i in 0..500 {
                let parent = PathBuf::from(format!("Folder{i}"));
                let child = parent.join("nested");
                w.tree_files.push(child.join("note.md"));
                w.ui.folders
                    .extend([parent.clone(), child.clone(), parent.join("empty")]);
                w.ui.prefs.expanded_folders.extend([parent, child]);
            }
            w.rebuild_sorted_tree(cx);
            let selected: SharedString = PathBuf::from("Folder250")
                .join("nested")
                .join("note.md")
                .to_string_lossy()
                .to_string()
                .into();
            w.tree.update(cx, |tree, cx| {
                let index = tree.index_of(&selected).unwrap();
                tree.set_selected_index(Some(index), cx);
            });
            w.ui.prefs.sort_descending = true;
            w.rebuild_sorted_tree(cx);
            let tree = w.tree.read(cx);
            assert_eq!(tree.selected_item().unwrap().id, selected);
            assert_eq!(tree.entry(0).unwrap().item().label.as_ref(), "Folder499");
            for i in 0..500 {
                let parent = PathBuf::from(format!("Folder{i}"));
                for folder in [parent.clone(), parent.join("nested")] {
                    let id: SharedString = folder.to_string_lossy().to_string().into();
                    let entry = tree.entry(tree.index_of(&id).unwrap()).unwrap();
                    assert!(entry.is_folder());
                    assert!(entry.is_expanded());
                }
                let id: SharedString = parent.join("empty").to_string_lossy().to_string().into();
                let entry = tree.entry(tree.index_of(&id).unwrap()).unwrap();
                assert!(entry.is_folder());
                assert!(!entry.is_expanded());
            }
        })
        .unwrap();
}

#[gpui::test]
fn rename_link_prompt_supports_skip_once_always_and_conflict(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let root = std::env::temp_dir().join(format!("inkstone-link-prompt-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.md"), "A").unwrap();
    std::fs::write(root.join("source.md"), "[[a]]").unwrap();
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.add_tab("a.md".into(), Some("A".into()), false, window, cx);
            w.name.update(cx, |s, cx| s.set_value("b.md", window, cx));
            w.manage_note(false, window, cx);
            w.edit_property("", "", window, cx);
            w.ui.property_value
                .update(cx, |s, cx| s.set_value("未提交值", window, cx));
        })
        .unwrap();
    cx.run_until_parked();
    assert!(root.join("b.md").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("source.md")).unwrap(),
        "[[a]]"
    );
    handle
        .update(cx, |w, window, cx| {
            assert_eq!(w.ui.link_update.as_ref().unwrap().len(), 1);
            w.close_overlays(window, cx);
            assert!(w.ui.property_row.is_some());
            assert_eq!(w.ui.property_value.read(cx).value(), "未提交值");
            w.close_overlays(window, cx);
        })
        .unwrap();
    std::fs::write(root.join("source.md"), "[[b]]").unwrap();
    for (name, always) in [("c.md", false), ("d.md", true)] {
        handle
            .update(cx, |w, window, cx| {
                w.name.update(cx, |s, cx| s.set_value(name, window, cx));
                w.manage_note(false, window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                assert!(w.ui.link_update.is_some());
                let pending = w.file_writes.begin();
                let edits = w.ui.link_update.clone();
                let old_preference = w.ui.prefs.always_update_links;
                w.confirm_link_updates(always, window, cx);
                assert_eq!(w.ui.link_update, edits);
                assert_eq!(w.ui.prefs.always_update_links, old_preference);
                assert_eq!(w.file_writes.pending(), 1);
                assert!(!w.file_writes.operation_active());
                assert!(w.file_writes.finish(pending));
                w.confirm_link_updates(always, window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(
            std::fs::read_to_string(root.join("source.md")).unwrap(),
            format!("[[/{}]]", name.trim_end_matches(".md"))
        );
    }
    handle
        .update(cx, |w, window, cx| {
            assert!(w.ui.prefs.always_update_links);
            let pending = w.file_writes.begin();
            let edits = vec![(PathBuf::from("source.md"), "[[/d]]".into(), "[[d]]".into())];
            w.offer_link_updates(edits.clone(), window, cx);
            assert_eq!(w.ui.link_update, Some(edits));
            assert_eq!(w.file_writes.pending(), 1);
            assert_eq!(
                std::fs::read_to_string(root.join("source.md")).unwrap(),
                "[[/d]]"
            );
            assert!(w.file_writes.finish(pending));
            w.confirm_link_updates(false, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(root.join("source.md")).unwrap(),
        "[[d]]"
    );
    handle
        .update(cx, |w, window, cx| {
            w.name.update(cx, |s, cx| s.set_value("e.md", window, cx));
            w.manage_note(false, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(root.join("source.md")).unwrap(),
        "[[/e]]"
    );
    handle
        .update(cx, |w, window, cx| {
            assert!(w.ui.link_update.is_none());
            w.ui.prefs.always_update_links = false;
            w.name.update(cx, |s, cx| s.set_value("f.md", window, cx));
            w.manage_note(false, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    std::fs::write(root.join("source.md"), "外部变更").unwrap();
    handle
        .update(cx, |w, window, cx| {
            w.confirm_link_updates(false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(root.join("source.md")).unwrap(),
        "外部变更"
    );
    handle
        .update(cx, |w, _, _| {
            assert!(w.notifications.text().contains("未更新"));
            assert!(!w.file_writes.operation_active());
        })
        .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn folder_move_updates_disk_open_tabs_and_session_paths(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let root = std::env::temp_dir().join(format!("inkstone-folder-move-ui-{}", std::process::id()));
    std::fs::create_dir_all(root.join("old")).unwrap();
    let source = "[[target]] [outside](../outside.md)";
    std::fs::write(root.join("old/note.md"), source).unwrap();
    std::fs::write(root.join("old/target.md"), "target").unwrap();
    std::fs::write(root.join("outside.md"), "[[old/note|alias]]").unwrap();
    handle
        .update(cx, |w, window, cx| {
            w.ui.prefs.always_update_links = true;
            let vault = Vault::open(&root, app_dir().join("recovery")).unwrap();
            w.index = Arc::new(Index::build(&vault).unwrap());
            w.vault = Some(vault);
            w.add_tab("old/note.md".into(), Some(source.into()), false, window, cx);
            w.ui.prefs.bookmarks.push("old/note.md".into());
            w.ui.closed.push("old/target.md".into());
            w.manage_folder("old".into(), Some("archive/new".into()), window, cx);
            assert!(w.file_writes.operation_active());
            assert_eq!(w.file_writes.pending(), 1);
            w.save_all(window, cx);
            assert!(!w.tabs[0].save.persistence.is_saving());
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, cx| {
            assert!(!w.file_writes.operation_active());
            assert_eq!(w.file_writes.pending(), 0);
            assert_eq!(w.tabs[0].path, PathBuf::from("archive/new/note.md"));
            assert_eq!(
                w.ui.prefs.bookmarks[0],
                PathBuf::from("archive/new/note.md")
            );
            assert_eq!(w.ui.closed[0], PathBuf::from("archive/new/target.md"));
            let disk = std::fs::read_to_string(root.join("archive/new/note.md")).unwrap();
            assert_eq!(disk, "[[/archive/new/target]] [outside](../../outside.md)");
            assert_eq!(w.tabs[0].save.persistence.baseline().as_ref(), Some(&disk));
            assert_eq!(w.tabs[0].pane.read(cx).editor.read(cx).value(), disk);
            assert!(!w.tabs[0].save.persistence.has_conflict());
            assert_eq!(
                std::fs::read_to_string(root.join("outside.md")).unwrap(),
                "[[/archive/new/note|alias]]"
            );
        })
        .unwrap();
    handle
        .update(cx, |w, window, cx| {
            w.manage_folder("archive/new".into(), Some("final".into()), window, cx);
            let editor = w.tabs[0].pane.read(cx).editor.clone();
            editor.update(cx, |s, cx| {
                let end = s.value().len();
                s.set_selected_range(end..end, cx);
                s.replace(" 新编辑😀", window, cx);
            });
            w.tabs[0].save.persistence.test_set_dirty(true);
            w.save_pending(window, cx);
            assert!(!w.tabs[0].save.persistence.is_saving());
            w.refresh_requested = true;
            w.refresh(window, cx);
            assert!(w.refresh_requested);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, cx| {
            assert_eq!(w.tabs[0].path, PathBuf::from("final/note.md"));
            assert!(w.tabs[0].save.persistence.has_conflict());
            assert!(
                w.tabs[0]
                    .pane
                    .read(cx)
                    .editor
                    .read(cx)
                    .value()
                    .ends_with(" 新编辑😀")
            );
            assert!(!root.join("archive/new").exists());
            let disk = std::fs::read_to_string(root.join("final/note.md")).unwrap();
            assert_eq!(disk, "[[/final/target]] [outside](../outside.md)");
        })
        .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn trashing_a_folder_updates_the_tree_without_rereading_other_notes(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!(
        "inkstone-folder-trash-ui-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("资料")).unwrap();
    std::fs::write(root.join("keep.md"), "# Keep").unwrap();
    std::fs::write(root.join("资料/note.md"), "# Moved").unwrap();
    std::fs::write(root.join("资料/image.png"), []).unwrap();
    let vault = Vault::open(&root, app_dir().join("recovery")).unwrap();
    let index = Arc::new(Index::build(&vault).unwrap());
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(vault);
            w.index = index.clone();
            w.files = index.note_paths();
            w.ui.folders = vec!["资料".into()];
            w.sync_index_ui(cx);
            w.add_tab(
                "资料/note.md".into(),
                Some("# Moved".into()),
                false,
                window,
                cx,
            );
            w.ui.prefs.bookmarks.push("资料/note.md".into());
            w.ui.prefs.expanded_folders.push("资料".into());
            // A full rebuild would fail while decoding this unchanged note.
            std::fs::write(root.join("keep.md"), [0xff]).unwrap();
            w.manage_folder("资料".into(), None, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, cx| {
            assert_eq!(w.notifications.text(), "文件夹已移入可恢复回收站。");
            assert!(!w.file_writes.operation_active());
            assert!(
                w.tabs
                    .iter()
                    .all(|tab| tab.path != std::path::Path::new("资料/note.md"))
            );
            assert!(w.ui.prefs.bookmarks.is_empty());
            assert!(w.ui.prefs.expanded_folders.is_empty());
            assert!(!w.ui.folders.iter().any(|path| path.starts_with("资料")));
            assert!(
                !w.index
                    .notes
                    .contains_key(std::path::Path::new("资料/note.md"))
            );
            assert!(std::sync::Arc::ptr_eq(
                &index.notes[std::path::Path::new("keep.md")],
                &w.index.notes[std::path::Path::new("keep.md")]
            ));
            assert!(!w.index.files.contains(&PathBuf::from("资料/image.png")));
            let tree = w.tree.read(cx);
            assert!(tree.index_of(&gpui::SharedString::from("资料")).is_none());
            assert!(
                tree.index_of(&gpui::SharedString::from("keep.md"))
                    .is_some()
            );
        })
        .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn embedded_task_write_checks_the_source_snapshot(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let root = std::env::temp_dir().join(format!("inkstone-embedded-task-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let source = "- [ ] 源任务😀\r\n";
    std::fs::write(root.join("source.md"), source).unwrap();
    let mut index = inkstone_core::index::Index::default();
    index.update("source.md".into(), source.into());
    let embed = "![源任务](source.md)";
    let rendered = inkstone_core::rendering::reading_snapshot(
        &index,
        std::path::Path::new("host.md"),
        std::sync::Arc::new(inkstone_core::syntax::Snapshot::new(embed)),
        0..embed.len(),
    );
    let target = rendered.tasks[0].clone();
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.toggle_referenced_task(target.clone(), true, window, cx);
            assert_eq!(w.file_writes.pending(), 1);
            assert!(!w.request_window_close(window, cx));
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(root.join("source.md")).unwrap(),
        "- [x] 源任务😀\r\n"
    );
    handle
        .update(cx, |w, _, _| {
            assert_eq!(w.file_writes.pending(), 0);
            assert!(
                w.index
                    .notes
                    .get(std::path::Path::new("source.md"))
                    .unwrap()
                    .parsed
                    .tasks[0]
                    .checked
            );
        })
        .unwrap();
    std::fs::write(root.join("source.md"), "外部已更新").unwrap();
    handle
        .update(cx, |w, window, cx| {
            w.toggle_referenced_task(target, false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(root.join("source.md")).unwrap(),
        "外部已更新"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn menu_quit_waits_for_saves_and_blocks_conflicts(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let root = std::env::temp_dir().join(format!("inkstone-menu-quit-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.add_tab("退出保存.md".into(), None, true, window, cx);
            w.tabs[0].pane.read(cx).editor.clone().update(cx, |s, cx| {
                s.replace("菜单退出前保存", window, cx);
            });
            w.tabs[0].save.persistence.test_set_conflict(true);
            w.request_app_quit(window, cx);
            assert!(!w.quit_requested);
            assert!(!w.ui.window_close_requested);
            w.tabs[0].save.persistence.test_set_conflict(false);
            w.request_app_quit(window, cx);
            assert!(w.quit_requested);
            assert!(w.ui.window_close_requested);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert!(w.request_window_close(window, cx));
        })
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("退出保存.md")).unwrap(),
        "菜单退出前保存"
    );
    let prefs =
        inkstone_core::preferences::Preferences::load(&root.join(".inkstone-workspace.json"));
    assert_eq!(prefs.active_path, Some("退出保存.md".into()));
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn failed_workspace_save_can_retry_or_close_without_bypassing_note_safety(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let root =
        std::env::temp_dir().join(format!("inkstone-settings-failure-{}", std::process::id()));
    std::fs::create_dir_all(root.join(".inkstone-workspace.json")).unwrap();
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.add_tab("safe.md".into(), Some("original".into()), false, window, cx);
            assert!(!w.request_window_close(window, cx));
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert!(w.settings_save.error().is_some());
            assert!(!w.ui.window_close_requested);
            w.tick(window, cx);
            assert!(
                !w.settings_save.is_busy(),
                "failed saves do not retry forever"
            );
            assert!(!w.request_window_close(window, cx));
            w.ui.discard_workspace_on_close = true;
            assert!(w.request_window_close(window, cx));
            w.tabs[0].save.persistence.test_set_conflict(true);
            assert!(
                !w.request_window_close(window, cx),
                "discarding layout never discards notes"
            );
            w.tabs[0].save.persistence.test_set_conflict(false);
            w.ui.discard_workspace_on_close = false;
            w.settings_save.retry();
            std::fs::remove_dir(root.join(".inkstone-workspace.json")).unwrap();
            w.persist_workspace(cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert!(w.settings_save.error().is_none());
            assert!(w.request_window_close(window, cx));
        })
        .unwrap();
    assert!(root.join(".inkstone-workspace.json").is_file());
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn window_close_waits_for_note_and_session_writes(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let root = std::env::temp_dir().join(format!("inkstone-shutdown-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.add_tab("关闭保存.md".into(), None, true, window, cx);
            w.tabs[0]
                .pane
                .read(cx)
                .editor
                .clone()
                .update(cx, |s, cx| s.replace("关闭时的内容😀", window, cx));
            assert!(!w.request_window_close(window, cx));
            assert!(w.ui.window_close_requested);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert!(w.request_window_close(window, cx));
        })
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("关闭保存.md")).unwrap(),
        "关闭时的内容😀"
    );
    let prefs =
        inkstone_core::preferences::Preferences::load(&root.join(".inkstone-workspace.json"));
    assert_eq!(prefs.active_path, Some("关闭保存.md".into()));
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn split_views_share_edits_and_undo_but_keep_independent_focus(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.add_tab("a.md".into(), Some("中文😀".into()), false, window, cx);
            w.split_active(false, window, cx);
            let editor = w.views.split.as_ref().unwrap().pane.read(cx).editor.clone();
            editor.update(cx, |s, cx| {
                s.set_selected_range("中文😀".len().."中文😀".len(), cx);
                s.replace(" 新文本", window, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert!(w.views.secondary_focused);
            assert!(w.tabs[0].save.persistence.is_dirty());
            let canonical = w.tabs[0].pane.read(cx).editor.clone();
            assert_eq!(canonical.read(cx).value().as_ref(), "中文😀 新文本");
            assert_eq!(canonical.read(cx).selected_range(), 0..0);
            canonical.update(cx, |s, cx| s.undo(&gpui_component::input::Undo, window, cx));
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            let mirror = w.views.split.as_ref().unwrap().pane.read(cx).editor.clone();
            assert_eq!(mirror.read(cx).value().as_ref(), "中文😀");
            assert!(!w.tabs[0].save.persistence.is_dirty());
            w.tabs[0]
                .pane
                .read(cx)
                .editor
                .clone()
                .update(cx, |s, cx| s.redo(&gpui_component::input::Redo, window, cx));
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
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
                "中文😀 新文本"
            );
            w.add_tab("b.md".into(), Some("B".into()), false, window, cx);
            assert_eq!(w.tabs[w.main_tab().unwrap()].path, PathBuf::from("a.md"));
            assert_eq!(w.tabs[w.active.unwrap()].path, PathBuf::from("b.md"));
            assert_ne!(w.tabs[1].pane, w.current_pane().unwrap());
            w.close_split(window, cx);
            assert!(w.views.split.is_none());
            assert_eq!(w.active, Some(0));
            assert_eq!(w.tabs.len(), 2);
        })
        .unwrap();
}

#[gpui::test]
fn quick_switcher_results_stay_inside_short_window_and_scroll_to_selection(
    cx: &mut TestAppContext,
) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.files = (0..30)
                .map(|i| PathBuf::from(format!("folder/中文笔记-{i:02}.md")))
                .collect();
            w.focus_search(false, window, cx);
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(900.), px(500.)));
    for _ in 0..3 {
        visual.run_until_parked();
        visual.update(|w, cx| w.draw(cx).clear(cx));
    }
    handle
        .update(&mut visual, |w, _, _| {
            let bounds = w.ui.modal_scroll.bounds();
            assert!(
                bounds.size.height > px(0.) && bounds.size.height <= px(360.),
                "{bounds:?}"
            );
            assert!(bounds.bottom() <= px(484.), "{bounds:?}");
        })
        .unwrap();
    visual.simulate_platform_keystrokes("down down down down down down down down down down down down down down down down down down down down");
    for _ in 0..3 {
        visual.run_until_parked();
        visual.update(|w, cx| w.draw(cx).clear(cx));
    }
    handle
        .update(&mut visual, |w, _, _| {
            assert_eq!(w.ui.selected, 20);
            let bounds = w.ui.modal_scroll.bounds();
            let item = w.ui.modal_scroll.bounds_for_item(20).unwrap();
            let offset = w.ui.modal_scroll.offset();
            assert!(offset.y < px(0.));
            assert!(item.top() + offset.y >= bounds.top() - px(1.));
            assert!(item.bottom() + offset.y <= bounds.bottom() + px(1.));
        })
        .unwrap();
}

#[gpui::test]
fn reopen_closed_tab_restores_mode_selection_and_folds(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-reopen-view-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let text = "# Heading\nbody\nmore\n\n# Second\ntail";
    std::fs::write(root.join("note.md"), text).unwrap();
    let handle = cx.add_window(Workspace::new);
    let expected = handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.add_tab("note.md".into(), Some(text.into()), false, window, cx);
            let pane = w.current_pane().unwrap();
            pane.update(cx, |p, cx| {
                p.fold_sections(Some(true), window, cx);
                p.reading = true;
                p.live = false;
                p.editor.update(cx, |s, cx| s.set_selected_range(2..2, cx));
            });
            let state = Workspace::snapshot_view("note.md".into(), &pane, cx);
            assert!(!state.folded_lines.is_empty());
            w.close_tab_at(0, window, cx);
            assert!(w.tabs.is_empty());
            w.execute_command(17, window, cx);
            state
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert_eq!(w.tabs.len(), 1);
            let pane = w.current_pane().unwrap();
            let actual = Workspace::snapshot_view("note.md".into(), &pane, cx);
            assert!(actual.reading);
            assert!(!actual.live);
            assert_eq!(actual.selection, expected.selection);
            assert_eq!(actual.folded_lines, expected.folded_lines);
            pane.update(cx, |p, cx| p.focus_view(window, cx));
        })
        .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn all_tabs_menu_opens_selects_and_reopens(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            for name in ["a", "b", "c"] {
                w.add_tab(
                    format!("{name}.md").into(),
                    Some(name.into()),
                    false,
                    window,
                    cx,
                );
            }
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1100.), px(800.)));
    let items = [
        "popup-menu-item-Integer(0)",
        "popup-menu-item-Integer(1)",
        "popup-menu-item-Integer(2)",
    ];
    for index in [0, 1] {
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let trigger = visual.debug_bounds("list-tabs").unwrap();
        visual.simulate_click(trigger.center(), Modifiers::default());
        visual.update(|window, cx| window.draw(cx).clear(cx));
        for item in items {
            assert!(
                visual.debug_bounds(item).is_some(),
                "the dropdown must show every open tab"
            );
        }
        let item = visual.debug_bounds(items[index]).unwrap();
        visual.simulate_click(item.center(), Modifiers::default());
        handle
            .update(&mut visual, |w, _, _| {
                assert_eq!(w.main_tab(), Some(index));
                assert_eq!(w.tabs.len(), 3);
            })
            .unwrap();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(visual.debug_bounds("popup-menu-item-Integer(0)").is_none());
    }
}

#[gpui::test]
fn middle_click_closes_only_the_pressed_tab_and_preserves_conflicts(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            for name in ["a", "b", "c"] {
                w.add_tab(
                    format!("{name}.md").into(),
                    Some(name.into()),
                    false,
                    window,
                    cx,
                );
            }
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    for _ in 0..3 {
        visual.run_until_parked();
        visual.update(|w, cx| w.draw(cx).clear(cx));
    }
    let position = handle
        .update(&mut visual, |w, _, _| {
            w.ui.tab_scroll.bounds_for_item(0).unwrap().center() + w.ui.tab_scroll.offset()
        })
        .unwrap();
    visual.simulate_mouse_up(position, MouseButton::Middle, Modifiers::default());
    handle
        .update(&mut visual, |w, _, _| assert_eq!(w.tabs.len(), 3))
        .unwrap();
    visual.simulate_mouse_down(position, MouseButton::Middle, Modifiers::default());
    visual.simulate_mouse_up(position, MouseButton::Middle, Modifiers::default());
    handle
        .update(&mut visual, |w, _, _| {
            assert_eq!(w.tabs.len(), 2);
            assert_eq!(w.tabs[w.active.unwrap()].path, PathBuf::from("c.md"));
            w.tabs[0].save.persistence.test_set_conflict(true);
        })
        .unwrap();
    for _ in 0..3 {
        visual.run_until_parked();
        visual.update(|w, cx| w.draw(cx).clear(cx));
    }
    let position = handle
        .update(&mut visual, |w, _, _| {
            w.ui.tab_scroll.bounds_for_item(0).unwrap().center() + w.ui.tab_scroll.offset()
        })
        .unwrap();
    visual.simulate_mouse_down(position, MouseButton::Middle, Modifiers::default());
    visual.simulate_mouse_up(position, MouseButton::Middle, Modifiers::default());
    handle
        .update(&mut visual, |w, _, _| assert_eq!(w.tabs.len(), 2))
        .unwrap();
}

#[gpui::test]
fn closing_reading_tab_clears_tree_selection_and_allows_reopening(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-close-reading-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("note.md"), "text").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, _, cx| {
            let vault = Vault::open(&root, app_dir().join("recovery")).unwrap();
            w.index = Arc::new(Index::build(&vault).unwrap());
            w.files = w.index.note_paths();
            w.vault = Some(vault);
            w.ui.prefs.left_open = true;
            w.ui.prefs.default_reading = true;
            w.ui.left_mode = 0;
            w.sync_index_ui(cx);
            w.rebuild_sorted_tree(cx);
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1100.), px(800.)));
    for _ in 0..2 {
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let bounds = visual.debug_bounds("tree-name-0").unwrap();
        visual.simulate_click(bounds.center(), Modifiers::default());
        visual.run_until_parked();
        handle
            .update(&mut visual, |w, window, cx| {
                assert_eq!(w.tabs.len(), 1);
                assert!(w.tabs[0].pane.read(cx).reading);
                assert_eq!(w.ui.tree_active, Some("note.md".into()));
                assert!(w.ui.tree_name.is_none());
                w.close_tab(window, cx);
                assert!(w.tabs.is_empty());
                assert!(w.active.is_none());
                assert!(w.ui.tree_active.is_none());
            })
            .unwrap();
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn closing_tabs_preserves_tree_selection_until_last_matching_view(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            for name in ["a", "a", "b"] {
                w.add_tab(
                    format!("{name}.md").into(),
                    Some(name.into()),
                    false,
                    window,
                    cx,
                );
            }
            w.ui.tree_active = Some("a.md".into());
            w.close_tab_at(0, window, cx);
            assert_eq!(w.ui.tree_active, Some("a.md".into()));
            w.close_tab_at(0, window, cx);
            assert!(w.ui.tree_active.is_none());
            assert_eq!(w.tabs[w.active.unwrap()].path, PathBuf::from("b.md"));
            w.ui.tree_active = Some("folder".into());
            w.close_tab_at(0, window, cx);
            assert_eq!(w.ui.tree_active, Some("folder".into()));
        })
        .unwrap();
}

#[gpui::test]
fn closing_background_tab_preserves_current_editor(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            for name in ["a", "b", "c"] {
                w.add_tab(
                    format!("{name}.md").into(),
                    Some(name.into()),
                    false,
                    window,
                    cx,
                );
            }
            let active = w.tabs[2].pane.clone();
            w.close_tab_at(0, window, cx);
            assert_eq!(w.tabs[w.active.unwrap()].pane, active);
            assert!(
                active
                    .read(cx)
                    .editor
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
            assert_eq!(w.ui.closed, vec![PathBuf::from("a.md")]);
        })
        .unwrap();
}
#[gpui::test]
fn session_restores_interleaved_blank_tabs_and_active_blank(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-blank-session-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.md"), "A").unwrap();
    std::fs::write(root.join("b.md"), "B").unwrap();
    inkstone_core::preferences::Preferences {
        open_paths: ["missing.md", "", "a.md", "", "b.md", ""]
            .into_iter()
            .map(PathBuf::from)
            .collect(),
        active_path: Some(PathBuf::new()),
        active_tab_index: Some(3),
        ..Default::default()
    }
    .save(&root.join(".inkstone-workspace.json"))
    .unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| w.load_vault(root.clone(), window, cx))
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert_eq!(
                w.tabs.iter().map(|t| t.path.clone()).collect::<Vec<_>>(),
                ["", "a.md", "", "b.md", ""]
                    .into_iter()
                    .map(PathBuf::from)
                    .collect::<Vec<_>>()
            );
            assert_eq!(w.active, Some(2));
            w.add_tab("c.md".into(), Some("C".into()), false, window, cx);
            assert_eq!(w.tabs.len(), 5);
            assert_eq!(
                w.tabs
                    .iter()
                    .filter(|t| t.path.as_os_str().is_empty())
                    .count(),
                2
            );
            w.watcher = None;
        })
        .unwrap();
    cx.run_until_parked();
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn quick_capture_respects_location_and_opens_distinct_editable_notes(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let root = std::env::temp_dir().join(format!("inkstone-capture-{}", std::process::id()));
    std::fs::create_dir_all(root.join("收集")).unwrap();
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.ui.prefs.locations.notes = inkstone_core::locations::Location::Folder;
            w.ui.prefs.locations.note_folder = "收集".into();
            w.ui.prefs.default_reading = true;
            w.quick_capture(window, cx);
            w.quick_capture(window, cx);
            assert_eq!(w.tabs.len(), 2);
            assert_ne!(w.tabs[0].path, w.tabs[1].path);
            assert!(
                w.tabs
                    .iter()
                    .all(|t| t.path.starts_with("收集") && !t.pane.read(cx).reading)
            );
            w.tabs[1]
                .save
                .editor
                .update(cx, |s, cx| s.set_value("中文 👩‍💻 速记", window, cx));
            w.save_all(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| w.save_all(window, cx))
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| {
            assert_eq!(
                std::fs::read_to_string(root.join(&w.tabs[1].path)).unwrap(),
                "中文 👩‍💻 速记"
            );
        })
        .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn empty_tabs_reuse_their_slot_and_new_notes_use_confirmed_names(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let root = std::env::temp_dir().join(format!("inkstone-blank-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.new_blank(window, cx);
            assert!(w.tabs[0].path.as_os_str().is_empty());
            assert!(!w.tabs[0].save.persistence.is_dirty());
            w.focus_new(window, cx);
            w.name.update(cx, |s, cx| s.set_value("未命名", window, cx));
            w.submit_name(window, cx);
            assert_eq!(w.tabs.len(), 1);
            assert_eq!(w.tabs[0].path, PathBuf::from("未命名.md"));
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            w.new_blank(window, cx);
            assert_eq!(w.tabs.len(), 2);
            w.open_note("未命名.md".into(), window, cx);
            assert_eq!(w.tabs.len(), 2);
            assert_eq!(w.tabs[1].path, PathBuf::from("未命名.md"));
            assert!(std::rc::Rc::ptr_eq(&w.tabs[0].save, &w.tabs[1].save));
            w.focus_new(window, cx);
            w.name
                .update(cx, |s, cx| s.set_value("未命名 1", window, cx));
            w.submit_name(window, cx);
            assert_eq!(w.tabs[2].path, PathBuf::from("未命名 1.md"));
        })
        .unwrap();
    cx.run_until_parked();
    assert!(root.join("未命名.md").is_file());
    assert!(root.join("未命名 1.md").is_file());
    std::fs::remove_dir_all(root).unwrap();
}
#[gpui::test]
fn restores_split_orientation_document_and_independent_modes(cx: &mut TestAppContext) {
    use inkstone_core::preferences::{Preferences, ViewState};
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let root = std::env::temp_dir().join(format!("inkstone-split-session-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.md"), "# A\nbody").unwrap();
    std::fs::write(root.join("b.md"), "# B\nbody").unwrap();
    Preferences {
        open_paths: vec!["a.md".into(), "b.md".into()],
        active_path: Some("b.md".into()),
        main_path: Some("a.md".into()),
        split_view: Some(ViewState {
            path: "b.md".into(),
            reading: true,
            selection: 2..2,
            folded_lines: vec![0],
            ..Default::default()
        }),
        split_vertical: true,
        split_focused: true,
        views: vec![ViewState {
            path: "a.md".into(),
            live: false,
            selection: 1..1,
            folded_lines: vec![0],
            ..Default::default()
        }],
        ..Default::default()
    }
    .save(&root.join(".inkstone-workspace.json"))
    .unwrap();
    handle
        .update(cx, |w, window, cx| w.load_vault(root.clone(), window, cx))
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, cx| {
            assert!(
                w.views.vertical,
                "status={} prefs={:?}",
                w.notifications.text(),
                w.ui.prefs
            );
            assert!(w.views.secondary_focused);
            assert_eq!(w.tabs[w.main_tab().unwrap()].path, PathBuf::from("a.md"));
            assert!(!w.tabs[0].pane.read(cx).live);
            assert_eq!(
                w.tabs[0]
                    .pane
                    .read(cx)
                    .editor
                    .read(cx)
                    .folded_ranges()
                    .len(),
                1
            );
            let pane = w.current_pane().unwrap();
            assert!(pane.read(cx).reading);
            assert_eq!(pane.read(cx).editor.read(cx).selected_range(), 2..2);
            assert_eq!(pane.read(cx).editor.read(cx).folded_ranges().len(), 1);
            assert!(!w.tabs[1].pane.read(cx).reading);
            assert!(
                w.tabs[1]
                    .pane
                    .read(cx)
                    .editor
                    .read(cx)
                    .folded_ranges()
                    .is_empty()
            );
            w.snapshot_views(cx);
            assert_eq!(w.ui.prefs.views[0].folded_lines, vec![0]);
            assert_eq!(
                w.ui.prefs.split_view.as_ref().unwrap().folded_lines,
                vec![0]
            );
            w.watcher = None;
        })
        .unwrap();
    cx.run_until_parked();
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn dirty_tab_closes_after_save_and_stays_open_on_conflict(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let root = std::env::temp_dir().join(format!("inkstone-close-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let vault = Vault::open(&root, app_dir().join("recovery")).unwrap();
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(vault.clone());
            w.add_tab("draft.md".into(), None, true, window, cx);
            w.tabs[0]
                .pane
                .read(cx)
                .editor
                .clone()
                .update(cx, |s, cx| s.replace("不能丢失😀", window, cx));
            w.close_tab(window, cx);
            assert_eq!(w.tabs.len(), 1);
            assert!(w.tabs[0].save.persistence.is_saving());
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(root.join("draft.md")).unwrap(),
        "不能丢失😀"
    );
    handle
        .update(cx, |w, window, cx| {
            assert!(w.tabs.is_empty());
            w.add_tab(
                "draft.md".into(),
                Some("不能丢失😀".into()),
                false,
                window,
                cx,
            );
            w.tabs[0]
                .pane
                .read(cx)
                .editor
                .clone()
                .update(cx, |s, cx| s.replace("本地", window, cx));
            std::fs::write(root.join("draft.md"), "外部").unwrap();
            w.close_tab(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| {
            assert_eq!(w.tabs.len(), 1);
            assert!(w.tabs[0].save.persistence.has_conflict());
        })
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("draft.md")).unwrap(),
        "外部"
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[gpui::test]
fn split_composition_is_not_saved_and_external_changes_require_resolution(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let root = std::env::temp_dir().join(format!("inkstone-split-ime-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.md"), "原文").unwrap();
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            w.split_active(false, window, cx);
            w.current_pane()
                .unwrap()
                .read(cx)
                .editor
                .clone()
                .update(cx, |s, cx| {
                    s.set_selected_range(6..6, cx);
                    s.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx);
                });
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert_eq!(
                w.tabs[0].pane.read(cx).editor.read(cx).value().as_ref(),
                "原文"
            );
            assert!(!w.tabs[0].save.persistence.is_dirty());
            w.close_split(window, cx);
            assert!(w.views.split.is_some());
            std::fs::write(root.join("a.md"), "外部更新").unwrap();
            w.refresh(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert!(w.tabs[0].save.persistence.has_conflict());
            w.current_pane()
                .unwrap()
                .read(cx)
                .editor
                .clone()
                .update(cx, |s, cx| s.replace_text_in_range(None, "你", window, cx));
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert_eq!(
                w.tabs[0].pane.read(cx).editor.read(cx).value().as_ref(),
                "原文你"
            );
            w.save_all(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(root.join("a.md")).unwrap(),
        "外部更新"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn bulk_tab_closing_preserves_pins_anchor_and_conflicts(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            for name in ["a.md", "b.md", "c.md", "d.md"] {
                w.add_tab(name.into(), Some(String::new()), false, window, cx);
            }
            w.tabs[1].pinned = true;
            let a = w.tabs[0].id;
            let c = w.tabs[2].id;
            w.close_tab_group(Some(c), 1, window, cx);
            assert_eq!(w.tabs.len(), 3);
            assert_eq!(w.tabs[w.active.unwrap()].id, c);
            w.close_tab_group(Some(a), 0, window, cx);
            assert_eq!(w.tabs.len(), 2);
            assert_eq!(w.tabs[w.active.unwrap()].id, a);
            w.tabs[0].save.persistence.test_set_conflict(true);
            w.close_tab_group(None, 2, window, cx);
            assert_eq!(w.tabs.len(), 2);
            w.tabs[0].save.persistence.test_set_conflict(false);
            w.close_tab_group(None, 2, window, cx);
            assert_eq!(w.tabs.len(), 1);
            assert_eq!(w.tabs[0].path, PathBuf::from("b.md"));
            w.ui.close_pending.insert(w.tabs[0].id);
            w.finish_pending_closes(window, cx);
            assert!(w.ui.close_pending.is_empty());
            w.tabs[0].pinned = false;
            w.finish_pending_closes(window, cx);
            assert_eq!(w.tabs.len(), 1);
        })
        .unwrap();
}

#[gpui::test]
fn automatic_file_reveal_expands_parents_and_can_be_disabled(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            let mut index = Index::default();
            index.update("one/deep/a.md".into(), "A".into());
            index.update("two/b.md".into(), "B".into());
            w.index = Arc::new(index);
            w.sync_index_ui(cx);
            w.add_tab("one/deep/a.md".into(), Some("A".into()), false, window, cx);
            assert!(w.tree.read(cx).index_of(&"one/deep/a.md".into()).is_none());
            w.ui.prefs.auto_reveal_file = true;
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    for _ in 0..3 {
        visual.run_until_parked();
        visual.update(|w, cx| w.draw(cx).clear(cx));
    }
    handle
        .update(&mut visual, |w, window, cx| {
            assert_eq!(
                w.tree
                    .read(cx)
                    .selected_item()
                    .unwrap()
                    .id
                    .replace('\\', "/"),
                "one/deep/a.md"
            );
            w.ui.prefs.auto_reveal_file = false;
            w.add_tab("two/b.md".into(), Some("B".into()), false, window, cx);
        })
        .unwrap();
    for _ in 0..3 {
        visual.run_until_parked();
        visual.update(|w, cx| w.draw(cx).clear(cx));
    }
    handle
        .update(&mut visual, |w, window, cx| {
            assert_eq!(
                w.tree
                    .read(cx)
                    .selected_item()
                    .unwrap()
                    .id
                    .replace('\\', "/"),
                "one/deep/a.md"
            );
            w.ui.prefs.left_open = false;
            w.ui.left_mode = 1;
            w.ui.focus_mode = true;
            w.execute_command(74, window, cx);
            assert!(!w.ui.focus_mode);
            assert!(w.ui.prefs.left_open);
            assert_eq!(w.ui.left_mode, 0);
            assert_eq!(
                w.tree
                    .read(cx)
                    .selected_item()
                    .unwrap()
                    .id
                    .replace('\\', "/"),
                "two/b.md"
            );
            assert!(!w.ui.prefs.auto_reveal_file);
        })
        .unwrap();
}

#[gpui::test]
fn many_tabs_keep_header_bounded_and_reveal_active_tab(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            for i in 0..12 {
                w.add_tab(
                    format!("很长的标签名称-{i}.md").into(),
                    Some(String::new()),
                    false,
                    window,
                    cx,
                );
            }
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(900.), px(600.)));
    for _ in 0..3 {
        visual.run_until_parked();
        visual.update(|w, cx| w.draw(cx).clear(cx));
    }
    handle
        .update(&mut visual, |w, _, _| {
            let bounds = w.ui.tab_scroll.bounds();
            assert!(
                bounds.size.width > px(0.) && bounds.right() < px(800.),
                "{bounds:?}"
            );
            assert!(
                w.ui.tab_scroll.offset().x < px(0.),
                "tabs={}, selected={:?}, bounds={:?}, offset={:?}, last={:?}",
                w.tabs.len(),
                w.main_tab(),
                bounds,
                w.ui.tab_scroll.offset(),
                w.ui.tab_scroll.bounds_for_item(11)
            );
        })
        .unwrap();
    handle
        .update(&mut visual, |w, window, cx| w.focus_primary(0, window, cx))
        .unwrap();
    for _ in 0..3 {
        visual.run_until_parked();
        visual.update(|w, cx| w.draw(cx).clear(cx));
    }
    handle
        .update(&mut visual, |w, _, _| {
            assert!(
                w.ui.tab_scroll.offset().x >= px(-5.),
                "{:?}",
                w.ui.tab_scroll.offset()
            );
        })
        .unwrap();
}

#[gpui::test]
fn sidebars_follow_restored_widths_and_keep_them_after_window_resize(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1200.), px(820.)));
    visual.update(|window, cx| window.draw(cx).clear(cx));
    handle
        .update(&mut visual, |workspace, _, cx| {
            let root = std::env::temp_dir()
                .join(format!("inkstone-sidebar-layout-{}", std::process::id()));
            std::fs::create_dir_all(&root).unwrap();
            workspace.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            workspace.ui.prefs.left_open = true;
            workspace.ui.prefs.right_open = true;
            workspace.ui.prefs.left_width = 255.;
            workspace.ui.prefs.right_width = 345.;
            cx.notify();
        })
        .unwrap();
    for width in [1200., 1600., 1200.] {
        visual.simulate_resize(size(px(width), px(820.)));
        for _ in 0..3 {
            visual.run_until_parked();
            visual.update(|window, cx| window.draw(cx).clear(cx));
        }
        assert_eq!(
            visual
                .debug_bounds("workspace-left-panel")
                .unwrap()
                .size
                .width,
            px(255.)
        );
        assert_eq!(
            visual
                .debug_bounds("workspace-right-panel")
                .unwrap()
                .size
                .width,
            px(345.)
        );
    }
}

#[gpui::test]
fn sidebars_drag_to_hide_and_restore_width(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1200.), px(820.)));
    handle
        .update(&mut visual, |workspace, _, cx| {
            let root =
                std::env::temp_dir().join(format!("inkstone-sidebar-drag-{}", std::process::id()));
            std::fs::create_dir_all(&root).unwrap();
            workspace.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            workspace.ui.prefs.left_open = true;
            workspace.ui.prefs.right_open = true;
            workspace.ui.prefs.left_width = 280.;
            workspace.ui.prefs.right_width = 320.;
            cx.notify();
        })
        .unwrap();
    // Exercise each divider both with and without the opposite sidebar.
    for (right, opposite_open, collapse) in [
        (false, true, false),
        (false, true, true),
        (true, false, true),
        (true, true, false),
        (true, true, true),
        (false, false, true),
    ] {
        handle
            .update(&mut visual, |w, _, cx| {
                w.ui.prefs.left_open = !right || opposite_open;
                w.ui.prefs.right_open = right || opposite_open;
                w.ui.prefs.left_width = 280.;
                w.ui.prefs.right_width = 320.;
                cx.notify();
            })
            .unwrap();
        for _ in 0..3 {
            visual.run_until_parked();
            visual.update(|window, cx| window.draw(cx).clear(cx));
        }
        let bounds = visual
            .debug_bounds(if right {
                "workspace-right-panel"
            } else {
                "workspace-left-panel"
            })
            .unwrap();
        let boundary = if right { bounds.left() } else { bounds.right() };
        let target = if collapse {
            if right { px(1150.) } else { px(50.) }
        } else if right {
            px(940.)
        } else {
            px(260.)
        };
        visual.simulate_mouse_down(
            point(boundary, px(200.)),
            MouseButton::Left,
            Modifiers::default(),
        );
        visual.simulate_mouse_move(
            point(boundary + px(10.), px(200.)),
            Some(MouseButton::Left),
            Modifiers::default(),
        );
        visual.simulate_mouse_move(
            point(target, px(200.)),
            Some(MouseButton::Left),
            Modifiers::default(),
        );
        visual.simulate_mouse_up(
            point(target, px(200.)),
            MouseButton::Left,
            Modifiers::default(),
        );
        visual.run_until_parked();
        handle
            .update(&mut visual, |w, window, cx| {
                assert_eq!(
                    w.ui.prefs.left_open,
                    if right { opposite_open } else { !collapse }
                );
                assert_eq!(
                    w.ui.prefs.right_open,
                    if right { !collapse } else { opposite_open }
                );
                let width = if right {
                    w.ui.prefs.right_width
                } else {
                    w.ui.prefs.left_width
                };
                let expected = if collapse {
                    if right { 320. } else { 280. }
                } else {
                    260.
                };
                assert!((width - expected).abs() < 0.01, "{width} != {expected}");
                if collapse {
                    w.execute_command(if right { 13 } else { 12 }, window, cx);
                }
            })
            .unwrap();
        for _ in 0..3 {
            visual.run_until_parked();
            visual.update(|window, cx| window.draw(cx).clear(cx));
        }
        let width = f32::from(
            visual
                .debug_bounds(if right {
                    "workspace-right-panel"
                } else {
                    "workspace-left-panel"
                })
                .unwrap()
                .size
                .width,
        );
        let expected = if collapse {
            if right { 320. } else { 280. }
        } else {
            260.
        };
        assert!((width - expected).abs() < 0.01, "{width} != {expected}");
    }
}

#[gpui::test]
fn completion_cache_reuses_body_edits_and_invalidates_target_changes(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, _, _| {
            let from = std::path::Path::new("source.md");
            let mut index = Index::default();
            index.update("target.md".into(), "# Heading\n\nbody ^block\n".into());
            w.index = Arc::new(index);
            let before = w.cached_link_paths(from);
            Arc::make_mut(&mut w.index).update(
                "target.md".into(),
                "extra body\n\n# Heading\n\nchanged ^block\n".into(),
            );
            assert!(Arc::ptr_eq(&before, &w.cached_link_paths(from)));
            let mut previous = before;
            for text in [
                "# Renamed\n\nbody ^block\n",
                "# Renamed\n\nbody ^new-block\n",
                "---\naliases: [别名]\n---\n# Renamed\n\nbody ^new-block\n",
            ] {
                Arc::make_mut(&mut w.index).update("target.md".into(), text.into());
                let next = w.cached_link_paths(from);
                assert!(!Arc::ptr_eq(&previous, &next));
                assert_eq!(*next, *w.link_paths_for(from));
                previous = next;
            }
            Arc::make_mut(&mut w.index).files.push("image.png".into());
            let assets = w.cached_link_paths(from);
            assert!(!Arc::ptr_eq(&previous, &assets));
            assert!(assets.iter().any(|entry| entry.label == "image.png"));
            w.ui.prefs.use_markdown_links = !w.ui.prefs.use_markdown_links;
            let markdown = w.cached_link_paths(from);
            assert!(!Arc::ptr_eq(&assets, &markdown));
            w.index = Arc::new(
                w.index
                    .relocate(std::path::Path::new("target.md"), None, false),
            );
            assert_eq!(*w.cached_link_paths(from), *w.link_paths_for(from));
        })
        .unwrap();
}

#[gpui::test]
fn completion_link_preferences_keep_full_labels_and_resolve(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, _, _| {
            let mut index = Index::default();
            for name in [
                "a/same.md",
                "same.md",
                "a/sub/中文.2026.md",
                "other/unique.md",
            ]
            .into_iter()
            .chain(cfg!(unix).then_some(r"a/sub/literal\name.md"))
            .chain(cfg!(unix).then_some(r"a/sub/literal\[name].md"))
            {
                index.update(name.into(), String::new());
            }
            w.index = Arc::new(index);
            let from = std::path::Path::new("a/source.md");
            use inkstone_core::locations::LinkFormat;
            for format in [
                LinkFormat::Shortest,
                LinkFormat::Relative,
                LinkFormat::Absolute,
            ] {
                for markdown in [false, true] {
                    w.ui.prefs.link_format = format;
                    w.ui.prefs.use_markdown_links = markdown;
                    let entries = w.link_paths_for(from);
                    for (path, entry) in w.index.notes.keys().zip(entries.iter()) {
                        assert_eq!(
                            entry.label,
                            path.with_extension("")
                                .to_string_lossy()
                                .replace(std::path::MAIN_SEPARATOR, "/")
                        );
                        assert_eq!(
                            entry.markdown,
                            markdown || path.to_string_lossy().contains('\\')
                        );
                        let resolved = if entry.markdown {
                            w.index.resolve_markdown(from, &entry.target).0
                        } else {
                            w.index.resolve(from, &entry.target)
                        };
                        assert_eq!(
                            resolved,
                            inkstone_core::index::Resolution::Found(path.clone()),
                            "{format:?}: {}",
                            entry.target
                        );
                    }
                }
            }
            Arc::make_mut(&mut w.index).files = [
                "media/photo.png",
                "media/record.mp3",
                "media/中文#1.pdf",
                "data/private.bin",
            ]
            .into_iter()
            .map(PathBuf::from)
            .collect();
            w.ui.prefs.link_format = LinkFormat::Shortest;
            w.ui.prefs.use_markdown_links = false;
            let entries = w.link_paths_for(from);
            let photo = entries
                .iter()
                .find(|e| e.label == "media/photo.png")
                .unwrap();
            assert_eq!(photo.target, "photo.png");
            assert!(!photo.markdown);
            assert!(entries.iter().any(|e| e.label == "media/record.mp3"));
            assert!(
                entries
                    .iter()
                    .find(|e| e.label == "media/中文#1.pdf")
                    .unwrap()
                    .markdown
            );
            assert!(!entries.iter().any(|e| e.label.ends_with("private.bin")));
            Arc::make_mut(&mut w.index).update(
                "other/unique.md".into(),
                "---\naliases: [项目别名, 项目别名, a|b, '<name>']\n---\n".into(),
            );
            let entries = w.link_paths_for(from);
            assert_eq!(
                entries
                    .iter()
                    .filter(|e| e.alias.as_deref() == Some("项目别名"))
                    .count(),
                1
            );
            let alias = entries
                .iter()
                .find(|e| e.alias.as_deref() == Some("项目别名"))
                .unwrap();
            assert_eq!(alias.target, "unique");
            let unsafe_alias = entries
                .iter()
                .find(|e| e.alias.as_deref() == Some("a|b"))
                .unwrap();
            assert!(unsafe_alias.markdown);
            assert_eq!(unsafe_alias.target, "unique.md");
            let angle_alias = entries
                .iter()
                .find(|e| e.alias.as_deref() == Some("<name>"))
                .unwrap();
            assert!(angle_alias.markdown);
            assert_eq!(angle_alias.target, "unique.md");
        })
        .unwrap();
}

#[gpui::test]
fn insert_footnote_command_preserves_text_and_undo_selection(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.add_tab(
                "footnote.md".into(),
                Some("中文😀".into()),
                false,
                window,
                cx,
            );
            let editor = w.current_pane().unwrap().read(cx).editor.clone();
            editor.update(cx, |s, cx| s.set_selected_range(3..10, cx));
            w.execute_command(72, window, cx);
            assert_eq!(editor.read(cx).value().as_ref(), "中[^1]文😀\n\n[^1]: \n");
            assert_eq!(editor.read(cx).selected_range(), 7..7);
            editor.update(cx, |s, cx| s.undo(&gpui_component::input::Undo, window, cx));
            assert_eq!(editor.read(cx).value().as_ref(), "中文😀");
            assert_eq!(editor.read(cx).selected_range(), 3..10);
        })
        .unwrap();
}

#[gpui::test]
fn table_commands_insert_align_remove_and_undo(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.execute_command(61, window, cx);
            assert!(w.tabs.is_empty());
            w.add_tab("table.md".into(), Some(String::new()), false, window, cx);
            let editor = w.current_pane().unwrap().read(cx).editor.clone();
            w.execute_command(60, window, cx);
            assert!(editor.read(cx).value().contains("| --- | --- |"));
            w.execute_command(63, window, cx);
            assert!(editor.read(cx).value().contains("| --- | --- | --- |"));
            w.execute_command(66, window, cx);
            let aligned = editor.read(cx).value();
            assert!(aligned.contains("| --- | :---: | --- |"));
            w.execute_command(64, window, cx);
            assert!(editor.read(cx).value().contains("| --- | --- |"));
            editor.update(cx, |s, cx| s.undo(&gpui_component::input::Undo, window, cx));
            assert_eq!(editor.read(cx).value(), aligned);
        })
        .unwrap();
}

#[gpui::test]
fn preferences_formatting_and_pinned_tabs_work(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |workspace, window, cx| {
            workspace.add_tab("中文.md".into(), Some("中文😀".into()), false, window, cx);
            let editor = workspace.tabs[0].pane.read(cx).editor.clone();
            editor.update(cx, |s, cx| s.set_selected_range(0.."中文😀".len(), cx));
            workspace.execute_command(24, window, cx);
            assert_eq!(editor.read(cx).value().as_ref(), "**中文😀**");
            workspace.execute_command(24, window, cx);
            assert_eq!(editor.read(cx).value().as_ref(), "中文😀");
            assert_eq!(editor.read(cx).selected_range(), 0.."中文😀".len());
            editor.update(cx, |s, cx| s.undo(&gpui_component::input::Undo, window, cx));
            assert_eq!(editor.read(cx).value().as_ref(), "**中文😀**");
            assert_eq!(editor.read(cx).selected_range(), 2..2 + "中文😀".len());
            workspace.execute_command(46, window, cx);
            assert_eq!(editor.read(cx).value().as_ref(), "**==中文😀==**");
            workspace.execute_command(46, window, cx);
            assert_eq!(editor.read(cx).value().as_ref(), "**中文😀**");
            workspace.execute_command(53, window, cx);
            assert_eq!(editor.read(cx).value().as_ref(), "# **中文😀**");
            workspace.execute_command(52, window, cx);
            assert_eq!(editor.read(cx).value().as_ref(), "**中文😀**");
            workspace.execute_command(48, window, cx);
            assert_eq!(editor.read(cx).value().as_ref(), "> **中文😀**");
            workspace.execute_command(48, window, cx);
            workspace.execute_command(51, window, cx);
            assert_eq!(editor.read(cx).value().as_ref(), "```\n**中文😀**\n```");
            editor.update(cx, |s, cx| s.undo(&gpui_component::input::Undo, window, cx));
            assert_eq!(editor.read(cx).value().as_ref(), "**中文😀**");
            assert_eq!(editor.read(cx).selected_range(), 2..2 + "中文😀".len());
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |workspace, window, cx| {
            assert!(workspace.tabs[0].save.persistence.is_dirty());
            workspace.tabs[0].save.persistence.test_set_baseline(Some(
                workspace.tabs[0]
                    .pane
                    .read(cx)
                    .editor
                    .read(cx)
                    .value()
                    .to_string(),
            ));
            workspace.tabs[0].save.persistence.test_set_dirty(false);
            workspace.execute_command(27, window, cx);
            workspace.close_tab(window, cx);
            assert_eq!(workspace.tabs.len(), 1);
            assert!(!workspace.tabs[0].pinned);
            workspace.close_tab(window, cx);
            assert!(workspace.tabs.is_empty());
            assert_eq!(workspace.ui.closed, vec![PathBuf::from("中文.md")]);
        })
        .unwrap();
}

#[gpui::test]
fn bad_note_does_not_block_vault_loading_or_external_refresh(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-partial-index-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("good.md"), "original").unwrap();
    std::fs::write(root.join("stable.md"), "unchanged").unwrap();
    std::fs::write(root.join("z-bad.md"), [0xff]).unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| w.load_vault(root.clone(), window, cx))
        .unwrap();
    cx.run_until_parked();
    let stable = handle
        .update(cx, |w, _, _| {
            w.index.notes[std::path::Path::new("stable.md")].clone()
        })
        .unwrap();
    handle
        .update(cx, |w, window, cx| {
            assert!(w.vault.is_some());
            w.watcher = None;
            w.watch_events = None;
            assert!(
                w.index
                    .errors
                    .contains_key(std::path::Path::new("z-bad.md"))
            );
            assert!(w.tree_files.contains(&PathBuf::from("z-bad.md")));
            assert_eq!(w.tabs[0].path, PathBuf::from("good.md"));
            std::fs::write(root.join("good.md"), "external update").unwrap();
            w.rescan = true;
            w.refresh(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert_eq!(
                w.tabs[0].save.persistence.baseline().as_deref(),
                Some("external update")
            );
            assert_eq!(w.index.errors.len(), 1);
            assert!(Arc::ptr_eq(
                &stable,
                &w.index.notes[std::path::Path::new("stable.md")]
            ));
            std::fs::write(root.join("z-bad.md"), "repaired").unwrap();
            w.changed_paths.insert("z-bad.md".into());
            w.refresh(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| {
            assert!(w.index.errors.is_empty());
            assert_eq!(
                w.index.notes[std::path::Path::new("z-bad.md")].text,
                "repaired"
            );
        })
        .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn folder_creation_refresh_preserves_notes_and_discovers_imported_files() {
    let root = std::env::temp_dir().join(format!(
        "inkstone-folder-index-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("old.md"), "# Original").unwrap();
    let vault = Vault::open(&root, app_dir().join("recovery")).unwrap();
    let index = Arc::new(Index::build(&vault).unwrap());
    // Any unnecessary read of an existing note now fails UTF-8 decoding.
    std::fs::write(root.join("old.md"), [0xff]).unwrap();
    std::fs::write(root.join(".inkstone-workspace.pending"), "settings").unwrap();
    vault
        .create_folder(std::path::Path::new("parent/empty.md"))
        .unwrap();
    let (same, folders) =
        refresh_created_index(&vault, index.clone(), ["parent/empty.md".into()].into()).unwrap();
    assert!(Arc::ptr_eq(&same, &index));
    assert!(folders.contains(&PathBuf::from("parent/empty.md")));

    std::fs::write(root.join("parent/new.md"), "# Imported\n[[old]]").unwrap();
    std::fs::write(root.join("parent/image.png"), []).unwrap();
    let (imported, _) = refresh_created_index(&vault, same, Default::default()).unwrap();
    assert_eq!(
        imported.notes[std::path::Path::new("old.md")].text,
        "# Original"
    );
    assert_eq!(
        imported.notes[std::path::Path::new("parent/new.md")].text,
        "# Imported\n[[old]]"
    );
    assert!(imported.files.contains(&PathBuf::from("parent/image.png")));

    std::fs::write(root.join("old.md"), "# Changed").unwrap();
    std::fs::remove_file(root.join("parent/new.md")).unwrap();
    let (updated, _) = refresh_created_index(&vault, imported, ["old.md".into()].into()).unwrap();
    assert_eq!(
        updated.notes[std::path::Path::new("old.md")].text,
        "# Changed"
    );
    assert!(
        !updated
            .notes
            .contains_key(std::path::Path::new("parent/new.md"))
    );
    assert!(updated.filenames("new").is_empty());
    assert!(updated.backlinks(std::path::Path::new("old.md")).is_empty());
    assert!(matches!(
        updated.resolve(std::path::Path::new("old.md"), "parent/new"),
        Resolution::Missing(_)
    ));
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn folder_creation_updates_tree_before_tick_and_reuses_index(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!(
        "inkstone-folder-ui-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("old.md"), "# Original").unwrap();
    std::fs::write(root.join(".inkstone-workspace.json"), "{}").unwrap();
    let vault = Vault::open(&root, app_dir().join("recovery")).unwrap();
    let index = Arc::new(Index::build(&vault).unwrap());
    let (sender, receiver) = std::sync::mpsc::channel();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(vault.clone());
            w.index = index.clone();
            w.files = index.note_paths();
            w.sync_index_ui(cx);
            w.watch_events = Some(receiver);
            w.ui.name_mode = Some(ui::NameMode::Folder);
            w.name.update(cx, |input, cx| {
                input.set_value("parent/empty.md", window, cx)
            });
            w.submit_name(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, cx| {
            assert_eq!(w.notifications.text(), "文件夹已创建");
            assert_eq!(w.file_writes.pending(), 0);
            assert!(Arc::ptr_eq(&index, &w.index));
            assert!(!w.refreshing);
            let tree = w.tree.read(cx);
            assert!(
                tree.entry(tree.index_of(&SharedString::from("parent")).unwrap())
                    .unwrap()
                    .is_folder()
            );
            assert!(w.ui.folders.contains(&PathBuf::from("parent/empty.md")));
        })
        .unwrap();
    std::fs::write(root.join("old.md"), [0xff]).unwrap();
    for kind in [
        notify::event::CreateKind::Any,
        notify::event::CreateKind::Folder,
    ] {
        sender
            .send(Ok(notify::Event::new(notify::EventKind::Create(kind))
                .add_path(vault.root.join("parent"))
                .add_path(vault.root.join("parent/empty.md"))))
            .unwrap();
        handle
            .update(cx, |w, window, cx| w.tick(window, cx))
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, _, _| {
                assert!(Arc::ptr_eq(&index, &w.index));
                assert!(!w.refreshing);
                assert!(!w.refresh_requested);
                assert_eq!(w.notifications.text(), "文件夹已创建");
            })
            .unwrap();
    }
    handle
        .update(cx, |w, window, cx| {
            w.ui.name_mode = Some(ui::NameMode::Folder);
            w.submit_name(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert_ne!(w.notifications.text(), "文件夹已创建");
            assert_eq!(w.ui.folders.len(), 2);
            assert_eq!(w.file_writes.pending(), 0);
            w.tick(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| assert!(Arc::ptr_eq(&index, &w.index)))
        .unwrap();

    // Directory rename/remove used to force a full reread. Reconcile from the listing instead.
    std::fs::write(root.join("old.md"), "# Original").unwrap();
    for kind in [
        notify::EventKind::Modify(notify::event::ModifyKind::Name(
            notify::event::RenameMode::Any,
        )),
        notify::EventKind::Remove(notify::event::RemoveKind::Folder),
    ] {
        sender
            .send(Ok(
                notify::Event::new(kind).add_path(vault.root.join("parent"))
            ))
            .unwrap();
        handle
            .update(cx, |w, window, cx| w.tick(window, cx))
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, _, _| {
                assert!(Arc::ptr_eq(&index, &w.index));
                assert!(!w.refreshing);
                assert_eq!(
                    w.index.notes[std::path::Path::new("old.md")].text,
                    "# Original"
                );
            })
            .unwrap();
    }

    // A note edit batched with directory creation must still be indexed.
    std::fs::write(root.join("old.md"), "# Changed").unwrap();
    std::fs::create_dir(root.join("external")).unwrap();
    sender
        .send(Ok(notify::Event::new(notify::EventKind::Create(
            notify::event::CreateKind::Any,
        ))
        .add_path(vault.root.join("external"))))
        .unwrap();
    sender
        .send(Ok(notify::Event::new(notify::EventKind::Modify(
            notify::event::ModifyKind::Any,
        ))
        .add_path(vault.root.join("old.md"))))
        .unwrap();
    handle
        .update(cx, |w, window, cx| w.tick(window, cx))
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| {
            assert_eq!(
                w.index.notes[std::path::Path::new("old.md")].text,
                "# Changed"
            );
            assert!(w.ui.folders.contains(&PathBuf::from("external")));
        })
        .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn session_restores_open_tabs_active_note_and_empty_folders(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-session-test-{}", std::process::id()));
    std::fs::create_dir_all(root.join("空文件夹")).unwrap();
    std::fs::write(root.join("a.md"), "# A").unwrap();
    std::fs::write(root.join("b.md"), "# B").unwrap();
    let prefs = inkstone_core::preferences::Preferences {
        open_paths: vec!["b.md".into(), "a.md".into()],
        active_path: Some("b.md".into()),
        light: true,
        font_size: 20.,
        left_panel: 1,
        right_panel: 2, // Legacy outgoing links restore to the combined links panel.
        search_query: "content:work".into(),
        ..Default::default()
    };
    prefs.save(&root.join(".inkstone-workspace.json")).unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| w.load_vault(root.clone(), window, cx))
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, cx| {
            assert_eq!(w.tabs.len(), 2);
            assert_eq!(w.tabs[w.active.unwrap()].path, PathBuf::from("b.md"));
            assert_eq!(w.tabs[0].pane.read(cx).font_size, 20.);
            assert!(w.ui.prefs.light);
            assert_eq!(w.ui.left_mode, 1);
            assert_eq!(w.ui.right_mode, 1);
            assert!(w.fulltext);
            assert_eq!(w.search.read(cx).value().as_ref(), "content:work");
            let tree = w.tree.read(cx);
            let id: SharedString = "空文件夹".into();
            assert!(tree.entry(tree.index_of(&id).unwrap()).unwrap().is_folder());
            w.watcher = None;
            w.ui.left_mode = 2;
            w.ui.right_mode = 4;
            w.persist_workspace(cx);
        })
        .unwrap();
    cx.run_until_parked();
    let saved =
        inkstone_core::preferences::Preferences::load(&root.join(".inkstone-workspace.json"));
    assert_eq!(saved.left_panel, 2);
    assert_eq!(saved.right_panel, 4);
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn opening_existing_document_replaces_current_view_and_focuses_it(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |workspace, window, cx| {
            workspace.add_tab("a.md".into(), Some("A".into()), false, window, cx);
            workspace.add_tab("b.md".into(), Some("B".into()), false, window, cx);
            assert!(
                workspace.tabs[1]
                    .pane
                    .read(cx)
                    .editor
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
            workspace.open_note("a.md".into(), window, cx);
            assert_eq!(workspace.tabs.len(), 2);
            assert_eq!(workspace.active, Some(1));
            assert_eq!(workspace.tabs[1].path, PathBuf::from("a.md"));
            assert!(
                workspace.tabs[1]
                    .pane
                    .read(cx)
                    .editor
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
        })
        .unwrap();
}

#[gpui::test]
fn ten_thousand_backlinks_leave_the_editor_visible(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let source = "中文正文 😀 e\u{301}\n".repeat(400);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |workspace, window, cx| {
            workspace.add_tab("目标.md".into(), Some(source.clone()), false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let editor = handle
        .update(cx, |workspace, _, cx| {
            workspace.tabs[0].pane.read(cx).editor.clone()
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1200.), px(820.)));
    visual.run_until_parked();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual.simulate_platform_keystrokes("ctrl-end shift-left");
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let before = editor.read_with(&visual, |state, _| (state.selected_range(), state.cursor()));
    handle
        .update(&mut visual, |workspace, _, cx| {
            workspace.backlinks = (0..10000)
                .map(|i| PathBuf::from(format!("{i:05}.md")))
                .collect();
            cx.notify();
        })
        .unwrap();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
    });
    editor.read_with(&visual, |state, _| {
        assert!(state.input_bounds().size.height > px(200.));
        assert_eq!(state.value().as_ref(), source);
        assert_eq!((state.selected_range(), state.cursor()), before);
        let (mut caret, _) = state.cursor_layout().unwrap();
        caret.origin += state.scroll_offset();
        assert!(state.input_bounds().intersects(&caret));
    });
    handle
        .update(&mut visual, |workspace, _, _| {
            assert_eq!(workspace.backlinks.len(), 10000)
        })
        .unwrap();
}

#[gpui::test]
fn missing_link_creation_backlinks_and_search(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("inkstone-links-test-{stamp}"));
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("来源.md"), "# 来源\n\n线索 [[目标]]").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |workspace, window, cx| {
            workspace.load_vault(root.clone(), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |workspace, window, cx| {
            workspace.follow_link("来源.md".into(), "目标".into(), false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(root.join("目标.md").exists());
    handle
        .update(cx, |workspace, window, cx| workspace.refresh(window, cx))
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |workspace, window, cx| {
            assert_eq!(workspace.backlinks, vec![PathBuf::from("来源.md")]);
            workspace.fulltext = true;
            workspace.search.update(cx, |state, cx| {
                state.replace_text_in_range(None, "线索", window, cx)
            });
        })
        .unwrap();
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(150));
    cx.run_until_parked();
    handle
        .update(cx, |workspace, _, _| {
            assert_eq!(workspace.search_results.len(), 1);
            assert_eq!(workspace.search_results[0].path, PathBuf::from("来源.md"));
        })
        .unwrap();
    handle
        .update(cx, |workspace, _, cx| {
            let pane = workspace.tabs[workspace.active.unwrap()].pane.clone();
            pane.update(cx, |_, cx| {
                cx.emit(EditorEvent::FollowMarkdownLink("不会创建.md".into()))
            });
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!root.join("不会创建.md").exists());
    handle
        .update(cx, |workspace, _, cx| {
            assert!(workspace.notifications.text().contains("目标不存在"));
            let pane = workspace.tabs[workspace.active.unwrap()].pane.clone();
            pane.update(cx, |_, cx| {
                cx.emit(EditorEvent::FollowMarkdownLink(
                    "%E6%9D%A5%E6%BA%90.md".into(),
                ))
            });
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |workspace, _, _| {
            assert_eq!(
                workspace.tabs[workspace.active.unwrap()].path,
                PathBuf::from("来源.md")
            );
            workspace.watcher = None;
        })
        .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn recovery_panel_refreshes_drafts_created_after_opening_vault(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("inkstone-recovery-refresh-{stamp}"));
    std::fs::create_dir(&root).unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| w.load_vault(root.clone(), window, cx))
        .unwrap();
    cx.run_until_parked();
    let journal = handle
        .update(cx, |w, window, cx| {
            assert!(w.recoveries.is_empty());
            let journal = w
                .vault
                .as_ref()
                .unwrap()
                .journal(std::path::Path::new("草稿.md"), None, "会话中新建的草稿")
                .unwrap();
            w.execute_command(16, window, cx);
            journal
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert!(w.ui.trash_open);
            assert_eq!(w.recoveries.len(), 1);
            assert_eq!(
                w.vault
                    .as_ref()
                    .unwrap()
                    .read_draft(&w.recoveries[0])
                    .unwrap()
                    .record
                    .draft,
                "会话中新建的草稿"
            );
            std::fs::rename(&journal, journal.with_extension("saved")).unwrap();
            w.execute_command(16, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| {
            assert!(w.recoveries.is_empty());
            w.watcher = None;
        })
        .unwrap();
    std::fs::remove_file(journal.with_extension("saved")).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn recovery_opens_exact_draft_as_new_note_without_overwriting_original(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("inkstone-recovery-ui-{stamp}"));
    std::fs::create_dir(&root).unwrap();
    let original = "# 原件\r\n磁盘版本 😀\r\n";
    let draft = "# 原件\r\n本地草稿 👩‍💻 e\u{301} **保留格式**\r\n";
    std::fs::write(root.join("原件.md"), original).unwrap();
    let vault = Vault::open(root.clone(), app_dir().join("recovery")).unwrap();
    let journal = vault
        .journal(std::path::Path::new("原件.md"), Some(original), draft)
        .unwrap();
    drop(vault);

    // A fresh workspace reads the durable journal, as it would after restart.
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |workspace, window, cx| {
            workspace.load_vault(root.clone(), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |workspace, window, cx| {
            assert_eq!(workspace.recoveries.len(), 1);
            workspace.review_draft(0, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |workspace, window, cx| {
            workspace.finish_draft_review(false, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    let restored = handle
        .update(cx, |workspace, _, cx| {
            let tab = &workspace.tabs[workspace.active.unwrap()];
            assert_ne!(tab.path, std::path::Path::new("原件.md"));
            assert!(
                !tab.save.persistence.is_dirty()
                    && !tab.save.persistence.is_saving()
                    && tab.save.persistence.error().is_none()
            );
            assert_eq!(tab.pane.read(cx).editor.read(cx).value().as_ref(), draft);
            let path = root.join(&tab.path);
            workspace.watcher = None;
            path
        })
        .unwrap();
    assert_eq!(std::fs::read_to_string(restored).unwrap(), draft);
    assert_eq!(
        std::fs::read_to_string(root.join("原件.md")).unwrap(),
        original
    );
    assert!(
        !journal.exists(),
        "successful recovery retires only the selected draft"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn gpui_create_edit_save_reopen_and_external_conflict(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("inkstone-ui-vault-{stamp}"));
    std::fs::create_dir(&root).unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |workspace, window, cx| {
            workspace.load_vault(root.clone(), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |workspace, window, cx| {
            assert!(workspace.vault.is_some());
            workspace
                .name
                .update(cx, |state, cx| state.set_value("测试.md", window, cx));
            workspace.create_note(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(root.join("测试.md")).unwrap(), "");
    handle
        .update(cx, |workspace, window, cx| {
            let editor = workspace.tabs[0].pane.read(cx).editor.clone();
            editor.update(cx, |state, cx| {
                state.replace_text_in_range(None, "# 中文😀\r\n**原文**\r\n", window, cx)
            });
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |workspace, window, cx| {
            assert!(workspace.tabs[0].save.persistence.is_dirty());
            workspace.save_all(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    let persisted = std::fs::read_to_string(root.join("测试.md")).unwrap();
    assert_eq!(persisted, "# 中文😀\r\n**原文**\r\n");
    handle
        .update(cx, |workspace, window, cx| {
            assert!(!workspace.tabs[0].save.persistence.is_dirty());
            workspace.tabs.clear();
            workspace.active = None;
            workspace.open_note(PathBuf::from("测试.md"), window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |workspace, window, cx| {
            let editor = workspace.tabs[0].pane.read(cx).editor.clone();
            assert_eq!(editor.read(cx).value().as_ref(), persisted);
            editor.update(cx, |state, cx| {
                state.replace_text_in_range(None, "本地修改", window, cx)
            });
        })
        .unwrap();
    cx.run_until_parked();
    std::fs::write(root.join("测试.md"), "外部修改").unwrap();
    handle
        .update(cx, |workspace, window, cx| workspace.save_all(window, cx))
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |workspace, _, cx| {
            assert!(workspace.tabs[0].save.persistence.has_conflict());
            assert!(workspace.tabs[0].save.persistence.is_dirty());
            assert!(
                workspace.tabs[0]
                    .pane
                    .read(cx)
                    .editor
                    .read(cx)
                    .value()
                    .contains("本地修改")
            );
            assert!(workspace.notifications.text().contains("外部版本"));
            workspace.watcher = None;
        })
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("测试.md")).unwrap(),
        "外部修改"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn settings_minimum_window_scale_matrix_keeps_content_inside_viewport(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| {
            w.ui.settings = true;
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(800.), px(500.)));
    for (scale, rem) in [
        (1., 16.),
        (1.5, 16.),
        (2., 16.),
        (1., 24.),
        (1.5, 24.),
        (2., 24.),
    ] {
        visual.simulate_scale_factor_change(scale);
        visual.update(|window, _| window.set_rem_size(px(rem)));
        for tab in [0, 1, 2, 5, 6, 7, 8] {
            handle
                .update(&mut visual, |w, _, _| {
                    w.ui.settings_tab = tab;
                    w.ui.settings_scroll.set_offset(Point::default());
                })
                .unwrap();
            visual.update(|window, cx| window.draw(cx).clear(cx));
            handle
                .update(&mut visual, |w, _, _| {
                    let scroll = &w.ui.settings_scroll;
                    let bounds = scroll.bounds();
                    assert!(
                        bounds.left() >= px(0.) && bounds.right() <= px(800.),
                        "scale={scale} tab={tab} {bounds:?}"
                    );
                    assert!(
                        bounds.top() >= px(0.)
                            && bounds.bottom() <= px(500.)
                            && bounds.size.height > px(0.),
                        "scale={scale} tab={tab} {bounds:?}"
                    );
                    // The overlay scrollbar contributes full width to GPUI's
                    // padded scroll extent; check actual children, not that extent.
                    for i in 0..scroll.children_count() {
                        let child = scroll.bounds_for_item(i).unwrap();
                        assert!(
                            child.left() >= bounds.left() - px(1.)
                                && child.right() <= bounds.right() + px(1.),
                            "clipped child scale={scale} tab={tab}: {child:?} in {bounds:?}"
                        );
                    }
                    scroll.scroll_to_bottom();
                })
                .unwrap();
            visual.update(|window, cx| window.draw(cx).clear(cx));
            handle
                .update(&mut visual, |w, _, _| {
                    let scroll = &w.ui.settings_scroll;
                    let last = scroll.bounds_for_item(scroll.children_count() - 1).unwrap();
                    assert!(
                        last.bottom() + scroll.offset().y <= scroll.bounds().bottom() + px(1.),
                        "unreachable bottom scale={scale} tab={tab}"
                    );
                })
                .unwrap();
            if tab == 8 {
                let control = visual
                    .debug_bounds("webdav-auto-control")
                    .expect("auto sync control must be rendered");
                let bounds = handle
                    .update(&mut visual, |w, _, _| w.ui.settings_scroll.bounds())
                    .unwrap();
                assert!(control.left() >= bounds.left() && control.right() <= bounds.right());
                assert!(control.size.width > px(0.) && control.size.height > px(0.));
                handle
                    .update(&mut visual, |w, _, _| {
                        let scroll = &w.ui.settings_scroll;
                        scroll.set_offset(point(
                            px(0.),
                            scroll.offset().y + bounds.center().y - control.center().y,
                        ));
                    })
                    .unwrap();
                visual.update(|window, cx| window.draw(cx).clear(cx));
                let visible = visual.debug_bounds("webdav-auto-control").unwrap();
                assert!(
                    visible.top() >= bounds.top() && visible.bottom() <= bounds.bottom(),
                    "auto sync cannot be scrolled into view: {visible:?} in {bounds:?}"
                );
            }
        }
    }
}

#[gpui::test]
fn settings_rows_reveal_keyboard_focus_in_both_directions(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(800.), px(500.)));
    for rem in [16., 24.] {
        visual.update(|window, _| window.set_rem_size(px(rem)));
        for (tab, minimum_controls) in [(0, 14), (5, 5), (6, 1), (2, 7)] {
            handle
                .update(&mut visual, |w, window, cx| {
                    w.ui.settings = true;
                    w.ui.settings_tab = tab;
                    if tab == 2 {
                        w.ui.prefs.locations.notes = inkstone_core::locations::Location::Folder;
                        w.ui.prefs.locations.attachments =
                            inkstone_core::locations::Location::Subfolder;
                        w.ui.prefs.locations.note_folder = "收件箱".into();
                        w.ui.prefs.locations.attachment_folder = "附件".into();
                        w.prepare_file_settings(window, cx);
                    }
                    w.ui.settings_scroll.set_offset(Point::default());
                    window.focus(&w.ui.modal_focus, cx);
                })
                .unwrap();
            visual.update(|window, cx| window.draw(cx).clear(cx));
            for key in ["tab", "shift-tab"] {
                let mut controls = Vec::new();
                for _ in 0..40 {
                    let keystroke = Keystroke::parse(key).unwrap();
                    visual.simulate_event(KeyDownEvent {
                        keystroke: keystroke.clone(),
                        is_held: false,
                        prefer_character_input: false,
                    });
                    visual.simulate_event(KeyUpEvent { keystroke });
                    for _ in 0..2 {
                        visual.update(|window, cx| window.draw(cx).clear(cx));
                    }
                    if let Some(target) = visual.debug_bounds("focus-revealed-control") {
                        handle
                            .update(&mut visual, |w, window, cx| {
                                let viewport = w.ui.settings_scroll.bounds();
                                assert!(
                                    target.top() >= viewport.top()
                                        && target.bottom() <= viewport.bottom(),
                                    "tab={tab} rem={rem} {key}: {target:?} outside {viewport:?}"
                                );
                                let focus = window.focused(cx).unwrap();
                                if !controls.contains(&focus) {
                                    controls.push(focus);
                                }
                            })
                            .unwrap();
                    }
                }
                assert!(
                    controls.len() >= minimum_controls,
                    "tab={tab} rem={rem} {key}: only {} controls reached",
                    controls.len()
                );
            }
        }
    }
}

#[gpui::test]
fn settings_sliders_accept_keyboard_changes_and_keep_focus(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            w.add_tab("keyboard.md".into(), Some("原文".into()), false, window, cx)
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(800.), px(500.)));
    for (tab, selector, minimum, maximum) in [
        (0, "tab-width-slider", 2., 8.),
        (5, "font-size-slider", 10., 30.),
    ] {
        handle
            .update(&mut visual, |w, window, cx| {
                w.ui.settings = true;
                w.ui.settings_tab = tab;
                window.focus(&w.ui.modal_focus, cx);
            })
            .unwrap();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let mut found = false;
        for _ in 0..35 {
            let keystroke = Keystroke::parse("tab").unwrap();
            visual.simulate_event(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            });
            visual.simulate_event(KeyUpEvent { keystroke });
            for _ in 0..2 {
                visual.update(|window, cx| window.draw(cx).clear(cx));
            }
            if let Some(target) = visual.debug_bounds(selector)
                && visual.debug_bounds("focus-revealed-control") == Some(target)
            {
                found = true;
                break;
            }
        }
        assert!(found, "{selector} must be reachable by Tab");
        let focus = visual.update(|window, cx| window.focused(cx).unwrap());
        for (key, expected) in [
            ("home", minimum),
            ("right", minimum + 1.),
            ("end", maximum),
            ("up", maximum),
            ("left", maximum - 1.),
        ] {
            let keystroke = Keystroke::parse(key).unwrap();
            visual.simulate_event(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            });
            visual.simulate_event(KeyUpEvent { keystroke });
            visual.update(|window, cx| window.draw(cx).clear(cx));
            handle
                .update(&mut visual, |w, window, cx| {
                    assert!(
                        focus.is_focused(window),
                        "changing the displayed value must not replace focus"
                    );
                    let pane = w.current_pane().unwrap();
                    if tab == 0 {
                        assert_eq!(w.ui.prefs.tab_size as f32, expected);
                        assert_eq!(pane.read(cx).indentation.tab_size as f32, expected);
                    } else {
                        assert_eq!(w.ui.prefs.font_size, expected);
                        assert_eq!(pane.read(cx).font_size, expected);
                    }
                    assert_eq!(pane.read(cx).editor.read(cx).value().as_ref(), "原文");
                })
                .unwrap();
        }
        let keystroke = Keystroke::parse("shift-tab").unwrap();
        visual.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        visual.simulate_event(KeyUpEvent { keystroke });
        visual.update(|window, _| assert!(!focus.is_focused(window)));
    }
}

#[gpui::test]
fn settings_scrollbar_remains_interactive_after_wheeling_to_bottom(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1000.), px(500.)));
    handle
        .update(&mut visual, |w, window, cx| {
            w.ui.settings = true;
            w.ui.settings_tab = 0;
            window.focus(&w.ui.modal_focus, cx);
        })
        .unwrap();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let bounds = handle
        .update(&mut visual, |w, _, _| w.ui.settings_scroll.bounds())
        .unwrap();
    visual.simulate_event(ScrollWheelEvent {
        position: bounds.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-100000.))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
    });
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let bottom = handle
        .update(&mut visual, |w, _, _| w.ui.settings_scroll.offset().y)
        .unwrap();
    assert!(bottom < -bounds.size.height);
    // The track must stay at the viewport's right edge after its content moves.
    let position = point(bounds.right() - px(4.), bounds.top() + px(20.));
    visual.simulate_mouse_move(position, None, Modifiers::default());
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual.simulate_mouse_down(position, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(position, MouseButton::Left, Modifiers::default());
    visual.update(|window, cx| window.draw(cx).clear(cx));
    handle
        .update(&mut visual, |w, _, _| {
            assert!(
                w.ui.settings_scroll.offset().y > bottom,
                "scrollbar track must remain visible and clickable after scrolling"
            );
        })
        .unwrap();
    visual.simulate_event(ScrollWheelEvent {
        position: bounds.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-100000.))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
    });
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let thumb = point(bounds.right() - px(8.), bounds.bottom() - px(12.));
    visual.simulate_mouse_move(thumb, None, Modifiers::default());
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual.simulate_mouse_down(thumb, MouseButton::Left, Modifiers::default());
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual.simulate_mouse_move(position, MouseButton::Left, Modifiers::default());
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual.simulate_mouse_up(position, MouseButton::Left, Modifiers::default());
    visual.update(|window, cx| window.draw(cx).clear(cx));
    handle
        .update(&mut visual, |w, _, _| {
            assert_eq!(
                w.ui.settings_scroll.offset().y,
                px(0.),
                "dragging the visible thumb must reach the top"
            );
        })
        .unwrap();
}

#[gpui::test]
fn settings_wheel_keeps_viewport_stable_across_categories(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1000.), px(600.)));
    for tab in [0, 1, 2, 5, 6, 7, 8] {
        handle
            .update(&mut visual, |w, window, cx| {
                w.ui.settings = true;
                w.ui.settings_tab = tab;
                w.ui.settings_scroll.set_offset(Point::default());
                window.focus(&w.ui.modal_focus, cx);
            })
            .unwrap();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let (bounds, maximum) = handle
            .update(&mut visual, |w, _, _| {
                (
                    w.ui.settings_scroll.bounds(),
                    w.ui.settings_scroll.max_offset().y,
                )
            })
            .unwrap();
        let mut expected = px(0.);
        for y in [-60., -60., -60., 60., -60., -100000., 60., 100000.] {
            expected = (expected + px(y)).clamp(-maximum, px(0.));
            visual.simulate_event(ScrollWheelEvent {
                position: bounds.center(),
                delta: ScrollDelta::Pixels(point(px(0.), px(y))),
                modifiers: Modifiers::default(),
                touch_phase: TouchPhase::Moved,
            });
            visual.update(|window, cx| window.draw(cx).clear(cx));
            handle
                .update(&mut visual, |w, _, _| {
                    assert_eq!(w.ui.settings_scroll.bounds(), bounds, "tab={tab}");
                    assert_eq!(w.ui.settings_scroll.max_offset().y, maximum, "tab={tab}");
                    assert_eq!(
                        w.ui.settings_scroll.offset().y,
                        expected,
                        "tab={tab} delta={y}"
                    );
                })
                .unwrap();
        }
    }
}

#[gpui::test]
fn shortcut_wheel_uses_full_settings_viewport_and_reaches_last_row(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    for height in [500., 900.] {
        visual.simulate_resize(size(px(1000.), px(height)));
        handle
            .update(&mut visual, |w, window, cx| {
                w.ui.settings = true;
                w.ui.settings_tab = 1;
                w.ui.settings_scroll.set_offset(Point::default());
                window.focus(&w.ui.modal_focus, cx);
            })
            .unwrap();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let bounds = handle
            .update(&mut visual, |w, _, _| w.ui.settings_scroll.bounds())
            .unwrap();
        // Wheel near the bottom, including the former blank area below the 430px list.
        let position = point(bounds.center().x, bounds.bottom() - px(40.));
        let wheel = |y| ScrollWheelEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(y))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
        };
        visual.simulate_event(wheel(-160.));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        handle
            .update(&mut visual, |w, _, _| {
                assert!(
                    w.ui.settings_scroll.offset().y < px(0.),
                    "wheel must scroll at height={height}"
                );
            })
            .unwrap();
        visual.simulate_event(wheel(-100000.));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        handle
            .update(&mut visual, |w, _, _| {
                let scroll = &w.ui.settings_scroll;
                let last = scroll.bounds_for_item(scroll.children_count() - 1).unwrap();
                assert!(last.top() + scroll.offset().y >= bounds.top());
                assert!(last.bottom() + scroll.offset().y <= bounds.bottom() + px(1.));
                // GPUI includes both 28px vertical insets in the scroll extent.
                assert!(
                    last.bottom() + scroll.offset().y >= bounds.bottom() - px(57.),
                    "unused space below last row: height={height} last={last:?} viewport={bounds:?} offset={:?} max={:?}", scroll.offset(), scroll.max_offset()
                );
            })
            .unwrap();
        visual.simulate_event(wheel(100000.));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        handle
            .update(&mut visual, |w, _, _| {
                assert_eq!(w.ui.settings_scroll.offset().y, px(0.));
            })
            .unwrap();
    }
}

#[gpui::test]
fn shortcut_rows_scroll_with_keyboard_focus_inside_settings_viewport(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(800.), px(500.)));
    for rem in [16., 24.] {
        visual.update(|window, _| window.set_rem_size(px(rem)));
        handle
            .update(&mut visual, |w, window, cx| {
                w.ui.settings = true;
                w.ui.settings_tab = 1;
                w.ui.settings_scroll.set_offset(Point::default());
                window.focus(&w.ui.modal_focus, cx);
            })
            .unwrap();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        for key in ["tab", "shift-tab"] {
            let mut controls = Vec::new();
            for _ in 0..45 {
                let keystroke = Keystroke::parse(key).unwrap();
                visual.simulate_event(KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                });
                visual.simulate_event(KeyUpEvent { keystroke });
                for _ in 0..2 {
                    visual.update(|window, cx| window.draw(cx).clear(cx));
                }
                if let Some(target) = visual.debug_bounds("focus-revealed-control") {
                    handle
                        .update(&mut visual, |w, window, cx| {
                            let viewport = w.ui.settings_scroll.bounds();
                            assert!(
                                target.top() >= viewport.top()
                                    && target.bottom() <= viewport.bottom(),
                                "rem={rem} {key}: {target:?} outside {viewport:?}"
                            );
                            let focus = window.focused(cx).unwrap();
                            if !controls.contains(&focus) {
                                controls.push(focus);
                            }
                        })
                        .unwrap();
                }
            }
            assert!(
                controls.len() >= 30,
                "rem={rem} {key}: only {} controls reached",
                controls.len()
            );
        }
    }
}

#[gpui::test]
fn stale_file_moves_release_only_their_own_operation_guard(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    for folder in [false, true] {
        let root = std::env::temp_dir().join(format!(
            "inkstone-stale-file-move-{}-{folder}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("vault/old")).unwrap();
        std::fs::write(root.join("vault/old/note.md"), "saved").unwrap();
        let handle = cx.add_window(Workspace::new);
        let (replacement, document) = handle
            .update(cx, |w, window, cx| {
                w.startup_pending = false;
                w.vault = Some(Vault::open(root.join("vault"), root.join("recovery")).unwrap());
                w.add_tab(
                    "old/note.md".into(),
                    Some("saved".into()),
                    false,
                    window,
                    cx,
                );
                let document = w.tabs[0].save.clone();
                let background = w.file_writes.begin();
                if folder {
                    w.manage_folder("old".into(), Some("new".into()), window, cx);
                } else {
                    w.manage_named_note(w.tabs[0].id, false, "new.md".into(), window, cx);
                }
                assert_eq!(w.file_writes.pending(), 1);
                assert!(!w.file_writes.operation_active());
                assert!(!document.persistence.is_saving());
                assert!(root.join("vault/old/note.md").exists());
                assert!(!root.join("vault/new.md").exists());
                assert!(!root.join("vault/new").exists());
                assert!(w.file_writes.finish(background));
                if folder {
                    w.manage_folder("old".into(), Some("new".into()), window, cx);
                } else {
                    w.name.update(cx, |s, cx| s.set_value("new.md", window, cx));
                    w.manage_note(false, window, cx);
                }
                assert_eq!(w.file_writes.pending(), 1);
                assert!(w.file_writes.operation_active());
                // Inject invalidation before the completion callback is polled.
                // Normal vault switching already waits for pending file tasks.
                w.generation += 1;
                w.notifications.publish("new generation".into());
                (w.file_writes.begin_operation(), document)
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, _, _| {
                assert_eq!(w.file_writes.pending(), 1, "{folder}");
                assert!(w.file_writes.operation_active());
                assert_eq!(w.notifications.text(), "new generation");
                assert_eq!(w.tabs[0].path, PathBuf::from("old/note.md"));
                assert!(!document.persistence.is_saving());
                assert!(w.file_writes.finish(replacement));
                assert_eq!(w.file_writes.pending(), 0);
                assert!(!w.file_writes.operation_active());
            })
            .unwrap();
        let moved = if folder { "new/note.md" } else { "new.md" };
        assert_eq!(
            std::fs::read_to_string(root.join("vault").join(moved)).unwrap(),
            "saved"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[gpui::test]
fn document_snapshots_follow_silent_edits_history_and_composition(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            let initial = "中文😀 original".repeat(100);
            w.add_tab(
                "snapshot.md".into(),
                Some(initial.clone()),
                false,
                window,
                cx,
            );
            let document = w.tabs[0].save.clone();
            let original = document.text_snapshot(cx);
            let again = document.text_snapshot(cx);
            assert_eq!(original.as_ptr(), again.as_ptr());
            document
                .editor
                .update(cx, |s, cx| s.set_selected_range(0..0, cx));
            assert_eq!(original.as_ptr(), document.text_snapshot(cx).as_ptr());
            document
                .editor
                .update(cx, |s, cx| s.set_value("中文😀 changed", window, cx));
            assert_eq!(document.text_snapshot(cx).as_ref(), "中文😀 changed");
            assert_eq!(
                original.as_ref(),
                initial.as_str(),
                "old snapshots stay immutable"
            );
            document
                .editor
                .update(cx, |s, cx| s.replace_all("中文😀 edited", window, cx));
            assert_eq!(document.text_snapshot(cx).as_ref(), "中文😀 edited");
            document
                .editor
                .update(cx, |s, cx| s.undo(&gpui_component::input::Undo, window, cx));
            assert_eq!(document.text_snapshot(cx).as_ref(), "中文😀 changed");
            document.editor.update(cx, |s, cx| {
                s.set_selected_range(0..0, cx);
                s.replace_and_mark_text_in_range(None, "ni", None, window, cx);
            });
            assert!(document.editor.read(cx).is_composing());
            assert!(document.text_snapshot(cx).starts_with("ni"));
            document
                .editor
                .update(cx, |s, cx| s.replace_text_in_range(None, "你", window, cx));
            assert_eq!(document.text_snapshot(cx), document.editor.read(cx).value());
            assert!(document.text_snapshot(cx).starts_with("你中文"));
        })
        .unwrap();
}

#[gpui::test]
fn tree_naming_blank_blur_and_escape_leave_no_files(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-tree-cancel-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let handle = cx.add_window(Workspace::new);
    for mode in [ui::NameMode::New, ui::NameMode::Folder] {
        handle
            .update(cx, |w, window, cx| {
                w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
                w.begin_tree_name(mode, PathBuf::new(), window, cx);
                assert!(!w.modal_is_open());
                assert!(w.name.read(cx).value().is_empty());
                let row = w.ui.tree_name.as_ref().unwrap().row.clone();
                assert!(
                    w.tree
                        .read(cx)
                        .index_of(&row.to_string_lossy().to_string().into())
                        .is_some()
                );
                assert!(!root.join(row).exists());
                assert!(w.tabs.is_empty());
                w.name.update(cx, |_, cx| cx.emit(InputEvent::Blur));
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                assert!(w.ui.tree_name.is_none());
                assert!(w.ui.name_mode.is_none());
                w.begin_tree_name(mode, PathBuf::new(), window, cx);
                w.name
                    .update(cx, |input, cx| input.set_value("放弃创建", window, cx));
                w.close_overlays(window, cx);
                assert!(w.ui.tree_name.is_none());
                assert!(w.tabs.is_empty());
            })
            .unwrap();
        cx.run_until_parked();
        assert!(!root.join("放弃创建").exists());
        assert!(!root.join("放弃创建.md").exists());
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn tree_naming_creates_in_parent_and_keeps_invalid_input(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-tree-create-{}", std::process::id()));
    std::fs::create_dir_all(root.join("parent")).unwrap();
    std::fs::write(root.join("parent/existing.md"), "original").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.begin_tree_name(ui::NameMode::Folder, "parent".into(), window, cx);
            w.name
                .update(cx, |input, cx| input.set_value("子文件夹", window, cx));
            w.submit_name(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(root.join("parent/子文件夹").is_dir());
    handle
        .update(cx, |w, window, cx| {
            w.begin_tree_name(ui::NameMode::New, "parent".into(), window, cx);
            for invalid in ["existing", "../outside", "a/b", ".."] {
                w.name
                    .update(cx, |input, cx| input.set_value(invalid, window, cx));
                w.submit_name(window, cx);
                assert!(w.ui.tree_name.is_some());
                assert_eq!(w.name.read(cx).value(), invalid);
                assert!(w.tabs.is_empty());
            }
            w.name
                .update(cx, |input, cx| input.set_value("新笔记", window, cx));
            w.submit_name(window, cx);
            assert!(w.ui.tree_name.is_none());
            assert_eq!(w.tabs[0].path, PathBuf::from("parent/新笔记.md"));
        })
        .unwrap();
    cx.run_until_parked();
    assert!(root.join("parent/新笔记.md").is_file());
    handle
        .update(cx, |w, _, _| {
            let path = PathBuf::from("parent/新笔记.md");
            assert!(w.tree_files.contains(&path));
            assert!(w.index.notes.contains_key(&path));
            assert!(!w.refresh_requested);
        })
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("parent/existing.md")).unwrap(),
        "original"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn tree_naming_rename_keeps_original_target_and_folder_children(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-tree-rename-{}", std::process::id()));
    std::fs::create_dir_all(root.join("parent")).unwrap();
    std::fs::write(root.join("parent/a.md"), "A").unwrap();
    std::fs::write(root.join("b.md"), "B").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            let vault = Vault::open(&root, app_dir().join("recovery")).unwrap();
            w.index = Arc::new(Index::build(&vault).unwrap());
            w.files = w.index.note_paths();
            w.vault = Some(vault);
            w.sync_index_ui(cx);
            w.add_tab("parent/a.md".into(), Some("A".into()), false, window, cx);
            w.add_tab("b.md".into(), Some("B".into()), false, window, cx);
            w.begin_tree_name(ui::NameMode::Rename, "parent/a.md".into(), window, cx);
            assert_eq!(w.name.read(cx).value(), "a");
            w.name
                .update(cx, |input, cx| input.set_value("改名", window, cx));
            w.submit_name(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!root.join("parent/a.md").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("parent/改名.md")).unwrap(),
        "A"
    );
    assert_eq!(std::fs::read_to_string(root.join("b.md")).unwrap(), "B");
    handle
        .update(cx, |w, window, cx| {
            w.begin_tree_name(ui::NameMode::RenameFolder, "parent".into(), window, cx);
            w.name
                .update(cx, |input, cx| input.set_value("新目录", window, cx));
            w.submit_name(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!root.join("parent").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("新目录/改名.md")).unwrap(),
        "A"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn tree_folder_name_toggles_and_file_second_click_edits(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-tree-click-{}", std::process::id()));
    std::fs::create_dir_all(root.join("folder")).unwrap();
    std::fs::write(root.join("folder/note.md"), "text").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, _, cx| {
            let vault = Vault::open(&root, app_dir().join("recovery")).unwrap();
            w.index = Arc::new(Index::build(&vault).unwrap());
            w.files = w.index.note_paths();
            w.vault = Some(vault);
            w.ui.folders = vec!["folder".into()];
            w.ui.prefs.expanded_folders = vec!["folder".into()];
            w.ui.prefs.left_open = true;
            w.ui.left_mode = 0;
            w.sync_index_ui(cx);
            w.rebuild_sorted_tree(cx);
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1100.), px(800.)));
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let bounds = visual.debug_bounds("tree-name-0").unwrap();
    visual.simulate_click(bounds.center(), Modifiers::default());
    visual.run_until_parked();
    handle
        .update(&mut visual, |w, _, cx| {
            assert!(w.ui.tree_name.is_none());
            assert_eq!(w.ui.tree_active, Some("folder".into()));
            assert!(!w.tree.read(cx).entry(0).unwrap().is_expanded());
            assert!(w.tree.read(cx).entry(1).is_none());
            assert!(w.ui.prefs.expanded_folders.is_empty());
        })
        .unwrap();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual.simulate_click(bounds.center(), Modifiers::default());
    visual.run_until_parked();
    handle
        .update(&mut visual, |w, _, cx| {
            assert!(w.ui.tree_name.is_none());
            assert!(w.tree.read(cx).entry(0).unwrap().is_expanded());
            assert!(w.tree.read(cx).entry(1).is_some());
            assert!(!w.modal_is_open());
            assert!(
                w.ui.prefs
                    .expanded_folders
                    .contains(&PathBuf::from("folder"))
            );
        })
        .unwrap();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual.simulate_platform_keystrokes("escape");
    visual.run_until_parked();
    handle
        .update(&mut visual, |w, _, _| assert!(w.ui.tree_name.is_none()))
        .unwrap();
    assert!(root.join("folder/note.md").is_file());
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let note_bounds = visual.debug_bounds("tree-name-1").unwrap();
    visual.simulate_click(note_bounds.center(), Modifiers::default());
    visual.run_until_parked();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual.simulate_click(note_bounds.center(), Modifiers::default());
    visual.run_until_parked();
    handle
        .update(&mut visual, |w, _, cx| {
            assert!(w.ui.name_mode == Some(ui::NameMode::Rename));
            assert_eq!(w.name.read(cx).value(), "note");
        })
        .unwrap();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual.simulate_input("改名");
    visual.simulate_platform_keystrokes("enter");
    visual.run_until_parked();
    assert!(root.join("folder/改名.md").is_file());
    assert!(!root.join("folder/note.md").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn application_icon_dimensions_survive_component_size_overrides(cx: &mut TestAppContext) {
    use gpui::AvailableSpace;
    use gpui_component::{Icon, IconName, Sizable, Size};

    struct Probe;
    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            gpui::canvas(
                |_, window, cx| {
                    // Buttons apply their own size; popup menus apply XSmall. Cover asset,
                    // inline SVG and filled panel icons through the actual layout engine.
                    for name in [
                        "search",
                        "settings",
                        "folder-open",
                        "plus",
                        "chevron-down",
                        "panel-left",
                        "panel-left-filled",
                        "panel-right-filled",
                        "x",
                        "code",
                        "links",
                        "refresh-cw",
                        "square-pen",
                    ] {
                        for component_size in [Size::XSmall, Size::Small, Size::Medium, Size::Large]
                        {
                            let mut element =
                                ui::icon(name).with_size(component_size).into_any_element();
                            let actual =
                                element.layout_as_root(AvailableSpace::min_size(), window, cx);
                            assert_eq!(
                                actual,
                                size(px(18.), px(18.)),
                                "{name}: {component_size:?}"
                            );
                        }
                    }
                    // Unspecified icon dimensions must still honor the component default.
                    let mut element = Icon::new(IconName::Search).xsmall().into_any_element();
                    let actual = element.layout_as_root(AvailableSpace::min_size(), window, cx);
                    let expected = gpui::rems(0.75).to_pixels(window.rem_size());
                    assert_eq!(actual, size(expected, expected));
                },
                |_, _, _, _| {},
            )
            .size_full()
        }
    }
    cx.update(gpui_kit::init);
    let handle = cx.add_window(|_, _| Probe);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.update(|window, cx| window.draw(cx).clear(cx));
}

#[gpui::test]
fn tree_arbitrary_files_rename_move_trash_and_restore(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-tree-all-files-{}", std::process::id()));
    std::fs::create_dir_all(root.join("folder")).unwrap();
    let bytes = [0, 255, 128, 10];
    for name in ["image.png", "report.pdf", "LICENSE", ".env"] {
        std::fs::write(root.join(name), bytes).unwrap();
    }
    std::fs::write(root.join("note.md"), "note").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, _, cx| {
            let vault = Vault::open(&root, app_dir().join("recovery")).unwrap();
            w.index = Arc::new(Index::build(&vault).unwrap());
            w.files = w.index.note_paths();
            w.ui.folders = vault.folders().unwrap();
            w.vault = Some(vault);
            w.sync_index_ui(cx);
            assert_eq!(w.tree_files.len(), 5);
            assert_eq!(w.files, vec![PathBuf::from("note.md")]);
            assert_eq!(w.tree.read(cx).depths().len(), 6);
        })
        .unwrap();
    for (source, renamed) in [
        ("image.png", "new.png"),
        ("report.pdf", "new.pdf"),
        ("LICENSE", "NOTICE"),
        (".env", ".env.local"),
    ] {
        handle
            .update(cx, |w, window, cx| {
                w.begin_tree_name(ui::NameMode::Rename, source.into(), window, cx);
                assert_eq!(w.name.read(cx).value(), source);
                w.name
                    .update(cx, |input, cx| input.set_value(renamed, window, cx));
                w.submit_name(window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        assert!(!root.join(source).exists());
        assert_eq!(std::fs::read(root.join(renamed)).unwrap(), bytes);
        handle
            .update(cx, |w, window, cx| {
                assert!(w.tree_files.contains(&PathBuf::from(renamed)));
                assert!(w.tabs.is_empty());
                w.drop_tree_file(
                    &left_sidebar::DraggedFile {
                        path: renamed.into(),
                        folder: false,
                        generation: w.generation,
                    },
                    std::path::Path::new("folder"),
                    window,
                    cx,
                );
            })
            .unwrap();
        cx.run_until_parked();
        let moved = PathBuf::from("folder").join(renamed);
        assert!(!root.join(renamed).exists());
        assert_eq!(std::fs::read(root.join(&moved)).unwrap(), bytes);
        handle
            .update(cx, |w, window, cx| {
                assert!(w.tree_files.contains(&moved));
                w.manage_tree_path(moved.clone(), None, false, window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        assert!(!root.join(&moved).exists());
        handle
            .update(cx, |w, window, cx| {
                assert!(!w.tree_files.contains(&moved));
                let vault = w.vault.as_ref().unwrap();
                let entry = vault
                    .trash_entries()
                    .unwrap()
                    .into_iter()
                    .find(|e| e.original == moved)
                    .unwrap();
                w.ui.trash = vec![entry];
                w.restore_deleted(0, window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(std::fs::read(root.join(&moved)).unwrap(), bytes);
        handle
            .update(cx, |w, _, _| assert!(w.tree_files.contains(&moved)))
            .unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(root.join("note.md")).unwrap(),
        "note"
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn clipboard_tiff_becomes_png_with_pixels_and_alpha_preserved() {
    let pixels = image::RgbaImage::from_raw(2, 1, vec![255, 0, 0, 255, 0, 80, 200, 64]).unwrap();
    let mut tiff = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(pixels.clone())
        .write_to(&mut tiff, image::ImageFormat::Tiff)
        .unwrap();
    for filename in ["粘贴图片.tiff", "粘贴图片.TIF", "粘贴图片.bin"] {
        let (name, bytes) =
            super::extras::normalize_clipboard_image(filename.into(), tiff.get_ref().clone())
                .unwrap();
        assert_eq!(name, "粘贴图片.png");
        assert_eq!(
            image::guess_format(&bytes).unwrap(),
            image::ImageFormat::Png
        );
        assert_eq!(image::load_from_memory(&bytes).unwrap().to_rgba8(), pixels);
    }
}

#[test]
fn clipboard_image_keeps_other_formats_and_rejects_broken_tiff() {
    let bytes = b"unchanged clipboard payload".to_vec();
    assert_eq!(
        super::extras::normalize_clipboard_image("image.png".into(), bytes.clone()).unwrap(),
        ("image.png".into(), bytes)
    );
    assert!(
        super::extras::normalize_clipboard_image("image.tiff".into(), b"broken".to_vec()).is_err()
    );
}

#[gpui::test]
fn tree_blank_space_selects_root_for_new_notes_and_folders(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-tree-root-{}", std::process::id()));
    std::fs::create_dir_all(root.join("nested")).unwrap();
    std::fs::write(root.join("nested/note.md"), "text").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            let vault = Vault::open(&root, app_dir().join("recovery")).unwrap();
            w.index = Arc::new(Index::build(&vault).unwrap());
            w.files = w.index.note_paths();
            w.vault = Some(vault);
            w.ui.prefs.left_open = true;
            w.ui.left_mode = 0;
            w.add_tab(
                "nested/note.md".into(),
                Some("text".into()),
                false,
                window,
                cx,
            );
            w.sync_index_ui(cx);
            w.rebuild_sorted_tree(cx);
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1100.), px(800.)));
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let row = visual.debug_bounds("tree-name-0").unwrap();
    visual.simulate_click(row.center(), Modifiers::default());
    handle
        .update(&mut visual, |w, _, _| {
            assert_eq!(w.ui.tree_active, Some(PathBuf::from("nested")));
        })
        .unwrap();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let bounds = visual.debug_bounds("tree-root-drop").unwrap();
    let blank = point(bounds.center().x, bounds.bottom() - px(20.));
    visual.simulate_click(blank, Modifiers::default());
    handle
        .update(&mut visual, |w, window, cx| {
            assert_eq!(w.ui.tree_active, Some(PathBuf::new()));
            assert_eq!(w.tree.read(cx).selected_index(), None);
            w.focus_new(window, cx);
            assert_eq!(w.ui.tree_name.as_ref().unwrap().parent, PathBuf::new());
            w.cancel_tree_name(cx);
            w.prompt_name(ui::NameMode::Folder, window, cx);
            assert_eq!(w.ui.tree_name.as_ref().unwrap().parent, PathBuf::new());
            w.cancel_tree_name(cx);
            w.ui.tree_active = Some("nested".into());
        })
        .unwrap();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual.simulate_mouse_down(blank, MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(blank, MouseButton::Right, Modifiers::default());
    handle
        .update(&mut visual, |w, _, _| {
            assert_eq!(w.ui.tree_active, Some(PathBuf::new()));
        })
        .unwrap();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual.simulate_keystrokes("down enter");
    handle
        .update(&mut visual, |w, _, cx| {
            let edit = w.ui.tree_name.as_ref().expect("root menu starts naming");
            assert_eq!(edit.parent, PathBuf::new());
            w.cancel_tree_name(cx);
            w.ui.tree_active = Some("nested".into());
        })
        .unwrap();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let row = visual.debug_bounds("tree-name-0").unwrap();
    visual.simulate_mouse_down(row.center(), MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(row.center(), MouseButton::Right, Modifiers::default());
    handle
        .update(&mut visual, |w, _, _| {
            assert_eq!(w.ui.tree_active, Some(PathBuf::from("nested")));
        })
        .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn newly_created_folder_can_be_trashed_from_first_context_menu(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("vault");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("note.md"), "saved text").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, temp.path().join("recovery")).unwrap());
            w.add_tab(
                "note.md".into(),
                Some("saved text".into()),
                false,
                window,
                cx,
            );
            w.tabs[0].save.editor.update(cx, |input, cx| {
                input.replace_all("unsaved text", window, cx);
            });
            w.begin_tree_name(ui::NameMode::Folder, PathBuf::new(), window, cx);
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1100.), px(800.)));
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual.simulate_input("new folder");
    visual.simulate_platform_keystrokes("enter");
    visual.run_until_parked();
    assert!(root.join("new folder").is_dir());
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let row = visual.debug_bounds("tree-name-0").unwrap();
    visual.simulate_mouse_down(row.center(), MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(row.center(), MouseButton::Right, Modifiers::default());
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let delete = visual.debug_bounds("popup-menu-item-Integer(3)").unwrap();
    visual.simulate_click(delete.center(), Modifiers::default());
    visual.run_until_parked();
    handle
        .update(&mut visual, |w, _, cx| {
            assert!(
                !root.join("new folder").exists(),
                "{}",
                w.notifications.text()
            );
            assert!(
                w.tree
                    .read(cx)
                    .index_of(&SharedString::from("new folder"))
                    .is_none()
            );
            assert!(w.tabs[0].save.persistence.is_dirty());
            assert_eq!(w.tabs[0].save.editor.read(cx).value(), "unsaved text");
            let entries = w.vault.as_ref().unwrap().trash_entries().unwrap();
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].original, PathBuf::from("new folder"));
        })
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("note.md")).unwrap(),
        "saved text"
    );
}

#[gpui::test]
fn folder_operations_still_guard_affected_drafts_and_rename_links(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("vault");
    std::fs::create_dir_all(root.join("folder")).unwrap();
    std::fs::write(root.join("folder/note.md"), "saved text").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, temp.path().join("recovery")).unwrap());
            w.add_tab(
                "folder/note.md".into(),
                Some("saved text".into()),
                false,
                window,
                cx,
            );
            w.tabs[0].save.editor.update(cx, |input, cx| {
                input.replace_all("unsaved text", window, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert!(w.tabs[0].save.persistence.is_dirty());
            w.manage_folder("folder".into(), None, window, cx);
            assert!(w.notifications.text().contains("请先保存"));
            assert!(!w.file_writes.operation_active());
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(root.join("folder/note.md")).unwrap(),
        "unsaved text"
    );
    std::fs::create_dir(root.join("unrelated")).unwrap();
    handle
        .update(cx, |w, window, cx| {
            w.tabs[0].save.editor.update(cx, |input, cx| {
                input.replace_all("another edit", window, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert!(w.tabs[0].save.persistence.is_dirty());
            w.manage_folder("unrelated".into(), Some("renamed".into()), window, cx);
            assert!(w.notifications.text().contains("请先保存"));
            assert!(!w.file_writes.operation_active());
        })
        .unwrap();
    cx.run_until_parked();
    assert!(root.join("unrelated").is_dir());
    assert!(!root.join("renamed").exists());
}

#[gpui::test]
fn trash_reports_pending_writes_and_succeeds_after_retry(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-trash-retry-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.md"), "原文").unwrap();
    std::fs::write(root.join("attachment.txt"), "attachment").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            let pending = w.file_writes.begin();
            w.manage_named_note(w.tabs[0].id, true, String::new(), window, cx);
            assert!(w.notifications.text().contains("请稍后重试"));
            assert!(root.join("a.md").exists());
            w.notifications.publish(String::new());
            w.manage_tree_path("attachment.txt".into(), None, false, window, cx);
            assert!(w.notifications.text().contains("请稍后重试"));
            assert!(root.join("attachment.txt").exists());
            assert!(!w.file_writes.operation_active());
            w.file_writes.finish(pending);
            w.manage_named_note(w.tabs[0].id, true, String::new(), window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!root.join("a.md").exists());
    handle
        .update(cx, |w, window, cx| {
            assert!(w.tabs.is_empty());
            w.manage_tree_path("attachment.txt".into(), None, false, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!root.join("attachment.txt").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn trash_named_note_uses_target_instead_of_active_blank_tab(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-trash-target-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.md"), "原文").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(&root, app_dir().join("recovery")).unwrap());
            w.add_tab("a.md".into(), Some("原文".into()), false, window, cx);
            let target = w.tabs[0].id;
            w.new_blank(window, cx);
            assert!(w.tabs[w.active.unwrap()].path.as_os_str().is_empty());
            w.manage_named_note(target, true, String::new(), window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!root.join("a.md").exists());
    handle
        .update(cx, |w, _, _| {
            assert_eq!(w.tabs.len(), 1);
            assert!(w.tabs[0].path.as_os_str().is_empty());
        })
        .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn heading_numbering_is_per_note_and_shared_with_split_views(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.add_tab("a.md".into(), Some("# A".into()), false, window, cx);
            let a = w.current_pane().unwrap();
            w.execute_command(115, window, cx);
            assert!(a.read(cx).heading_numbering);
            assert!(
                w.ui.prefs
                    .numbered_notes
                    .contains(std::path::Path::new("a.md"))
            );
            w.split_active(false, window, cx);
            let split = w.views.split.as_ref().unwrap().pane.clone();
            assert!(split.read(cx).heading_numbering);
            w.execute_command(115, window, cx);
            assert!(!a.read(cx).heading_numbering);
            assert!(!split.read(cx).heading_numbering);
            w.execute_command(115, window, cx);
            w.views.secondary_focused = false;
            w.add_tab("b.md".into(), Some("# B".into()), false, window, cx);
            assert!(!w.current_pane().unwrap().read(cx).heading_numbering);
            assert!(a.read(cx).heading_numbering);
            w.relocate_navigation(
                std::path::Path::new("a.md"),
                Some(std::path::Path::new("renamed.md")),
                false,
                cx,
            );
            assert!(
                w.ui.prefs
                    .numbered_notes
                    .contains(std::path::Path::new("renamed.md"))
            );
            assert!(
                !w.ui
                    .prefs
                    .numbered_notes
                    .contains(std::path::Path::new("a.md"))
            );
            w.relocate_navigation(std::path::Path::new("renamed.md"), None, false, cx);
            assert!(w.ui.prefs.numbered_notes.is_empty());
            assert_eq!(a.read(cx).editor.read(cx).value().as_ref(), "# A");
        })
        .unwrap();
}

#[gpui::test]
fn text_width_changes_sync_tabs_split_and_new_views(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.add_tab("width.md".into(), Some("正文".into()), false, window, cx);
            w.split_active(true, window, cx);
        })
        .unwrap();
    for (secondary, width) in [(false, 520.), (true, 840.)] {
        handle
            .update(cx, |w, _, cx| {
                let pane = if secondary {
                    w.views.split.as_ref().unwrap().pane.clone()
                } else {
                    w.tabs[0].pane.clone()
                };
                pane.update(cx, |_, cx| cx.emit(EditorEvent::TextWidthChanged(width)));
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, _, cx| {
                assert_eq!(w.ui.prefs.text_width, width);
                assert!(w.ui.prefs.readable_width);
                assert_eq!(w.tabs[0].pane.read(cx).text_width, width);
                assert_eq!(
                    w.views.split.as_ref().unwrap().pane.read(cx).text_width,
                    width
                );
            })
            .unwrap();
    }
    handle
        .update(cx, |w, window, cx| {
            w.focus_primary(0, window, cx);
            w.add_tab("new.md".into(), Some("新正文".into()), false, window, cx);
            assert_eq!(w.tabs.last().unwrap().pane.read(cx).text_width, 840.);
        })
        .unwrap();
}

#[gpui::test]
fn attachment_property_edits_persist_and_reject_stale_retries(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("figure.png");
    std::fs::write(&path, b"original bytes").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.open_preview_tab(path.clone(), window, cx);
            w.edit_property("", "", window, cx);
            w.ui.property_key
                .update(cx, |s, cx| s.set_value("caption", window, cx));
            w.ui.property_value
                .update(cx, |s, cx| s.set_value("Figure A", window, cx));
            w.save_property(window, cx);
            assert!(w.ui.property_row.is_none());
            let mut other = attachment_properties::AttachmentProperties::open(&path);
            let text = other.source.clone().unwrap().unwrap();
            let field = inkstone_core::properties::parse(&text).remove(0);
            w.edit_property(&field.name, &field.value, window, cx);
            let newer = inkstone_core::properties::set(&text, "caption", "Figure B").unwrap();
            other.save(newer.clone()).unwrap();
            for _ in 0..2 {
                w.delete_property(window, cx);
                assert!(w.ui.property_row.is_some());
                assert_eq!(
                    attachment_properties::AttachmentProperties::open(&path)
                        .source
                        .unwrap(),
                    Some(newer.clone())
                );
            }
            assert_eq!(std::fs::read(&path).unwrap(), b"original bytes");
            std::fs::write(&path, b"replacement").unwrap();
            assert!(other.save("replacement fields".into()).is_err());
            assert_eq!(
                attachment_properties::AttachmentProperties::open(&path)
                    .source
                    .unwrap(),
                Some(newer)
            );
        })
        .unwrap();
}

#[gpui::test]
#[ignore = "requires packaged PDFium and Crossref network access"]
fn paper_properties_resolve_and_remain_editable_offline(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("paper.pdf");
    // Add an Info dictionary as a PDF incremental update to the local two-page fixture.
    let mut pdf = include_str!("../../tests/fixtures/two-pages.pdf").to_owned();
    let previous = pdf
        .split("startxref\n")
        .last()
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .to_owned();
    let info = pdf.len();
    pdf.push_str(
        "8 0 obj\n<< /Title (Local title) /Subject (doi:10.1038/nature12373) >>\nendobj\n",
    );
    let xref = pdf.len();
    pdf.push_str(&format!("xref\n8 1\n{info:010} 00000 n \ntrailer\n<< /Size 9 /Root 1 0 R /Prev {previous} /Info 8 0 R >>\nstartxref\n{xref}\n%%EOF\n"));
    std::fs::write(&path, &pdf).unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir(&root).unwrap();
    let vault = Vault::open(&root, dir.path().join("recovery")).unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(vault);
            w.startup_pending = false;
            w.import_tree_files(vec![path.clone()], PathBuf::new(), window, cx);
        })
        .unwrap();
    let path = root.join("paper.pdf");
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    for _ in 0..400 {
        visual.executor().advance_clock(Duration::from_millis(15));
        visual.run_until_parked();
        if inkstone_core::properties::sidecar(&path).exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    handle
        .update(&mut visual, |w, window, cx| {
            assert!(!w.tabs.iter().any(|t| t.path.ends_with("paper.pdf")));
            w.open_preview_tab(PathBuf::from("paper.pdf"), window, cx);
            let source = attachment_properties::AttachmentProperties::open(&path)
                .source
                .unwrap()
                .unwrap();
            let fields = inkstone_core::properties::parse(&source);
            assert!(
                fields
                    .iter()
                    .any(|p| p.name == "publication" && p.value == "\"Nature\"")
            );
            assert!(
                fields
                    .iter()
                    .any(|p| p.name == "page_count" && p.value == "2")
            );
            let title = fields.iter().find(|p| p.name == "title").unwrap();
            w.edit_property("title", &title.value, window, cx);
            w.ui.property_value
                .update(cx, |s, cx| s.set_value("校订标题", window, cx));
            w.save_property(window, cx);
            let saved = attachment_properties::AttachmentProperties::open(&path)
                .source
                .unwrap()
                .unwrap();
            assert!(saved.contains("校订标题"));
            assert_eq!(std::fs::read(&path).unwrap(), pdf.as_bytes());
        })
        .unwrap();
}
