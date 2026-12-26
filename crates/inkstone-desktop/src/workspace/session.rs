//! Vault selection, loading, and startup restoration.

use super::*;

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        #[cfg(windows)]
        crate::windows_frame::install(window);
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("新笔记名称.md"));
        let tree = cx.new(|cx| TreeState::new(cx));
        let tree_subscription = cx.subscribe(
            &tree,
            |this, _, event: &gpui_component::tree::TreeEvent, _| {
                use gpui_component::tree::TreeEvent;
                match event {
                    TreeEvent::Expanded(id) => {
                        let path = PathBuf::from(id.as_ref());
                        if !this.ui.prefs.expanded_folders.contains(&path) {
                            this.ui.prefs.expanded_folders.push(path);
                        }
                    }
                    TreeEvent::Collapsed(id) => this
                        .ui
                        .prefs
                        .expanded_folders
                        .retain(|p| p != std::path::Path::new(id.as_ref())),
                }
            },
        );
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("搜索文件名 / 全文"));
        let name_subscription = cx.subscribe_in(&name, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::Blur)
                && this.ui.tree_name.is_some()
                && this.name.read(cx).value().trim().is_empty()
            {
                this.cancel_tree_name(cx);
            } else if matches!(event, InputEvent::PressEnter { .. })
                || (matches!(event, InputEvent::Blur) && this.ui.tree_name.is_some())
            {
                this.submit_name(window, cx);
            }
        });
        let search_subscription = cx.subscribe_in(&search, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                this.ui.selected = 0;
                this.ui.search_collapsed.clear();
                this.ui.modal_scroll.set_offset(Point::default());
                this.schedule_search(cx);
            }
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit_search_result(window, cx);
            }
        });
        let timer = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                if this
                    .update_in(cx, |this, window, cx| {
                        if this.activity_trace.is_some() {
                            let focused = this.current_pane().is_some_and(|pane| {
                                pane.read(cx)
                                    .editor
                                    .read(cx)
                                    .focus_handle(cx)
                                    .is_focused(window)
                            });
                            let counts = this
                                .current_pane()
                                .and_then(|pane| pane.read(cx).activity_counts());
                            let keep = this.activity_trace.as_mut().unwrap().record(
                                window.is_window_active(),
                                focused,
                                this.loading,
                                counts,
                            );
                            if !keep {
                                this.activity_trace = None;
                            }
                        }
                        this.tick(window, cx)
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        let weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |this, cx| this.request_window_close(window, cx))
                .unwrap_or(true)
        });
        let task = cx.background_executor().spawn(async move {
            if cfg!(test) {
                return None;
            }
            std::env::args_os().nth(1).map(PathBuf::from).or_else(|| {
                std::fs::read_to_string(app_dir().join("recent.txt"))
                    .ok()
                    .map(PathBuf::from)
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let root = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.finish_startup(root, window, cx);
            });
        })
        .detach();
        let ui = ui::UiState::new(window, cx);
        Self {
            reviews: Default::default(),
            sharing: sharing::State::new(window, cx),
            updates: Default::default(),
            activity_trace: activity_trace::ActivityTrace::from_env(),
            settings_save: Default::default(),
            file_writes: Default::default(),
            file_history: Default::default(),
            background_tasks: Default::default(),
            ui,
            #[cfg(target_os = "macos")]
            quit_requested: false,
            views: Default::default(),
            vault: None,
            standalone: false,
            files: vec![],
            tabs: vec![],
            active: None,
            next_id: 0,
            generation: 0,
            navigation_generation: 0,
            name,
            notifications: Default::default(),
            loading: false,
            startup_pending: true,
            _timer: timer,
            watcher: None,
            watch_events: None,
            refresh_requested: false,
            refreshing: false,
            recoveries: vec![],
            recoveries_loading: false,
            folder_metadata: Default::default(),
            index: Arc::new(Index::default()),
            link_paths: Default::default(),
            link_paths_key: None,
            search,
            search_results: vec![],
            search_revision: 0,
            search_jobs: Default::default(),
            fulltext: false,
            _search_subscription: search_subscription,
            _name_subscription: name_subscription,
            _tree_subscription: tree_subscription,
            pending_jump: None,
            pending_navigation: None,
            backlinks: vec![],
            backlink_scroll: UniformListScrollHandle::new(),
            tree,
            tree_files: vec![],
            command_open: false,
            changed_paths: Default::default(),
            known_writes: Default::default(),
            rescan: false,
            structure_changed: false,
            folder_revision: 0,
        }
    }
    pub(super) fn finish_startup(
        &mut self,
        root: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A manual open may have already superseded the recent-vault lookup.
        if !std::mem::take(&mut self.startup_pending) {
            return;
        }
        if let Some(root) = root {
            self.load_vault(root, window, cx);
        }
        cx.notify();
    }

    pub(super) fn choose_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_writes.pending() > 0
            || self
                .tabs
                .iter()
                .any(|t| t.save.persistence.is_dirty() || t.save.persistence.is_saving())
        {
            self.notifications
                .publish("请先保存当前笔记，再切换笔记库。".into());
            cx.notify();
            return;
        }
        let generation = self.generation;
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("打开 Markdown 笔记库".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = dialog
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result.map_err(|error| error.to_string()))
                .map(|paths| paths.and_then(|paths| paths.into_iter().next()));
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(root) = this.accept_vault_selection(generation, result, cx) {
                    this.load_vault(root, window, cx);
                }
            });
        })
        .detach();
    }
    pub(super) fn accept_vault_selection(
        &mut self,
        generation: u64,
        result: Result<Option<PathBuf>, String>,
        cx: &mut Context<Self>,
    ) -> Option<PathBuf> {
        if self.generation != generation {
            return None;
        }
        match result {
            Ok(path) => path,
            Err(error) => {
                self.notifications
                    .publish(format!("无法选择笔记库目录：{error}"));
                cx.notify();
                None
            }
        }
    }

    pub(super) fn load_vault(
        &mut self,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_writes.pending() > 0
            || self.ui.backup.pending.is_some()
            || self
                .tabs
                .iter()
                .any(|t| t.save.persistence.is_dirty() || t.save.persistence.is_saving())
        {
            self.notifications
                .publish("当前仍有未保存内容，已取消切换笔记库。".into());
            cx.notify();
            return;
        }
        self.close_review_panels(window, cx);
        self.cancel_queued_sync();
        inkstone_core::startup_trace::mark("load_requested");
        self.startup_pending = false;
        self.loading = true;
        self.recoveries_loading = false;
        self.search_jobs = Default::default();
        self.cancel_tree_name(cx);
        self.leave_folder_list(cx);
        self.ui.tree_active = None;
        self.background_tasks.reset();
        self.ui.pdf_download_notice = false;
        // Revoke before loading, including if the switch subsequently fails.
        self.sharing = sharing::State::new(window, cx);
        self.generation += 1;
        // Pending navigation belongs to the old vault, even if the new one has
        // the same relative paths or the load eventually fails.
        self.pending_jump = None;
        self.pending_navigation = None;
        self.ui.pending_command = None;
        if self.refreshing {
            // Its completion now belongs to the old generation. Retry against the
            // retained vault if this load fails; success resets the refresh queue.
            self.refreshing = false;
            self.refresh_requested = true;
            self.rescan = true;
        }
        // The old picker callback is now stale, even if loading this vault fails.
        self.ui.exporting = false;
        self.ui.backup.cancel_pending_reads();
        let generation = self.generation;
        let task = cx.background_executor().spawn(async move {
            inkstone_core::startup_trace::mark("background_started");
            let vault = Vault::open(root, app_dir().join("recovery"))?;
            let (sender, receiver) = std::sync::mpsc::channel();
            let mut watcher = notify::recommended_watcher(move |event| {
                let _ = sender.send(event);
            })
            .map_err(|e| VaultError::Io(std::io::Error::other(e)))?;
            watcher
                .watch(&vault.root, RecursiveMode::Recursive)
                .map_err(|e| VaultError::Io(std::io::Error::other(e)))?;
            inkstone_core::startup_trace::mark("watcher_ready");
            let (mut prefs, mut preference_warning) =
                inkstone_core::preferences::Preferences::load_with_warning(
                    &vault.root.join(".inkstone-workspace.json"),
                );
            ratings::migrate(&vault, &mut prefs, &mut preference_warning);
            let cache_path = Index::cache_path(&vault, &app_dir().join("index-cache"));
            let (index, folders) = Index::load_cached(&vault, &cache_path)?;
            inkstone_core::startup_trace::mark("index_ready");
            let files = index.note_paths();
            inkstone_core::startup_trace::mark("folders_ready");
            let cloud_secret = crate::workspace::webdav_secret::load(&prefs.webdav, &vault.root)
                .map_err(|error| error.to_string());
            inkstone_core::startup_trace::mark("preferences_read");
            let restored: Vec<_> = prefs
                .open_paths
                .iter()
                .enumerate()
                .filter_map(|(saved_index, path)| {
                    if path.as_os_str().is_empty() {
                        return Some((saved_index, path.clone(), String::new()));
                    }
                    if is_pdf(path) && vault.file_path(path).is_err() {
                        return None;
                    }
                    if is_pdf(path) || image_preview::source(Some(&vault), path).is_some() {
                        return Some((saved_index, path.clone(), String::new()));
                    }
                    vault
                        .read(path)
                        .ok()
                        .flatten()
                        .map(|text| (saved_index, path.clone(), text))
                })
                .collect();
            inkstone_core::startup_trace::mark("restored_texts_read");
            Ok::<_, VaultError>((
                vault,
                files,
                watcher,
                receiver,
                index,
                folders,
                (prefs, preference_warning, cloud_secret),
                restored,
            ))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading = false;
                if this.file_writes.pending() > 0
                    || this
                        .tabs
                        .iter()
                        .any(|t| t.save.persistence.is_dirty() || t.save.persistence.is_saving())
                {
                    this.run_search(cx);
                    this.notifications
                        .publish("读取期间产生了新编辑，已保留当前笔记库。".into());
                    cx.notify();
                    return;
                }
                inkstone_core::startup_trace::mark("ui_apply_started");
                match result {
                    Ok((vault, files, watcher, receiver, index, folders, prefs, restored)) => {
                        this.file_history = Default::default();
                        this.standalone = false;
                        let (prefs, preference_warning, cloud_secret) = prefs;
                        this.ui.folders = folders;
                        let restore_active = prefs.active_path.clone();
                        let restore_active_index = prefs.active_tab_index;
                        this.ui.prefs = prefs;
                        this.ui.font_size_slider.update(cx, |slider, cx| {
                            slider.set_value(this.ui.prefs.font_size, window, cx);
                        });
                        this.ui.tab_width.update(cx, |slider, cx| {
                            slider.set_value(this.ui.prefs.tab_size as f32, window, cx);
                        });
                        this.ui.left_mode = this.ui.prefs.left_panel;
                        this.ui.right_mode = this.ui.prefs.right_panel;
                        this.ui.search_collapsed.clear();
                        this.ui.search_signature = None;
                        this.fulltext = this.ui.left_mode == 1;
                        this.search.update(cx, |s, cx| {
                            s.set_value(this.ui.prefs.search_query.clone(), window, cx)
                        });
                        this.ui.link_update = None;
                        this.close_review_panels(window, cx);
                        this.ui.backup = Default::default();
                        this.settings_save.reset();
                        this.ui.discard_workspace_on_close = false;
                        this.ui.prefs.light =
                            this.ui.prefs.theme.is_light(Self::system_light(window));
                        ui::apply_theme(this.ui.prefs.light, cx);
                        this.apply_font_preferences(cx);
                        this.sync_font_selects(window, cx);
                        this.ui.closed.clear();
                        this.ui.close_pending.clear();
                        this.ui.window_close_requested = false;
                        this.vault = Some(vault);
                        this.poll_reviews(cx);
                        // Sync history belongs to the newly installed vault.
                        this.apply_cloud_secret(Some(cloud_secret), window, cx);
                        this.watcher = Some(watcher);
                        this.watch_events = Some(receiver);
                        this.recoveries.clear();
                        this.index = Arc::new(index);
                        let cached_index = this.index.clone();
                        let maintenance_vault = this.vault.as_ref().unwrap().clone();
                        cx.background_executor()
                            .spawn(async move {
                                let path = Index::cache_path(
                                    &maintenance_vault,
                                    &app_dir().join("index-cache"),
                                );
                                inkstone_core::startup_trace::mark("maintenance_started");
                                let _ = cached_index.save_cache(&maintenance_vault, &path);
                                inkstone_core::startup_trace::mark("cache_written");
                                let _ = maintenance_vault.cleanup_history();
                                inkstone_core::startup_trace::mark("history_cleaned");
                            })
                            .detach();
                        inkstone_core::startup_trace::mark("ui_preferences_ready");
                        this.sync_index_ui(cx);
                        inkstone_core::startup_trace::mark("tree_ready");
                        this.refreshing = false;
                        this.refresh_requested = false;
                        this.changed_paths.clear();
                        this.known_writes.clear();
                        this.rescan = false;
                        this.structure_changed = false;
                        this.files = files;
                        this.views = Default::default();
                        this.tabs.clear();
                        this.active = None;
                        this.notifications
                            .publish(preference_warning.unwrap_or_default());
                        this.loading = true;
                        let mut restored_active = None;
                        let saved_views = this.ui.prefs.views.clone();
                        let mut used_views = std::collections::HashSet::new();
                        let mut view_restores = Vec::new();
                        let mut restored_slots = vec![None; this.ui.prefs.open_paths.len()];
                        inkstone_core::startup_trace::mark("tabs_restore_started");
                        for (saved_index, path, text) in restored {
                            let view_index = saved_views
                                .get(saved_index)
                                .filter(|view| {
                                    view.path == path && !used_views.contains(&saved_index)
                                })
                                .map(|_| saved_index)
                                .or_else(|| {
                                    saved_views
                                        .iter()
                                        .enumerate()
                                        .find(|(index, view)| {
                                            view.path == path && !used_views.contains(index)
                                        })
                                        .map(|(index, _)| index)
                                });
                            this.add_tab(path, Some(text), false, window, cx);
                            restored_slots[saved_index] = this.active;
                            if let Some(view_index) = view_index {
                                used_views.insert(view_index);
                                if let Some(tab) =
                                    this.active.and_then(|index| this.tabs.get(index))
                                {
                                    view_restores.push((tab.id, tab.pane.clone(), view_index));
                                }
                            }
                            if Some(saved_index) == restore_active_index {
                                restored_active = this.active;
                            }
                        }
                        inkstone_core::startup_trace::mark("tabs_created");
                        // Set shared preferences once, before per-view mode,
                        // selection and scroll restoration override the defaults.
                        this.apply_editor_preferences(window, cx);
                        for (id, pane, view_index) in view_restores {
                            if let Some(tab) = this.tabs.iter_mut().find(|tab| tab.id == id) {
                                tab.pinned = saved_views[view_index].pinned.unwrap_or(tab.pinned);
                            }
                            Self::restore_view_state(&pane, &saved_views[view_index], cx);
                        }
                        this.ui.prefs.main_tab_index = this
                            .ui
                            .prefs
                            .main_tab_index
                            .and_then(|index| restored_slots.get(index).copied().flatten());
                        this.ui.prefs.split_source_tab_index = this
                            .ui
                            .prefs
                            .split_source_tab_index
                            .and_then(|index| restored_slots.get(index).copied().flatten());
                        this.loading = false;
                        if let Some(i) = restored_active.or_else(|| {
                            restore_active.and_then(|p| this.tabs.iter().position(|t| t.path == p))
                        }) {
                            this.activate_tab(i, window, cx);
                        } else if this.tabs.is_empty()
                            && let Some(path) = this.files.first().cloned()
                        {
                            this.open_note(path, window, cx);
                        }
                        this.restore_split(window, cx);
                        // Search snapshots include open documents. Only collect them
                        // after replacing the previous vault's tabs, including when
                        // the new vault is empty and no tab activation runs a search.
                        this.run_search(cx);
                        recent_vault::remember(this.vault.as_ref().unwrap().root.clone(), cx);
                        inkstone_core::startup_trace::mark("ui_loaded");
                        this.load_startup_recoveries(cx);
                        if inkstone_core::startup_trace::enabled() {
                            cx.on_next_frame(window, |_, window, cx| {
                                cx.on_next_frame(window, |_, _, _| {
                                    inkstone_core::startup_trace::mark("loaded_frame_boundary");
                                });
                                cx.notify();
                            });
                        }
                    }
                    Err(error) => {
                        this.run_search(cx);
                        this.notifications.publish(error.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn load_startup_recoveries(&mut self, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        self.recoveries_loading = true;
        let generation = self.generation;
        let request = self.ui.recovery_refresh;
        let task = cx
            .background_executor()
            .spawn(async move { vault.recovery_summaries() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.finish_startup_recoveries(generation, request, result, cx);
            });
        })
        .detach();
    }

    fn finish_startup_recoveries(
        &mut self,
        generation: u64,
        request: u64,
        result: Result<Vec<RecoverySummary>, VaultError>,
        cx: &mut Context<Self>,
    ) {
        // Switching vaults or opening/refreshing the recovery hub supersedes
        // this startup snapshot. It must not replace a newer user-requested list.
        if self.generation != generation || self.ui.recovery_refresh != request {
            return;
        }
        self.recoveries_loading = false;
        inkstone_core::startup_trace::mark("recovery_ready");
        match result {
            Ok(entries) => {
                self.recoveries = entries;
                if !self.recoveries.is_empty() {
                    self.notifications.append(&format!(
                        " 检测到 {} 条未保存草稿，可在命令面板的“文件恢复”中比较、恢复副本或放弃。",
                        self.recoveries.len()
                    ));
                }
            }
            Err(error) => self
                .notifications
                .append(&format!(" 无法读取草稿恢复目录：{error}")),
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[gpui::test]
    fn vault_picker_reports_errors_but_ignores_cancelled_and_stale_results(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let handle = cx.add_window(Workspace::new);
        cx.run_until_parked();
        handle
            .update(cx, |w, _, cx| {
                let generation = w.generation;
                assert!(
                    w.accept_vault_selection(generation, Err("选择器不可用".into()), cx)
                        .is_none()
                );
                assert_eq!(w.notifications.text(), "无法选择笔记库目录：选择器不可用");
                w.notifications.publish("keep current message".into());
                assert!(w.accept_vault_selection(generation, Ok(None), cx).is_none());
                let selected = PathBuf::from("selected vault");
                assert_eq!(
                    w.accept_vault_selection(generation, Ok(Some(selected.clone())), cx),
                    Some(selected.clone())
                );
                w.generation += 1;
                assert!(
                    w.accept_vault_selection(generation, Err("old failure".into()), cx)
                        .is_none()
                );
                assert!(
                    w.accept_vault_selection(generation, Ok(Some(selected)), cx)
                        .is_none()
                );
                assert_eq!(w.notifications.text(), "keep current message");
                assert!(w.vault.is_none());
                assert_eq!(w.file_writes.pending(), 0);
            })
            .unwrap();
    }

    #[gpui::test]
    fn vault_switch_discards_pending_link_jump_from_previous_vault(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let root = std::env::temp_dir().join(format!(
            "inkstone-switch-jump-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("old")).unwrap();
        std::fs::create_dir(root.join("new")).unwrap();
        std::fs::write(root.join("old/source.md"), "source").unwrap();
        std::fs::write(root.join("old/target.md"), "prefix\n\n# Target\n").unwrap();
        std::fs::write(
            root.join("new/target.md"),
            "different document in the new vault",
        )
        .unwrap();
        let vault = Vault::open(root.join("old"), root.join("recovery")).unwrap();
        let handle = cx.add_window(Workspace::new);
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                w.index = Arc::new(Index::build(&vault).unwrap());
                w.vault = Some(vault);
                w.add_tab("source.md".into(), Some("source".into()), false, window, cx);
                w.follow_link(
                    "source.md".into(),
                    "target#Target".into(),
                    false,
                    window,
                    cx,
                );
                assert!(w.pending_jump.is_some());
                w.load_vault(root.join("new"), window, cx);
                assert!(w.pending_jump.is_none());
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                assert_eq!(
                    w.vault.as_ref().unwrap().root,
                    std::fs::canonicalize(root.join("new")).unwrap()
                );
                assert_eq!(w.tabs[w.active.unwrap()].path, PathBuf::from("target.md"));
                assert_eq!(
                    w.current_pane()
                        .unwrap()
                        .read(cx)
                        .editor
                        .read(cx)
                        .selected_range()
                        .start,
                    0
                );
                window.remove_window();
            })
            .unwrap();
        cx.run_until_parked();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui::test]
    fn failed_vault_load_restarts_the_cancelled_search(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let root = std::env::temp_dir().join(format!(
            "inkstone-search-load-failure-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("vault")).unwrap();
        std::fs::create_dir_all(root.join("other")).unwrap();
        std::fs::write(root.join("vault/source.md"), "unique current content").unwrap();
        let handle = cx.add_window(Workspace::new);
        handle
            .update(cx, |w, window, cx| {
                w.load_vault(root.join("vault"), window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                w.fulltext = true;
                w.search
                    .update(cx, |s, cx| s.set_value("unique", window, cx));
                w.schedule_search(cx);
                assert!(w.ui.search_loading);
                w.load_vault(root.join("missing"), window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                assert!(!w.loading);
                assert!(!w.ui.search_loading);
                assert_eq!(w.search_results.len(), 1);
                assert_eq!(w.search_results[0].path, PathBuf::from("source.md"));
                assert_eq!(
                    w.vault.as_ref().unwrap().root,
                    std::fs::canonicalize(root.join("vault")).unwrap()
                );
                w.add_tab(
                    "source.md".into(),
                    Some("unique current content".into()),
                    false,
                    window,
                    cx,
                );
                w.schedule_search(cx);
                w.load_vault(root.join("other"), window, cx);
                w.tabs[0].save.editor.update(cx, |s, cx| {
                    s.replace_all("unique fresh draft", window, cx);
                });
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, _, cx| {
                assert!(!w.loading);
                assert!(!w.ui.search_loading);
                assert_eq!(w.search_results.len(), 1);
                assert_eq!(w.search_results[0].path, PathBuf::from("source.md"));
                assert_eq!(
                    w.tabs[0].save.editor.read(cx).value().as_ref(),
                    "unique fresh draft"
                );
                assert_eq!(
                    w.vault.as_ref().unwrap().root,
                    std::fs::canonicalize(root.join("vault")).unwrap()
                );
                assert!(w.notifications.text().contains("读取期间产生了新编辑"));
                w.watcher = None;
                w.watch_events = None;
            })
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("vault/source.md")).unwrap(),
            "unique current content"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui::test]
    fn restored_tabs_search_only_after_the_batch_is_ready(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let root = std::env::temp_dir().join(format!(
            "inkstone-restore-search-batch-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let paths: Vec<PathBuf> = (0..16).map(|i| format!("note-{i}.md").into()).collect();
        for path in &paths {
            std::fs::write(root.join(path), "batch-search-token").unwrap();
        }
        inkstone_core::preferences::Preferences {
            left_panel: 1,
            search_query: "batch-search-token".into(),
            open_paths: paths.clone(),
            active_tab_index: Some(5),
            ..Default::default()
        }
        .save(&root.join(".inkstone-workspace.json"))
        .unwrap();
        let handle = cx.add_window(Workspace::new);
        cx.run_until_parked();
        let revision = handle
            .update(cx, |w, window, cx| {
                let revision = w.search_revision;
                w.load_vault(root.clone(), window, cx);
                revision
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, _| {
                assert!(!w.loading);
                assert_eq!(w.tabs.len(), paths.len());
                assert_eq!(w.active, Some(5));
                assert_eq!(w.search_results.len(), paths.len());
                assert!(!w.ui.search_loading);
                assert!(
                    w.search_revision - revision <= 4,
                    "restoring tabs spawned {} search revisions",
                    w.search_revision - revision
                );
                window.remove_window();
            })
            .unwrap();
        cx.run_until_parked();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui::test]
    fn switching_to_empty_vault_does_not_search_previous_documents(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let root = std::env::temp_dir().join(format!(
            "inkstone-empty-vault-search-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        inkstone_core::preferences::Preferences {
            left_panel: 1,
            search_query: "previous-vault-only".into(),
            ..Default::default()
        }
        .save(&root.join(".inkstone-workspace.json"))
        .unwrap();
        let handle = cx.add_window(Workspace::new);
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                w.add_tab(
                    "old.md".into(),
                    Some("previous-vault-only".into()),
                    false,
                    window,
                    cx,
                );
                w.load_vault(root.clone(), window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                assert!(!w.loading);
                assert!(w.tabs.is_empty());
                assert!(w.index.notes.is_empty());
                assert_eq!(w.search.read(cx).value(), "previous-vault-only");
                assert!(!w.ui.search_loading);
                assert!(
                    w.search_results.is_empty(),
                    "old documents leaked into new vault search"
                );
                assert!(w.backlinks.is_empty());
                window.remove_window();
            })
            .unwrap();
        cx.run_until_parked();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui::test]
    fn startup_recovery_results_are_scoped_and_errors_keep_notes_usable(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let handle = cx.add_window(Workspace::new);
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| {
                w.add_tab(
                    "note.md".into(),
                    Some("saved text".into()),
                    false,
                    window,
                    cx,
                );
                w.generation = 5;
                w.ui.recovery_refresh = 7;
                w.recoveries_loading = true;
                let entries = || {
                    vec![RecoverySummary {
                        journal: "draft.json".into(),
                        relative: "note.md".into(),
                        modified: std::time::UNIX_EPOCH,
                        bytes: 123,
                    }]
                };
                w.finish_startup_recoveries(4, 7, Ok(entries()), cx);
                w.finish_startup_recoveries(5, 6, Ok(entries()), cx);
                assert!(w.recoveries.is_empty());
                assert!(w.recoveries_loading);
                w.finish_startup_recoveries(5, 7, Ok(entries()), cx);
                assert_eq!(w.recoveries.len(), 1);
                assert!(!w.recoveries_loading);
                assert!(w.notifications.text().contains("1 条未保存草稿"));
                w.recoveries_loading = true;
                w.finish_startup_recoveries(
                    5,
                    7,
                    Err(VaultError::Io(std::io::Error::other(
                        "test recovery read failure",
                    ))),
                    cx,
                );
                assert!(!w.loading);
                assert!(!w.recoveries_loading);
                assert_eq!(w.recoveries.len(), 1);
                assert!(w.notifications.text().contains("无法读取草稿恢复目录"));
                let pane = w.tabs[0].pane.clone();
                pane.update(cx, |pane, cx| {
                    pane.editor.update(cx, |editor, cx| {
                        editor.set_selected_range(0..0, cx);
                        editor.replace("new ", window, cx);
                        assert_eq!(editor.value(), "new saved text");
                    });
                });
            })
            .unwrap();
    }
}
