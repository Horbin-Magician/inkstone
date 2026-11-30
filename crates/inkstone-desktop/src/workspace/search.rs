//! Search focus, asynchronous query results, and pagination.

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(150);

struct SearchSnapshot {
    base: std::sync::Weak<Index>,
    revisions: Vec<(PathBuf, gpui::EntityId, u64)>,
    overlay: Option<Arc<Index>>,
    order: Option<(
        inkstone_core::file_order::SortBy,
        bool,
        inkstone_core::index::SearchOrder,
    )>,
}

struct NextPage {
    cursor: inkstone_core::index::SearchCursor,
    first: SearchHit,
}

#[derive(Default)]
pub(super) struct Jobs {
    snapshot: Option<SearchSnapshot>,
    next_page: Option<NextPage>,
    wait: Option<Task<()>>,
    open_after: Option<AnyWindowHandle>,
    cancellation: Option<Arc<AtomicBool>>,
}
impl Jobs {
    pub fn cancel(&mut self) {
        self.wait = None;
        self.open_after = None;
        if let Some(token) = self.cancellation.take() {
            token.store(true, Ordering::Release);
        }
    }
}
impl Drop for Jobs {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Workspace {
    pub(super) fn submit_search_result(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.read(cx).is_composing() {
            return;
        }
        if self.ui.search_loading {
            if self.search_jobs.wait.is_some() {
                self.run_search(cx);
            }
            if self.ui.search_loading {
                self.search_jobs.open_after = Some(window.window_handle());
            }
        } else {
            self.open_selected_result(window, cx);
        }
    }
    pub(super) fn schedule_search(&mut self, cx: &mut Context<Self>) {
        self.search_jobs.cancel();
        self.search_revision += 1;
        self.search_results.clear();
        self.ui.search_has_more = false;
        if self.search.read(cx).is_composing() {
            self.ui.search_loading = false;
            cx.notify();
            return;
        }
        if self.search.read(cx).value().trim().is_empty() {
            self.run_search(cx);
            return;
        }
        self.ui.search_loading = true;
        let generation = self.generation;
        self.search_jobs.wait = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DEBOUNCE).await;
            let _ = this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.run_search(cx);
                }
            });
        }));
        cx.notify();
    }

    pub(super) fn focus_search(
        &mut self,
        fulltext: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.fulltext && !self.ui.quick_open {
            self.ui.prefs.search_query = self.search.read(cx).value().to_string();
        }
        let value = if fulltext {
            self.ui.prefs.search_query.clone()
        } else {
            String::new()
        };
        self.focus_search_query(fulltext, value, window, cx);
    }
    pub(super) fn focus_search_query(
        &mut self,
        fulltext: bool,
        query: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.fulltext = fulltext;
        self.search
            .update(cx, |s, cx| s.set_value(query, window, cx));
        if fulltext {
            self.ui.focus_mode = false;
            self.ui.left_mode = 1;
            self.ui.prefs.left_open = true;
        }
        self.ui.quick_open = !fulltext;
        self.ui.selected = 0;
        self.command_open = false;
        self.ui.modal_scroll.set_offset(Point::default());
        self.search.update(cx, |state, cx| state.focus(window, cx));
        self.run_search(cx);
        cx.notify();
    }
    pub(super) fn close_quick_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ui.quick_open {
            return;
        }
        self.ui.quick_open = false;
        self.fulltext = true;
        let query = self.ui.prefs.search_query.clone();
        self.search
            .update(cx, |s, cx| s.set_value(query, window, cx));
        self.run_search(cx);
    }
    pub(super) fn run_search(&mut self, cx: &mut Context<Self>) {
        self.search_with_limit(false, cx);
    }
    fn search_with_limit(&mut self, load_more: bool, cx: &mut Context<Self>) {
        self.search_jobs.cancel();
        let mut next_page = self.search_jobs.next_page.take().filter(|_| load_more);
        self.ui.search_drafts_changed = false;
        let previous_error = std::mem::take(&mut self.ui.search_error);
        self.notifications.clear_matching(&previous_error);
        self.search_revision += 1;
        let revision = self.search_revision;
        let generation = self.generation;
        let query = self.search.read(cx).value().to_string();
        if self.fulltext && !self.ui.quick_open {
            if self.ui.search_group_query != query {
                self.ui.search_collapsed.clear();
                self.ui.search_group_query = query.clone();
                self.ui.search_group_scroll.set_offset(Point::default());
            }
            self.ui.prefs.search_query = query.clone();
        }
        let fulltext = self.fulltext;
        let case_sensitive = self.ui.prefs.search_case_sensitive;
        let sort_by = self.ui.prefs.search_sort_by;
        let descending = self.ui.prefs.search_descending;
        if fulltext && !self.ui.quick_open {
            let signature = (query.clone(), case_sensitive, sort_by, descending);
            if self.ui.search_signature.as_ref() != Some(&signature) {
                next_page = None;
                self.ui.search_signature = Some(signature);
                self.ui.search_limit = 200;
                self.ui.search_has_more = false;
            }
        }
        let limit = self.ui.search_limit;
        self.ui.search_loading = true;
        let parsed = if fulltext {
            match inkstone_core::search::Query::parse_with_case(&query, case_sensitive) {
                Ok(parsed) => Some(parsed),
                Err(error) => {
                    self.search_results.clear();
                    self.ui.search_loading = false;
                    self.ui.search_has_more = false;
                    self.ui.search_error = error.clone();
                    self.notifications.publish(error);
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let index = self.index.clone();
        let mut seen = std::collections::HashSet::new();
        let documents: Vec<_> = self
            .tabs
            .iter()
            .filter(|t| t.preview.is_none() && !t.path.as_os_str().is_empty())
            .filter(|t| seen.insert(t.save.editor.entity_id()))
            .filter(|t| !t.save.editor.read(cx).is_composing())
            .collect();
        let revisions = documents
            .iter()
            .map(|t| {
                (
                    t.path.clone(),
                    t.save.editor.entity_id(),
                    t.save.editor.read(cx).text_revision(),
                )
            })
            .collect();
        let base = Arc::downgrade(&index);
        let cached = self
            .search_jobs
            .snapshot
            .as_ref()
            .filter(|s| s.base.ptr_eq(&base) && s.revisions == revisions);
        let overlay = cached.and_then(|s| s.overlay.clone());
        let mut order = cached
            .and_then(|s| s.order.clone())
            .filter(|(by, desc, _)| (*by, *desc) == (sort_by, descending));
        let drafts = if cached.is_none() {
            next_page = None;
            documents
                .into_iter()
                .map(|t| (t.path.clone(), t.save.text_snapshot(cx)))
                .collect()
        } else {
            std::collections::BTreeMap::new()
        };
        let append = next_page.is_some();
        let displayed = if append { self.search_results.len() } else { 0 };
        let active = self
            .active
            .and_then(|i| self.tabs.get(i))
            .map(|t| t.path.clone());
        let token = Arc::new(AtomicBool::new(false));
        self.search_jobs.cancellation = Some(token.clone());
        let task = cx.background_executor().spawn(async move {
            let cancelled = || token.load(Ordering::Acquire);
            if cancelled() {
                return None;
            }
            let mut changes = drafts
                .into_iter()
                .take_while(|_| !cancelled())
                .filter(|(path, text)| {
                    index
                        .notes
                        .get(path)
                        .is_none_or(|n| n.text.as_str() != text.as_ref())
                })
                .peekable();
            let overlay = if changes.peek().is_some() {
                let mut updated = (*index).clone();
                updated.update_many(changes.map(|(path, text)| (path, text.to_string())));
                Some(Arc::new(updated))
            } else {
                overlay
            };
            let index = overlay.as_ref().unwrap_or(&index);
            if cancelled() {
                return None;
            }
            let backlinks = active.map(|p| index.backlinks(&p)).unwrap_or_default();
            let mut continuation = None;
            let hits = if query.trim().is_empty() {
                vec![]
            } else if let Some(parsed) = parsed {
                let _span = inkstone_core::performance::span(
                    inkstone_core::performance::Stage::FulltextSearch,
                );
                let (mut cursor, mut hits) = match next_page {
                    Some(page) => (page.cursor, vec![page.first]),
                    None => {
                        let cursor = if let Some((_, _, sorted)) = &order {
                            sorted.cursor(parsed)
                        } else {
                            let cursor = index
                                .search_cursor(parsed, sort_by, descending, limit, cancelled)?;
                            order = cursor
                                .complete_order()
                                .map(|sorted| (sort_by, descending, sorted));
                            cursor
                        };
                        (cursor, vec![])
                    }
                };
                let needed = limit.saturating_sub(displayed);
                hits.extend(cursor.next_hits(
                    needed.saturating_add(1).saturating_sub(hits.len()),
                    cancelled,
                )?);
                if hits.len() > needed {
                    continuation = hits.pop().map(|first| NextPage { cursor, first });
                }
                hits
            } else {
                index.filenames_cancellable(&query, cancelled)?
            };
            let snapshot = SearchSnapshot {
                base,
                revisions,
                overlay,
                order,
            };
            (!cancelled()).then_some((hits, backlinks, continuation, snapshot))
        });
        cx.spawn(async move |this, cx| {
            let Some((hits, backlinks, continuation, snapshot)) = task.await else {
                return;
            };
            let open = this
                .update(cx, |this, cx| {
                    if this.search_revision == revision && this.generation == generation {
                        this.search_jobs.snapshot = Some(snapshot);
                        this.ui.search_has_more = continuation.is_some();
                        this.search_jobs.next_page = continuation;
                        if append {
                            this.search_results.extend(hits);
                        } else {
                            this.search_results = hits;
                        }
                        this.ui.search_loading = false;
                        if this.backlinks != backlinks {
                            this.backlink_scroll.scroll_to_item(0, ScrollStrategy::Top);
                        }
                        this.backlinks = backlinks;
                        cx.notify();
                        return this.search_jobs.open_after.take();
                    }
                    None
                })
                .ok()
                .flatten();
            if let Some(window) = open {
                let _ = cx.update_window(window, |_, window, cx| {
                    this.update(cx, |this, cx| this.open_selected_result(window, cx))
                });
            }
        })
        .detach();
    }
    pub(super) fn load_more_search(&mut self, cx: &mut Context<Self>) {
        if !self.fulltext
            || self.ui.quick_open
            || self.ui.search_loading
            || !self.ui.search_has_more
        {
            return;
        }
        self.ui.search_limit = self.ui.search_limit.saturating_add(200);
        self.search_with_limit(true, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    #[gpui::test]
    fn blank_tabs_do_not_create_search_results(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| {
                Arc::make_mut(&mut w.index).update("note.md".into(), "saved text".into());
                w.add_tab(
                    "note.md".into(),
                    Some("draft text".into()),
                    false,
                    window,
                    cx,
                );
                w.new_blank(window, cx);
                w.fulltext = true;
                w.search
                    .update(cx, |s, cx| s.set_value("-absent", window, cx));
                w.run_search(cx);
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, _, _| {
                assert_eq!(w.search_results.len(), 1);
                assert_eq!(w.search_results[0].path, PathBuf::from("note.md"));
                assert_eq!(w.search_results[0].excerpt, "draft text");
                assert_eq!(w.index.notes[&PathBuf::from("note.md")].text, "saved text");
            })
            .unwrap();
    }

    #[gpui::test]
    fn search_reuses_drafts_and_invalidates_pages_on_document_or_disk_changes(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| {
                Arc::make_mut(&mut w.index).update("draft.md".into(), "saved".into());
                w.add_tab(
                    "draft.md".into(),
                    Some("hit draft\n".repeat(420)),
                    false,
                    window,
                    cx,
                );
                w.fulltext = true;
                w.search
                    .update(cx, |s, cx| s.set_value("draft", window, cx));
                w.run_search(cx);
            })
            .unwrap();
        cx.run_until_parked();
        let overlay = handle
            .update(cx, |w, window, cx| {
                let overlay = w
                    .search_jobs
                    .snapshot
                    .as_ref()
                    .unwrap()
                    .overlay
                    .clone()
                    .unwrap();
                w.search.update(cx, |s, cx| s.set_value("hit", window, cx));
                w.run_search(cx);
                overlay
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                assert!(Arc::ptr_eq(
                    &overlay,
                    w.search_jobs
                        .snapshot
                        .as_ref()
                        .unwrap()
                        .overlay
                        .as_ref()
                        .unwrap()
                ));
                w.tabs[0].save.editor.update(cx, |editor, cx| {
                    editor.replace_all("hit revised\n".repeat(420), window, cx);
                });
                w.load_more_search(cx);
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, _, cx| {
                assert_eq!(w.search_results.len(), 400);
                assert!(
                    w.search_results
                        .iter()
                        .all(|hit| hit.excerpt.contains("revised"))
                );
                Arc::make_mut(&mut w.index).update("a.md".into(), "hit external".into());
                w.load_more_search(cx);
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, _, _| {
                assert_eq!(w.search_results.len(), 421);
                assert_eq!(w.search_results[0].excerpt, "hit external");
                assert!(!w.ui.search_has_more);
            })
            .unwrap();
    }

    #[gpui::test]
    fn typing_debounces_latest_query_cancels_old_work_and_clears_immediately(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let handle = cx.add_window(Workspace::new);
        let old = handle
            .update(cx, |w, window, cx| {
                Arc::make_mut(&mut w.index).update("old.md".into(), "old text".into());
                Arc::make_mut(&mut w.index).update("latest.md".into(), "latest 中文😀".into());
                w.fulltext = true;
                w.search.update(cx, |s, cx| s.set_value("old", window, cx));
                w.run_search(cx);
                let old = w.search_jobs.cancellation.clone().unwrap();
                w.search.update(cx, |s, cx| {
                    s.set_value("lat", window, cx);
                    cx.emit(InputEvent::Change);
                });
                old
            })
            .unwrap();
        cx.run_until_parked();
        assert!(old.load(Ordering::Acquire));
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                assert!(w.search_results.is_empty());
                assert!(
                    w.search_jobs.cancellation.is_none(),
                    "no worker starts during debounce"
                );
                w.search.update(cx, |s, cx| {
                    s.set_value("latest", window, cx);
                    cx.emit(InputEvent::Change);
                });
            })
            .unwrap();
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        handle
            .update(cx, |w, _, _| {
                assert!(w.search_results.is_empty());
                assert!(w.ui.search_loading);
                assert!(w.search_jobs.cancellation.is_none());
            })
            .unwrap();
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                assert_eq!(w.search_results.len(), 1);
                assert_eq!(w.search_results[0].path, PathBuf::from("latest.md"));
                assert!(!w.ui.search_loading);
                w.search.update(cx, |s, cx| {
                    s.set_value("", window, cx);
                    cx.emit(InputEvent::Change);
                });
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, _, _| {
                assert!(w.search_results.is_empty());
                assert!(!w.ui.search_loading);
                assert!(w.search_jobs.wait.is_none());
            })
            .unwrap();
    }
    #[gpui::test]
    fn quick_picker_enter_opens_the_latest_query_during_debounce(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("notes.md"), "notes").unwrap();
        std::fs::write(root.path().join("target.md"), "target").unwrap();
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| {
                w.load_vault(root.path().into(), window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| w.focus_search(false, window, cx))
            .unwrap();
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        handle
            .update(&mut visual, |w, window, cx| {
                w.search.update(cx, |s, cx| {
                    s.set_value("targ", window, cx);
                    cx.emit(InputEvent::Change);
                });
            })
            .unwrap();
        visual.run_until_parked();
        handle
            .update(&mut visual, |w, _, _| assert!(w.search_jobs.wait.is_some()))
            .unwrap();
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();
        handle
            .update(&mut visual, |w, _, _| {
                assert_eq!(w.tabs[w.active.unwrap()].path, PathBuf::from("target.md"));
                assert!(!w.ui.quick_open);
            })
            .unwrap();
    }

    #[gpui::test]
    fn enter_flushes_debounce_but_new_input_cancels_pending_open(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let root = std::env::temp_dir().join(format!(
            "inkstone-search-enter-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("vault")).unwrap();
        std::fs::write(root.join("vault/latest.md"), "latest").unwrap();
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| {
                w.vault = Some(Vault::open(root.join("vault"), root.join("recovery")).unwrap());
                Arc::make_mut(&mut w.index).update("latest.md".into(), "latest".into());
                w.fulltext = true;
                w.search
                    .update(cx, |s, cx| s.set_value("latest", window, cx));
                w.schedule_search(cx);
                w.submit_search_result(window, cx);
                assert!(w.search_jobs.wait.is_none());
                assert!(w.search_jobs.open_after.is_some());
                w.search
                    .update(cx, |s, cx| s.set_value("missing", window, cx));
                w.schedule_search(cx);
                assert!(w.search_jobs.open_after.is_none());
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                assert!(w.tabs.is_empty());
                w.search
                    .update(cx, |s, cx| s.set_value("latest", window, cx));
                w.schedule_search(cx);
                w.submit_search_result(window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, _, _| {
                assert_eq!(w.tabs.len(), 1);
                assert_eq!(w.tabs[0].path, PathBuf::from("latest.md"));
            })
            .unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
}
