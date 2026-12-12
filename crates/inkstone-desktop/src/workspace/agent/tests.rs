use super::panels::{citation_markdown, compact_tokens, excerpt, task_usage, usage_stats};

use super::*;
use core::prelude::v1::test;
use inkstone_core::changes::{Change, ChangeSet};
fn proposal(before: &str, after: &str) -> Proposal {
    Proposal {
        previews: vec![],
        changes: ChangeSet {
            changes: vec![Change {
                path: "a.md".into(),
                before: Some(before.into()),
                after: after.into(),
                reason: "润色".into(),
            }],
            sources: vec![],
        },
        status: ProposalStatus::Pending,
        report: None,
    }
}
#[gpui::test]
fn inline_citation_selects_evidence_after_loading_note(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("notes");
    std::fs::create_dir(&root).unwrap();
    let vault = Vault::open(&root, dir.path().join("history")).unwrap();
    let text = "前文。证据。";
    vault.create("b.md".as_ref(), text).unwrap();
    let source = Source {
        id: "S123-1".into(),
        path: "b.md".into(),
        hash: inkstone_agent::tools::hash(text),
        range: 9..15,
        parsed_pdf: false,
        unsaved: false,
    };
    let markup = citation_markdown(
        "[S123-1][S123-1] `[S123-1]` [S999]",
        std::slice::from_ref(&source),
    );
    assert_eq!(
        markup,
        "[S123-1](inkstone-citation:S123-1)[S123-1](inkstone-citation:S123-1) `[S123-1]` [S999]"
    );
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.startup_pending = false;
            w.vault = Some(vault);
            w.add_tab("a.md".into(), Some("A".into()), false, window, cx);
            w.open_agent(0, window, cx);
            w.agent.session_mut().sources.push(source.clone());
            w.agent.session_mut().messages.push(Message {
                role: "assistant".into(),
                text: "[S123-1]".into(),
                requests: vec![],
            });
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1100.), px(800.)));
    visual.run_until_parked();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let body = visual.debug_bounds("agent-reply-body-0").unwrap();
    visual.simulate_click(body.origin + point(px(8.), px(8.)), Modifiers::default());
    visual.run_until_parked();
    handle
        .update(&mut visual, |w, window, cx| {
            let pane = w.current_pane().unwrap();
            assert_eq!(pane.read(cx).current_path, source.path);
            let editor = pane.read(cx).editor.clone();
            assert_eq!(editor.read(cx).selected_range(), source.range);
            editor.update(cx, |s, cx| s.replace_all("新的版本", window, cx));
            w.agent_source(source, window, cx);
            assert!(w.agent.error.contains("来源已变化"));
        })
        .unwrap();
}
#[gpui::test]
fn agent_review_preserves_new_edits_and_applies_through_editor(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("notes");
    std::fs::create_dir(&root).unwrap();
    let vault = Vault::open(&root, dir.path().join("history")).unwrap();
    vault.create("a.md".as_ref(), "old").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.startup_pending = false;
            w.vault = Some(vault.clone());
            w.poll_agent(window, cx);
            w.add_tab("a.md".into(), Some("old".into()), false, window, cx);
            w.agent.session_mut().proposals.push(proposal("old", "new"));
            let editor = w.tabs[0].save.editor.clone();
            editor.update(cx, |s, cx| s.replace_all("user typing", window, cx));
            w.document_changed(editor.clone(), window, cx);
            w.agent_apply(0, window, cx);
            assert_eq!(editor.read(cx).value().as_ref(), "user typing");
            assert_eq!(
                w.agent.session().proposals[0].status,
                ProposalStatus::Pending
            );
            w.agent
                .session_mut()
                .proposals
                .push(proposal("user typing", "reviewed"));
            w.agent_apply(1, window, cx);
            assert_eq!(editor.read(cx).value().as_ref(), "reviewed");
            assert_eq!(vault.read("a.md".as_ref()).unwrap().as_deref(), Some("old"));
            editor.update(cx, |s, cx| s.undo(&gpui_component::input::Undo, window, cx));
            assert_eq!(editor.read(cx).value().as_ref(), "user typing");
            // Duplicate acceptance is inert, even after additional edits.
            editor.update(cx, |s, cx| s.replace_all("new user edit", window, cx));
            w.agent_apply(1, window, cx);
            assert_eq!(editor.read(cx).value().as_ref(), "new user edit");
        })
        .unwrap();
}
#[gpui::test]
fn agent_uses_pdf_path_for_preview_and_parsed_editor(cx: &mut TestAppContext) {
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
            assert_eq!(w.agent_current_path(cx).as_ref(), Some(&paper));
            assert!(w.agent_snapshot(window, cx).unwrap().is_none());
            w.add_tab(
                parsed.clone(),
                Some("parsed text".into()),
                false,
                window,
                cx,
            );
            assert_eq!(w.agent_current_path(cx).as_ref(), Some(&paper));
            assert_eq!(w.agent_snapshot(window, cx).unwrap().unwrap().0, parsed);
        })
        .unwrap();
}
#[gpui::test]
fn agent_uses_focused_split_selection(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.startup_pending = false;
            w.add_tab("a.md".into(), Some("中文选区".into()), false, window, cx);
            w.split_active(false, window, cx);
            w.focus_secondary(cx);
            let editor = w.views.split.as_ref().unwrap().pane.read(cx).editor.clone();
            editor.update(cx, |s, cx| s.set_selected_range(0..6, cx));
            let (_, text, range) = w.agent_snapshot(window, cx).unwrap().unwrap();
            assert_eq!(&text[range], "中文");
        })
        .unwrap();
}
#[gpui::test]
fn agent_panel_renders_and_commands_keep_selection(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.startup_pending = false;
            w.add_tab("a.md".into(), Some("中文选区".into()), false, window, cx);
            w.tabs[0]
                .save
                .editor
                .update(cx, |s, cx| s.set_selected_range(0..6, cx));
            w.execute_command(113, window, cx);
            assert_eq!(w.ui.right_mode, 5);
            assert_eq!(w.tabs[0].save.editor.read(cx).selected_range(), 0..6);
            assert!(w.agent.prompt.read(cx).value().contains("润色"));
            w.open_agent_settings(window, cx);
            assert!(w.ui.settings);
            assert_eq!(w.ui.settings_tab, 10);
            w.agent
                .secrets
                .insert(inkstone_agent::web::SECRET_ID.into(), "web-test-key".into());
            w.agent.fill_fields(window, cx);
            assert_eq!(w.agent.fields[7].read(cx).value().as_str(), "web-test-key");
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1100.), px(800.)));
    visual.update(|window, cx| window.draw(cx).clear(cx));
}
#[gpui::test]
fn complete_review_reads_changes_past_preview_limits_and_switches_files(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            let after = "A".repeat(140_000) + &"\nline".repeat(420) + "\nlast change";
            let mut p = proposal("old", &after);
            let mut other = p.changes.changes[0].clone();
            other.path = "other.md".into();
            other.after = "different file".into();
            p.changes.changes.push(other);
            w.agent.session_mut().proposals.push(p);
            w.open_proposal_file(0, 0, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            let lines = w.agent.review.as_ref().unwrap().lines.as_ref().unwrap();
            assert!(lines.len() > 400 && lines.iter().any(|line| line == "+last change"));
            w.open_proposal_file(0, 1, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            let review = w.agent.review.as_ref().unwrap();
            assert!(
                review
                    .lines
                    .as_ref()
                    .unwrap()
                    .iter()
                    .any(|line| line == "+different file")
            );
            w.close_overlays(window, cx);
            assert!(w.agent.review.is_none());
        })
        .unwrap();
}

#[gpui::test]
fn agent_proposal_actions_fit_inside_card_with_long_conversation(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.startup_pending = false;
            w.add_tab("a.md".into(), Some("old\n".into()), false, window, cx);
            w.open_agent(0, window, cx);
            let session = w.agent.session_mut();
            session.messages.push(Message {
                requests: vec![],
                role: "assistant".into(),
                text: "这是较长的修改说明。\n\n".repeat(50),
            });
            let mut pending = proposal("old\n", &"new\n".repeat(220));
            pending.previews = pending.changes.previews();
            session.proposals.push(pending);
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1100.), px(600.)));
    visual.update(|window, cx| window.draw(cx).clear(cx));
    handle
        .update(&mut visual, |w, _, cx| {
            w.agent.scroll.scroll_to_bottom();
            cx.notify();
        })
        .unwrap();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let card = visual.debug_bounds("agent-proposal-0").unwrap();
    let actions = visual.debug_bounds("agent-proposal-actions-0").unwrap();
    assert!(
        actions.top() >= card.top() && actions.bottom() <= card.bottom(),
        "proposal actions {actions:?} clipped by card {card:?}"
    );
    let open = visual.debug_bounds("agent-full-review-0").unwrap().center();
    visual.simulate_click(open, Modifiers::default());
    visual.run_until_parked();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let dialog = visual.debug_bounds("modal-body").unwrap();
    assert!(dialog.size.width > card.size.width);
    let next = visual.debug_bounds("review-next").unwrap().center();
    visual.simulate_click(next, Modifiers::default());
    handle
        .update(&mut visual, |w, _, _| {
            assert_eq!(w.agent.review.as_ref().unwrap().page, 1);
            assert_eq!(
                w.agent.session().proposals[0].status,
                ProposalStatus::Pending
            );
        })
        .unwrap();
}
#[gpui::test]
fn agent_composer_sends_on_enter_and_keeps_shift_enter_newline(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("notes");
    std::fs::create_dir(&root).unwrap();
    let vault = Vault::open(&root, dir.path().join("history")).unwrap();
    let handle = cx.add_window(Workspace::new);
    let prompt = handle
        .update(cx, |w, window, cx| {
            w.startup_pending = false;
            w.vault = Some(vault);
            w.poll_agent(window, cx);
            w.open_agent(0, window, cx);
            // An invalid model stops the send before any request is made.
            w.agent.settings.models[0].model.clear();
            w.agent.prompt.clone()
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1100.), px(800.)));
    visual.update(|window, cx| {
        window.draw(cx).clear(cx);
        window.focus(&prompt.focus_handle(cx), cx);
    });
    visual.simulate_input("问题");
    visual.simulate_keystrokes("shift-enter");
    visual.simulate_input("补充");
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    prompt.read_with(&visual, |s, _| assert_eq!(s.value(), "问题\n补充"));
    handle
        .update(&mut visual, |w, _, _| {
            assert_eq!(w.agent.error, "请填写模型名称")
        })
        .unwrap();
}
#[gpui::test]
fn agent_panel_renders_conversation_and_reuses_empty_session(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.startup_pending = false;
            w.add_tab("a.md".into(), Some("old\n".into()), false, window, cx);
            w.open_agent(0, window, cx);
            w.agent_new_session(window, cx);
            assert_eq!(w.agent.sessions.len(), 1);
            let session = w.agent.session_mut();
            session.title = "整理笔记".into();
            session.messages.push(Message {
                requests: vec![],
                role: "user".into(),
                text: "总结".into(),
            });
            session.messages.push(Message {
                requests: vec![],
                role: "assistant".into(),
                text: "## 要点\n- 一 [1]".into(),
            });
            session.tools.push(("read".into(), "x".repeat(1000)));
            session.sources.push(Source {
                id: "1".into(),
                path: "a.md".into(),
                hash: String::new(),
                range: 0..1,
                parsed_pdf: false,
                unsaved: true,
            });
            let mut pending = proposal("old\n", "new\n");
            pending.previews = pending.changes.previews();
            session.proposals.push(pending);
            session.usage = Some(serde_json::json!({"input_tokens": 1_200, "output_tokens": 80}));
            w.agent.show_tools = true;
            w.agent.error = PROBE_OK.into();
            w.agent.scope = 1;
            w.agent_new_session(window, cx);
            assert_eq!((w.agent.sessions.len(), w.agent.selected), (2, 1));
            w.agent_select_session(0, cx);
            assert_eq!(w.agent.session().title, "整理笔记");
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1100.), px(800.)));
    visual.update(|window, cx| window.draw(cx).clear(cx));
    for expanded in [false, true] {
        let toggle = visual.debug_bounds("agent-toggle-log").unwrap().center();
        visual.simulate_mouse_move(toggle, None, Modifiers::default());
        visual.update(|window, cx| window.draw(cx).clear(cx));
        visual.simulate_click(toggle, Modifiers::default());
        visual.update(|window, cx| window.draw(cx).clear(cx));
        handle
            .update(&mut visual, |w, _, _| {
                assert_eq!(w.agent.show_tools, expanded);
            })
            .unwrap();
    }
    handle
        .update(&mut visual, |w, _, cx| {
            w.agent_delete_session(cx);
            assert_eq!(w.agent.sessions.len(), 1);
            assert!(w.agent.session().messages.is_empty());
        })
        .unwrap();
}
#[test]
fn usage_reads_both_api_shapes_compactly() {
    let responses = serde_json::json!({
        "input_tokens": 12_345,
        "input_tokens_details": {"cached_tokens": 0},
        "output_tokens": 980,
        "output_tokens_details": {"reasoning_tokens": 512},
        "total_tokens": 13_325
    });
    assert_eq!(
        usage_stats(&responses),
        [
            ("输入", 12_345),
            ("输出", 980),
            ("推理", 512),
            ("合计", 13_325)
        ]
    );
    let chat = serde_json::json!({"prompt_tokens": 2_000, "completion_tokens": 0});
    assert_eq!(
        usage_stats(&chat),
        [("输入", 2_000), ("输出", 0), ("合计", 2_000)]
    );
    assert!(usage_stats(&serde_json::json!({"output_tokens": null})).is_empty());
    let (totals, coverage) = task_usage(&[Some(responses), None, Some(chat)]);
    assert_eq!(coverage, "已报告用量 2/3 次");
    assert!(totals.contains(&("合计", 15_325)));
    assert!(task_usage(&[None]).1.contains("未知"));
    let labels: Vec<_> = [999, 1_000, 1_250, 12_345, 999_499, 999_500, 1_050_000]
        .map(compact_tokens)
        .into();
    assert_eq!(labels, ["999", "1K", "1.2K", "12K", "999K", "1M", "1.1M"]);
}
#[test]
fn excerpt_truncates_on_char_boundaries() {
    assert_eq!(excerpt("  中文内容  ", 2), "中文…");
    assert_eq!(excerpt("短", 4), "短");
}
