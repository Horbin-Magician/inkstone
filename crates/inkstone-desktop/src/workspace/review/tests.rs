use super::*;
use core::prelude::v1::test;
use inkstone_core::changes::{Change, ChangeSet};
pub(super) fn proposal(before: &str, after: &str) -> Proposal {
    Proposal {
        id: "p1".into(),
        client: "test".into(),
        sources: vec![],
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
        status: Status::Pending,
        report: None,
    }
}
#[gpui::test]
fn source_jump_selects_evidence_after_loading_note(cx: &mut TestAppContext) {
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
        hash: inkstone_tools::hash(text),
        range: 9..15,
        parsed_pdf: false,
        from_editor: false,
    };
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.startup_pending = false;
            w.vault = Some(vault);
            w.poll_reviews(cx);
            w.add_tab("a.md".into(), Some("A".into()), false, window, cx);
            w.reveal_source(source.clone(), window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            let pane = w.current_pane().unwrap();
            assert_eq!(pane.read(cx).current_path, source.path);
            let editor = pane.read(cx).editor.clone();
            assert_eq!(editor.read(cx).selected_range(), source.range);
            editor.update(cx, |s, cx| s.replace_all("新的版本", window, cx));
            w.reveal_source(source, window, cx);
            assert!(w.reviews.error.contains("来源已变化"));
        })
        .unwrap();
}
#[gpui::test]
fn review_preserves_new_edits_and_applies_through_editor(cx: &mut TestAppContext) {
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
            w.poll_reviews(cx);
            w.add_tab("a.md".into(), Some("old".into()), false, window, cx);
            w.reviews.proposals.push(Arc::new(proposal("old", "new")));
            let editor = w.tabs[0].save.editor.clone();
            editor.update(cx, |s, cx| s.replace_all("user typing", window, cx));
            w.document_changed(editor.clone(), window, cx);
            w.apply_proposal(0, window, cx);
            assert_eq!(editor.read(cx).value().as_ref(), "user typing");
            assert_eq!(w.reviews.proposals[0].status, Status::Pending);
            w.reviews
                .proposals
                .push(Arc::new(proposal("user typing", "reviewed")));
            w.apply_proposal(1, window, cx);
            assert_eq!(editor.read(cx).value().as_ref(), "reviewed");
            assert_eq!(vault.read("a.md".as_ref()).unwrap().as_deref(), Some("old"));
            editor.update(cx, |s, cx| s.undo(&gpui_component::input::Undo, window, cx));
            assert_eq!(editor.read(cx).value().as_ref(), "user typing");
            // Duplicate acceptance is inert, even after additional edits.
            editor.update(cx, |s, cx| s.replace_all("new user edit", window, cx));
            w.apply_proposal(1, window, cx);
            assert_eq!(editor.read(cx).value().as_ref(), "new user edit");
        })
        .unwrap();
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
            w.reviews.proposals.push(Arc::new(p));
            w.open_proposal_file(0, 0, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            let lines = w.reviews.dialog.as_ref().unwrap().lines.as_ref().unwrap();
            assert!(lines.len() > 400 && lines.iter().any(|line| line == "+last change"));
            w.open_proposal_file(0, 1, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            let review = w.reviews.dialog.as_ref().unwrap();
            assert!(
                review
                    .lines
                    .as_ref()
                    .unwrap()
                    .iter()
                    .any(|line| line == "+different file")
            );
            w.close_overlays(window, cx);
            assert!(w.reviews.dialog.is_none());
        })
        .unwrap();
}

#[gpui::test]
fn proposal_actions_fit_inside_card_with_long_diff(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.startup_pending = false;
            w.add_tab("a.md".into(), Some("old\n".into()), false, window, cx);
            w.open_reviews(cx);
            let mut pending = proposal("old\n", &"new\n".repeat(220));
            pending.previews = pending.changes.previews();
            w.reviews.proposals.push(Arc::new(pending));
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1100.), px(600.)));
    visual.update(|window, cx| window.draw(cx).clear(cx));
    handle
        .update(&mut visual, |w, _, cx| {
            w.reviews.scroll.scroll_to_bottom();
            cx.notify();
        })
        .unwrap();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let card = visual.debug_bounds("review-proposal-0").unwrap();
    let actions = visual.debug_bounds("review-proposal-actions-0").unwrap();
    assert!(
        actions.top() >= card.top() && actions.bottom() <= card.bottom(),
        "proposal actions {actions:?} clipped by card {card:?}"
    );
    let open = visual
        .debug_bounds("review-full-review-0")
        .unwrap()
        .center();
    visual.simulate_click(open, Modifiers::default());
    visual.run_until_parked();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let dialog = visual.debug_bounds("modal-body").unwrap();
    assert!(dialog.size.width > card.size.width);
    let next = visual.debug_bounds("review-next").unwrap().center();
    visual.simulate_click(next, Modifiers::default());
    handle
        .update(&mut visual, |w, _, _| {
            assert_eq!(w.reviews.dialog.as_ref().unwrap().page, 1);
            assert_eq!(w.reviews.proposals[0].status, Status::Pending);
        })
        .unwrap();
}

#[gpui::test]
fn batch_checks_all_baselines_and_reports_partial_failures(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir(&root).unwrap();
    let vault = Vault::open(&root, dir.path().join("history")).unwrap();
    vault.create("a.md".as_ref(), "old").unwrap();
    let handle = cx.add_window(Workspace::new);
    let mut group = proposal("old", "new");
    group.changes.changes.push(Change {
        path: "b.md".into(),
        before: None,
        after: "created".into(),
        reason: "关联笔记".into(),
    });
    handle
        .update(cx, |w, window, cx| {
            w.startup_pending = false;
            w.vault = Some(vault.clone());
            w.poll_reviews(cx);
            w.reviews.proposals.push(Arc::new(group.clone()));
            vault.create("b.md".as_ref(), "external").unwrap();
            w.apply_proposal(0, window, cx);
            assert!(w.reviews.busy());
            assert!(w.file_writes.operation_active());
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(vault.read("a.md".as_ref()).unwrap().as_deref(), Some("old"));
    assert_eq!(
        vault.read("b.md".as_ref()).unwrap().as_deref(),
        Some("external")
    );
    handle
        .update(cx, |w, window, cx| {
            assert!(!w.file_writes.operation_active());
            assert_eq!(w.reviews.proposals[0].status, Status::Incomplete);
            assert!(w.reviews.proposals[0].report.is_some());
            group.changes.changes[1].path = "c.md".into();
            w.reviews.proposals.push(Arc::new(group));
            w.apply_proposal(1, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(vault.read("a.md".as_ref()).unwrap().as_deref(), Some("new"));
    assert_eq!(
        vault.read("c.md".as_ref()).unwrap().as_deref(),
        Some("created")
    );
    handle
        .update(cx, |w, _, cx| {
            assert!(!w.reviews.busy());
            assert_eq!(w.reviews.proposals[1].status, Status::Written);
            w.vault = None;
            w.generation += 1;
            w.poll_reviews(cx);
            assert!(w.reviews.proposals.is_empty());
            w.vault = Some(vault);
            w.poll_reviews(cx);
            assert_eq!(w.reviews.proposals[1].status, Status::Written);
        })
        .unwrap();
}
