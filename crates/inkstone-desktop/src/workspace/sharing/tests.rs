use super::*;
use core::prelude::v1::test;
use inkstone_mcp::Connection;
use serde_json::Value;
use std::time::Duration;
use tokio::runtime::Runtime;

#[gpui::test]
fn preview_and_parsed_editor_share_the_pdf_identity(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir(&root).unwrap();
    let vault = Vault::open(&root, dir.path().join("history")).unwrap();
    let paper = PathBuf::from("paper.PDF");
    std::fs::write(
        root.join(&paper),
        include_bytes!("../../../tests/fixtures/two-pages.pdf"),
    )
    .unwrap();
    let parsed = inkstone_core::properties::parsed_markdown(&paper);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.startup_pending = false;
            w.vault = Some(vault);
            w.open_note(paper.clone(), window, cx);
            let target = w.sharing_target(cx).unwrap();
            assert_eq!(target.path, paper);
            assert!(
                w.sharing_request(Some(&target), window, cx)
                    .unwrap()
                    .editor
                    .is_none()
            );
            w.add_tab(
                parsed.clone(),
                Some("parsed text".into()),
                false,
                window,
                cx,
            );
            assert_eq!(w.sharing_target(cx).unwrap().path, paper);
            let request = w.sharing_request(Some(&target), window, cx).unwrap();
            assert_eq!(request.editor.unwrap().path, parsed);
        })
        .unwrap();
}

#[gpui::test]
fn focused_split_never_silently_expands_a_selection(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.startup_pending = false;
            w.add_tab(
                "a.md".into(),
                Some("中文选区 中文".into()),
                false,
                window,
                cx,
            );
            w.split_active(false, window, cx);
            w.focus_secondary(cx);
            let editor = w.views.split.as_ref().unwrap().pane.read(cx).editor.clone();
            editor.update(cx, |s, cx| s.set_selected_range(0..6, cx));
            w.execute_command(119, window, cx);
            assert_eq!(w.ui.right_mode, 5);
            let target = w.sharing_target(cx).unwrap();
            let snapshot = w
                .sharing_request(Some(&target), window, cx)
                .unwrap()
                .editor
                .unwrap();
            assert_eq!(&snapshot.text[snapshot.selection.unwrap()], "中文");
            editor.update(cx, |s, cx| s.set_selected_range(0..0, cx));
            assert!(w.sharing_request(Some(&target), window, cx).is_err());
            editor.update(cx, |s, cx| {
                s.set_selected_range(0..6, cx);
                s.select_all_occurrences(&gpui_base::input::SelectAllOccurrences, window, cx);
                assert!(s.has_multiple_selections());
            });
            assert!(w.sharing_target(cx).is_err());
            assert!(w.sharing_request(Some(&target), window, cx).is_err());
            w.standalone = true;
            w.sharing.mode = Mode::Vault;
            assert!(w.sharing_request(None, window, cx).is_err());
        })
        .unwrap();
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let pos = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"))
        .center();
    cx.simulate_click(pos, Modifiers::default());
    cx.run_until_parked();
}

// GPUI's deterministic test executor and the real local IPC reactor both need
// to make progress while a client is waiting for a decision or tool response.
fn drive<T>(
    rt: &Runtime,
    cx: &mut VisualTestContext,
    future: impl Future<Output = T>,
    mut tick: impl FnMut(&mut VisualTestContext),
) -> T {
    rt.block_on(async {
        let future = tokio::time::timeout(Duration::from_secs(10), future);
        tokio::pin!(future);
        loop {
            tokio::select! {
                result = &mut future => return result.expect("desktop did not reply"),
                _ = tokio::time::sleep(Duration::from_millis(2)) => {
                    cx.run_until_parked();
                    tick(cx);
                }
            }
        }
    })
}

#[gpui::test]
fn local_client_requires_consent_and_cannot_apply_its_own_proposal(cx: &mut TestAppContext) {
    // The real socket thread wakes the foreground executor.
    cx.background_executor.allow_parking();
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir(&root).unwrap();
    let vault = Vault::open(&root, dir.path().join("history")).unwrap();
    let endpoint = app_dir().join(inkstone_tools::hash(&vault.root.to_string_lossy()));
    let original = "before 中文 after";
    vault.create("a.md".as_ref(), original).unwrap();
    vault.create("b.md".as_ref(), "secret").unwrap();
    let handle = cx.add_window(Workspace::new);
    let editor = handle
        .update(cx, |w, window, cx| {
            w.startup_pending = false;
            w.vault = Some(vault.clone());
            w.add_tab("a.md".into(), Some(original.into()), false, window, cx);
            let editor = w.tabs[0].save.editor.clone();
            editor.update(cx, |s, cx| s.set_selected_range(7..13, cx));
            w.execute_command(120, window, cx);
            assert!(w.ui.settings);
            assert_eq!(w.ui.settings_tab, settings_ui::MCP_TAB);
            editor
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1200.), px(1200.)));
    click(&mut visual, "mcp-start");
    handle
        .update(&mut visual, |w, window, cx| {
            assert_eq!(
                w.sharing.status_label(),
                Some("MCP 共享中"),
                "{}",
                w.sharing.error
            );
            editor.update(cx, |s, cx| s.set_selected_range(0..0, cx));
            w.add_tab("b.md".into(), Some("secret".into()), false, window, cx);
        })
        .unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut connect = |button| {
        let mut decided = false;
        let result = drive(
            &rt,
            &mut visual,
            Connection::connect(&endpoint, "test client".into()),
            |cx| {
                if !decided
                    && handle
                        .update(cx, |w, _, _| w.sharing.status_label() == Some("MCP 待确认"))
                        .unwrap()
                {
                    click(cx, button);
                    decided = true;
                }
            },
        );
        assert!(decided);
        result
    };
    assert!(connect("mcp-disconnect-1").is_err());
    let mut client = Some(connect("mcp-allow-2").unwrap());
    handle
        .update(&mut visual, |w, window, cx| {
            w.close_overlays(window, cx);
            w.execute_command(119, window, cx);
        })
        .unwrap();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    assert!(visual.debug_bounds("mcp-stop").is_none());
    let mut request = |cx: &mut VisualTestContext, name, args: Value| {
        let call = Call::parse(name, args).unwrap();
        let (next, response) =
            drive(&rt, cx, client.take().unwrap().request(call), |_| {}).unwrap();
        client = Some(next);
        response
    };
    assert!(request(&mut visual, "read_note", json!({"path":"b.md"})).is_err());
    let read = request(&mut visual, "read_note", json!({"path":"a.md"})).unwrap();
    assert_eq!(read["text"], "中文");
    let change = json!({"changes":[{"path":"a.md","source":read["source"]["id"],"original":"中文","replacement":"测试","reason":"修订"}]});
    let proposal = request(&mut visual, "propose_replacements", change.clone()).unwrap();
    assert_eq!(proposal["status"], "pending");
    assert!(request(&mut visual, "propose_replacements", change).is_err());
    assert_eq!(
        vault.read("a.md".as_ref()).unwrap().as_deref(),
        Some(original)
    );
    handle
        .update(&mut visual, |_, _, cx| {
            assert_eq!(editor.read(cx).value().as_ref(), original)
        })
        .unwrap();
    click(&mut visual, "review-accept-0");
    let info = request(
        &mut visual,
        "get_proposal_status",
        json!({"proposal_id":proposal["proposal_id"]}),
    )
    .unwrap();
    assert_eq!(info["status"], "in_editor");
    let frozen = request(&mut visual, "read_note", json!({"path":"a.md"})).unwrap();
    assert_eq!(frozen["text"], "中文");
    handle
        .update(&mut visual, |_, window, cx| {
            assert_eq!(editor.read(cx).value().as_ref(), "before 测试 after");
            editor.update(cx, |s, cx| s.undo(&gpui_component::input::Undo, window, cx));
            assert_eq!(editor.read(cx).value().as_ref(), original);
        })
        .unwrap();
    click(&mut visual, "status-sharing");
    click(&mut visual, "mcp-stop");
    let closed = client
        .unwrap()
        .request(Call::parse("get_context", json!({})).unwrap());
    assert!(rt.block_on(closed).is_err());
    assert!(!endpoint.join("mcp-v1.json").exists());
}

#[gpui::test]
fn cancelling_preparation_and_switching_vaults_revoke_the_grant(cx: &mut TestAppContext) {
    cx.background_executor.allow_parking();
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir(&root).unwrap();
    let vault = Vault::open(&root, dir.path().join("history")).unwrap();
    let endpoint = app_dir()
        .join(inkstone_tools::hash(&vault.root.to_string_lossy()))
        .join("mcp-v1.json");
    let path = root.join("a.md");
    std::fs::write(&path, "saved").unwrap();
    vault.create("b.md".as_ref(), "not shared").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.startup_pending = false;
            w.vault = Some(vault);
            w.sharing.mode = Mode::Vault;
            w.sharing
                .exclusions
                .update(cx, |s, cx| s.set_value("b.md，private", window, cx));
            w.begin_sharing(None, window, cx);
            assert!(w.sharing.preparing.is_some());
            w.sharing.stop();
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!endpoint.exists());
    handle
        .update(cx, |w, window, cx| {
            assert!(w.sharing.status_label().is_none());
            w.begin_sharing(None, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(endpoint.exists());
    handle
        .update(cx, |w, window, cx| {
            assert_eq!(w.sharing.grant.as_ref().unwrap().snapshot.note_count(), 1);
            // A regular file cannot be opened as a new vault.
            w.load_vault(path, window, cx);
            assert!(w.sharing.status_label().is_none());
            assert!(!endpoint.exists());
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| {
            assert!(!w.loading);
            assert!(w.sharing.status_label().is_none());
            assert!(w.sharing.mode == Mode::Current);
        })
        .unwrap();
    assert!(!endpoint.exists());
}
