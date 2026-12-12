mod capacity;
mod cleanup;
mod run;
use run::Run;
mod schedule;
use schedule::{Pump, Schedule, WaitKind};
mod watch;
use super::*;
use gpui_component::{
    Disableable,
    button::{Button, ButtonVariants},
};
use inkstone_core::vault::sync::{self, Phase, Progress, Settings, WebDav};

/// Wait after a local change so a burst of saves becomes one sync.
const AUTO_SYNC_QUIET: Duration = Duration::from_secs(3);
/// Back off after a failed automatic attempt. Manual sync is not delayed.
const AUTO_SYNC_RETRY: Duration = Duration::from_secs(60);

fn progress_message(progress: &Progress) -> String {
    let phase = match progress.phase {
        Phase::Scanning => "正在扫描本地文件",
        Phase::ReadingManifest => "正在读取云端清单",
        Phase::Downloading => "正在下载",
        Phase::Uploading => "正在上传",
        Phase::Verifying => "正在校验本地文件",
        Phase::Publishing => "正在更新云端清单",
        Phase::Applying => "正在写入本地变更",
        Phase::Complete => "正在完成同步",
    };
    if progress.total == 0 {
        return format!("{phase}……");
    }
    let unit = if matches!(progress.phase, Phase::Uploading | Phase::Downloading) {
        "个内容对象"
    } else {
        "个文件"
    };
    let bytes = if matches!(progress.phase, Phase::Uploading | Phase::Downloading) {
        format!(
            "，已传输 {:.2} MiB",
            progress.bytes as f64 / (1024. * 1024.)
        )
    } else {
        String::new()
    };
    format!(
        "{phase}：{}/{} {unit}（本阶段 {}%）{bytes}",
        progress.completed,
        progress.total,
        progress.completed * 100 / progress.total
    )
}

pub(super) struct State {
    url: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    schedule: Schedule<Task<()>>,
    run: Option<Run>,
    message: String,
    last_success: Option<u64>,
    success_read: u64,
    progress: Option<Progress>,
    remote_check: super::remote_check::RemoteCheck,
    watch: watch::Watch,
    capacity: capacity::State,
    cleanup: cleanup::State,
}
impl State {
    pub(super) fn scheduling_label(&self) -> &'static str {
        if self.run.as_ref().is_some_and(Run::is_cancelled) {
            "正在取消，等待已发出的请求结束"
        } else if self.schedule.busy {
            if self.schedule.again {
                "同步进行中；后续变更已排队"
            } else {
                "正在处理同步请求"
            }
        } else if self.schedule.retry_waiting() {
            "等待自动重试（间隔 60 秒）；可点击立即同步"
        } else if self.schedule.defer_quiet || self.schedule.wait.is_some() {
            "正在合并连续修改，稍后同步"
        } else if self.schedule.pending || self.schedule.again {
            "同步已排队，等待保存或文件操作完成"
        } else if self.watch.has_work() {
            "正在等待或检查外部文件变更"
        } else {
            "当前没有同步任务"
        }
    }
    pub(super) fn is_pending(&self) -> bool {
        self.schedule.pending
    }
    pub(super) fn is_busy(&self) -> bool {
        self.schedule.busy
    }

    pub fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let state = Self {
            url: cx.new(|cx| InputState::new(window, cx).placeholder("https://服务器/dav/笔记库/")),
            username: cx.new(|cx| InputState::new(window, cx).placeholder("用户名")),
            password: cx.new(|cx| {
                let mut input = InputState::new(window, cx).placeholder("密码或应用专用密码");
                input.set_masked(true, window, cx);
                input
            }),
            schedule: Schedule::default(),
            run: None,
            message: String::new(),
            last_success: None,
            success_read: 0,
            progress: None,
            remote_check: Default::default(),
            watch: Default::default(),
            capacity: Default::default(),
            cleanup: Default::default(),
        };
        for input in [&state.url, &state.username, &state.password] {
            cx.subscribe(input, |this, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.ui.cloud_sync.capacity.invalidate();
                    this.ui.cloud_sync.cleanup.invalidate();
                    cx.notify();
                }
            })
            .detach();
        }
        state
    }
}
impl Workspace {
    fn cancel_running_sync(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.ui.cloud_sync.run.as_ref() else {
            return;
        };
        if run.request_cancel() {
            self.cancel_queued_sync();
            self.cloud_message("正在取消同步，等待已发出的网络请求结束……".into(), cx);
        } else {
            self.cloud_message("同步已进入提交阶段，将完成本次提交后结束。".into(), cx);
        }
    }
    /// Cancel only queued work; an active transfer keeps its lifetime/protection.
    pub(super) fn cancel_queued_sync(&mut self) {
        let state = &mut self.ui.cloud_sync;
        state.schedule.cancel_queued();
        state.remote_check = Default::default();
        state.watch.reset();
    }

    /// Start queued work before releasing the window, without waiting for debounce
    /// or retry timers. Local save checks still run in tick_cloud_sync.
    pub(super) fn prepare_cloud_sync_for_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ui.cloud_sync.schedule.force_ready();
        self.tick_cloud_sync(window, cx);
    }

    fn cloud_settings_disabled(&self) -> bool {
        let state = &self.ui.cloud_sync;
        // An automatic attempt may wait for saves, a quiet period, or a retry.
        // Keep configuration and manual actions available during that wait.
        self.vault.is_none() || self.loading || state.schedule.busy || state.cleanup.is_running()
    }

    pub(super) fn apply_cloud_secret(
        &mut self,
        loaded: Option<Result<Option<String>, String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.ui.cloud_sync;
        state.remote_check = Default::default();
        state.watch.reset();
        state.capacity = Default::default();
        state.cleanup = Default::default();
        state.schedule = Schedule::default();
        state.run = None;
        state.message.clear();
        state.progress = None;
        state.url.update(cx, |input, cx| {
            input.set_value(self.ui.prefs.webdav.url.clone(), window, cx)
        });
        state.username.update(cx, |input, cx| {
            input.set_value(self.ui.prefs.webdav.username.clone(), window, cx)
        });
        let password = match loaded {
            Some(Ok(password)) => {
                if password.is_none()
                    && !self.ui.prefs.webdav.url.trim().is_empty()
                    && !self.ui.prefs.webdav.username.trim().is_empty()
                {
                    state.message = "未找到已保存的密码，请重新输入并保存。".into();
                }
                password.unwrap_or_default()
            }
            Some(Err(error)) => {
                state.message = error;
                String::new()
            }
            None => String::new(),
        };
        state
            .password
            .update(cx, |input, cx| input.set_value(password, window, cx));
        self.load_sync_success(cx);
        self.schedule_auto_sync(false);
    }
    fn poll_remote_checks(&mut self, now: std::time::Instant, active: bool) {
        let enabled = self.vault.is_some()
            && !self.loading
            && self.ui.prefs.webdav.auto
            && !self.ui.prefs.webdav.url.trim().is_empty();
        let state = &mut self.ui.cloud_sync;
        let queued = state.schedule.queued();
        if state.remote_check.poll(
            now,
            enabled,
            Duration::from_secs(self.ui.prefs.webdav.poll_minutes.clamp(1, 1440) * 60),
            active,
            queued,
        ) {
            self.schedule_auto_sync(false);
        }
    }
    /// Arm quiet and retry timers, then resume a sync deferred by an in-flight attempt.
    pub(super) fn pump_auto_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.poll_remote_checks(std::time::Instant::now(), window.is_window_active());
        match self.ui.cloud_sync.schedule.pump() {
            Pump::Wait(kind) => self.start_auto_wait(kind, window, cx),
            Pump::Reschedule => self.schedule_auto_sync(false),
            Pump::Idle => {}
        }
    }

    fn start_auto_wait(&mut self, kind: WaitKind, window: &mut Window, cx: &mut Context<Self>) {
        // Replacing the previous task cancels it, so another edit extends the quiet period.
        let delay = match kind {
            WaitKind::Quiet => AUTO_SYNC_QUIET,
            WaitKind::Retry => AUTO_SYNC_RETRY,
        };
        let handle = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.ui.cloud_sync.schedule.elapsed();
                this.pump_auto_sync(window, cx);
                this.tick_cloud_sync(window, cx);
            });
        });
        self.ui.cloud_sync.schedule.set_wait(kind, handle);
        cx.notify();
    }
    /// Queue a sync after the vault opens, or after a local create, save, or delete.
    /// File changes wait briefly so a burst coalesces; startup does not.
    /// A manual sync already waiting is left immediate.
    pub(super) fn schedule_auto_sync(&mut self, quiet: bool) {
        if !self.ui.prefs.webdav.auto || self.ui.prefs.webdav.url.trim().is_empty() {
            return;
        }
        self.ui.cloud_sync.schedule.automatic(quiet);
    }

    fn cloud_message(&mut self, message: String, cx: &mut Context<Self>) {
        self.notifications.publish(message.clone());
        self.ui.cloud_sync.message = message;
        cx.notify();
    }
    fn poll_cloud_progress(&mut self, cx: &mut Context<Self>) {
        let progress = self.ui.cloud_sync.run.as_ref().and_then(Run::take_progress);
        if let Some(progress) = progress {
            self.cloud_message(progress_message(&progress), cx);
            self.ui.cloud_sync.progress = Some(progress);
        }
    }
    fn load_sync_success(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.ui.cloud_sync;
        state.last_success = None;
        state.success_read = state.success_read.wrapping_add(1);
        let request = state.success_read;
        let generation = self.generation;
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let settings = self.ui.prefs.webdav.clone();
        if settings.url.trim().is_empty() {
            return;
        }
        let task = cx.background_executor().spawn(async move {
            WebDav::new(&settings, "")
                .and_then(|remote| sync::last_success(&vault, &remote.identity()))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation || this.ui.cloud_sync.success_read != request {
                    return;
                }
                match result {
                    Ok(time) => this.ui.cloud_sync.last_success = time,
                    Err(error) => this.cloud_message(format!("读取最近同步记录失败：{error}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn sync_success_label(&self) -> String {
        let date = self
            .ui
            .cloud_sync
            .last_success
            .and_then(|millis| i64::try_from(millis).ok())
            .and_then(chrono::DateTime::from_timestamp_millis)
            .map(|time| {
                time.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string()
            });
        format!(
            "最近成功同步：{}",
            date.as_deref().unwrap_or("暂无时间记录")
        )
    }
    fn cloud_settings(&self, cx: &App) -> Settings {
        Settings {
            url: self.ui.cloud_sync.url.read(cx).value().trim().to_owned(),
            username: self.ui.cloud_sync.username.read(cx).value().to_string(),
            auto: self.ui.prefs.webdav.auto,
            poll_minutes: self.ui.prefs.webdav.poll_minutes,
        }
    }
    fn save_cloud_settings(&mut self, cx: &mut Context<Self>) -> bool {
        if self.ui.cloud_sync.cleanup.is_running() {
            return false;
        }
        let settings = self.cloud_settings(cx);
        // URL validation does not perform network access.
        if let Err(error) = settings.validate() {
            self.cloud_message(error.to_string(), cx);
            return false;
        }
        let account_changed = self.ui.prefs.webdav.url != settings.url
            || self.ui.prefs.webdav.username != settings.username;
        self.ui.prefs.webdav = settings;
        if account_changed {
            self.load_sync_success(cx);
        }
        self.persist_workspace(cx);
        self.store_cloud_password(cx)
    }
    fn store_cloud_password(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(vault) = self.vault.clone() else {
            self.cloud_message("请先打开笔记库，再保存同步密码。".into(), cx);
            return false;
        };
        let password = self.ui.cloud_sync.password.read(cx).value().to_string();
        let saved = match super::webdav_secret::account(&self.ui.prefs.webdav, &vault.root) {
            Ok(account) => super::webdav_secret::store(&account, &password),
            Err(error) => Err(error),
        };
        if let Err(error) = saved {
            self.cloud_message(error.to_string(), cx);
            return false;
        }
        true
    }
    fn test_cloud_connection(&mut self, cx: &mut Context<Self>) {
        if self.cloud_settings_disabled() {
            return;
        }
        if !self.save_cloud_settings(cx) {
            return;
        }
        let settings = self.ui.prefs.webdav.clone();
        let password = self.ui.cloud_sync.password.read(cx).value().to_string();
        self.ui.cloud_sync.watch.epoch = self.ui.cloud_sync.watch.epoch.wrapping_add(1);
        self.ui.cloud_sync.schedule.start_connection_test();
        let write_ticket = self.file_writes.begin();
        self.cloud_message("正在测试 WebDAV 连接……".into(), cx);
        let generation = self.generation;
        let task = cx
            .background_executor()
            .spawn(async move { WebDav::new(&settings, &password)?.test_connection() });
        let task = crate::background_sync::retain(task, cx);
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.file_writes.finish(write_ticket);
                if this.generation != generation {
                    return;
                }
                this.ui.cloud_sync.schedule.finish();
                this.cloud_message(
                    match result {
                        Ok(()) => "WebDAV 连接成功。读写权限与并发保护将在同步时检查。".into(),
                        Err(error) => format!("连接失败：{error}"),
                    },
                    cx,
                );
            });
        })
        .detach();
    }
    pub(super) fn request_cloud_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cloud_settings_disabled() {
            return;
        }
        if self.ui.cloud_sync.schedule.pending && !self.ui.cloud_sync.schedule.automatic {
            return;
        }
        if !self.save_cloud_settings(cx) {
            return;
        }
        self.ui.cloud_sync.schedule.manual();
        self.cloud_message("等待笔记手动保存后开始同步……".into(), cx);
        self.tick_cloud_sync(window, cx);
    }
    pub(super) fn tick_cloud_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ui.cloud_sync.schedule.ready() || self.loading {
            return;
        }
        if self
            .tabs
            .iter()
            .any(|t| t.save.persistence.has_conflict() || t.save.persistence.error().is_some())
            || self.settings_save.error().is_some()
        {
            self.ui
                .cloud_sync
                .schedule
                .blocked(self.ui.prefs.webdav.auto);
            self.cloud_message("同步未开始：请先处理笔记冲突或保存错误。".into(), cx);
            return;
        }
        if !self.file_writes.can_start_exclusive_operation()
            || self.settings_save.is_busy()
            || self.refreshing
            || self
                .tabs
                .iter()
                .any(|t| t.save.persistence.is_saving() || self.has_pending_input(t.id, window, cx))
        {
            return;
        }
        self.flush_document_views(window, cx);
        let waiting: std::collections::BTreeSet<_> = self
            .tabs
            .iter()
            .filter(|tab| tab.save.persistence.is_dirty())
            .map(|tab| tab.path.to_string_lossy().into_owned())
            .collect();
        if !waiting.is_empty() {
            let names = waiting
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join("、");
            let message = format!(
                "同步等待手动保存 {} 篇笔记：{names}。可继续编辑或取消等待。",
                waiting.len()
            );
            if self.ui.cloud_sync.message != message {
                self.cloud_message(message, cx);
            }
            return;
        }
        let Some(vault) = self.vault.clone() else {
            self.ui.cloud_sync.schedule.clear_request();
            return;
        };
        let settings = self.ui.prefs.webdav.clone();
        let password = self.ui.cloud_sync.password.read(cx).value().to_string();
        let Some(write_ticket) = self.file_writes.try_begin_exclusive_operation() else {
            return;
        };
        self.ui.cloud_sync.schedule.start();
        self.ui.cloud_sync.watch.epoch = self.ui.cloud_sync.watch.epoch.wrapping_add(1);
        self.cloud_message("正在连接并准备云端目录……".into(), cx);
        self.ui.cloud_sync.progress = None;
        let run = Run::default();
        self.ui.cloud_sync.run = Some(run.clone());
        let generation = self.generation;
        let worker = run.clone();
        let task = cx.background_executor().spawn(async move {
            let remote = WebDav::new(&settings, &password)?;
            remote.prepare()?;
            sync::synchronize_cancellable(
                &vault,
                &remote,
                &remote.identity(),
                worker.cancellation(),
                |progress| worker.publish(progress),
            )
        });
        let task = crate::background_sync::retain(task, cx);
        let polling = run.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let running = this
                    .update(cx, |this, cx| {
                        if this.generation != generation
                            || !this.ui.cloud_sync.schedule.busy
                            || !this
                                .ui
                                .cloud_sync
                                .run
                                .as_ref()
                                .is_some_and(|current| current.same(&polling))
                        {
                            return false;
                        }
                        this.poll_cloud_progress(cx);
                        true
                    })
                    .unwrap_or(false);
                if !running {
                    break;
                }
            }
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.file_writes.finish(write_ticket);
                if this.generation != generation || !this.ui.cloud_sync.run.as_ref().is_some_and(|current| current.same(&run)) { return; }
                let cancelled = run.is_cancelled() && result.is_err();
                this.ui.cloud_sync.run = None;
                if cancelled { this.cancel_queued_sync(); }
                this.ui.cloud_sync.schedule.finish();
                this.ui.cloud_sync.progress = None;
                let message = match &result {
                    Ok(report) => {
                        this.ui.cloud_sync.success_read = this.ui.cloud_sync.success_read.wrapping_add(1);
                        this.ui.cloud_sync.last_success = Some(report.completed_at_ms);
                        let conflicts = if report.conflicts.is_empty() { String::new() } else {
                            format!("；{} 项冲突已保留修改版本：{}", report.conflicts.len(), report.conflicts.join("、"))
                        };
                        format!("同步完成：上传 {} 个内容对象，下载 {} 个文件，删除 {} 个文件{conflicts}", report.uploaded, report.downloaded, report.deleted)
                    }
                    Err(_) if cancelled => "本次同步已取消。后续修改或定期检查仍可触发同步。".into(),
                    Err(error) => format!("同步未完成：{error}。已完成的传输会保留，可重试。"),
                };
                if result.is_err() && !cancelled && this.ui.prefs.webdav.auto {
                    this.ui.cloud_sync.schedule.retry();
                }
                this.cloud_message(message, cx);
                // Even a partially completed sync can have changed files. Refresh open
                // documents through the existing external-change/conflict mechanism.
                this.rescan = true;
                this.refresh_requested = true;
                if this.ui.cloud_sync.schedule.take_again() {
                    this.schedule_auto_sync(false);
                    this.tick_cloud_sync(window, cx);
                }
                this.refresh(window, cx);
            });
        }).detach();
    }
    pub(super) fn cloud_sync_settings_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        use super::focus_reveal::FocusReveal;
        use gpui_component::menu::{DropdownMenu, PopupMenuItem};
        let state = &self.ui.cloud_sync;
        let disabled = self.cloud_settings_disabled();
        let palette = crate::theme::palette(self.ui.prefs.light);
        let field = |id: &'static str,
                     name: &str,
                     description: &str,
                     focus: &'static str,
                     selector: &'static str,
                     input: &Entity<InputState>,
                     divider: bool| {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .py_4()
                .when(divider, |row| row.border_t_1().border_color(self.border()))
                .child(self.settings_label(id, name, description))
                .child(FocusReveal::new(
                    focus,
                    &self.ui.settings_scroll,
                    div()
                        .debug_selector(move || selector.into())
                        .child(Input::new(input).disabled(disabled)),
                ))
                .into_any_element()
        };
        let status = div()
            .w_full()
            .max_w(px(700.))
            .mx_auto()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded(px(10.))
            .bg(palette.surface)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .size(px(36.))
                            .rounded_full()
                            .bg(palette.selected)
                            .child(super::ui::icon("cloud").text_color(palette.accent)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(state.scheduling_label().to_owned()),
                            )
                            .child(div().text_color(palette.muted).child(self.sync_success_label())),
                    )
                    .child(FocusReveal::new(
                        "webdav-sync-focus",
                        &self.ui.settings_scroll,
                        div()
                            .flex()
                            .flex_shrink_0()
                            .gap_2()
                            .when(state.run.is_some(), |s| {
                                s.child(
                                    Button::new("webdav-cancel-running")
                                        .ghost()
                                        .label("取消")
                                        .disabled(state.run.as_ref().is_some_and(Run::is_cancelled))
                                        .on_click(cx.listener(|this, _, _, cx| this.cancel_running_sync(cx))),
                                )
                            })
                            .when(
                                !state.schedule.busy
                                    && (state.schedule.pending
                                        || state.schedule.again
                                        || state.schedule.wait.is_some()
                                        || state.watch.has_work()),
                                |s| {
                                    s.child(
                                        Button::new("webdav-cancel-wait")
                                            .ghost()
                                            .label("取消等待")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.cancel_queued_sync();
                                                this.cloud_message("已取消本次等待；开启自动同步时，后续变更或定期检查仍会触发同步。".into(), cx);
                                            })),
                                    )
                                },
                            )
                            .child(
                                Button::new("webdav-sync")
                                    .primary()
                                    .icon(super::ui::icon("refresh-cw"))
                                    .label(if state.schedule.busy { "正在处理……" } else { "立即同步" })
                                    .disabled(disabled)
                                    .on_click(cx.listener(|this, _, window, cx| this.request_cloud_sync(window, cx))),
                            ),
                    )),
            )
            .when(state.run.is_some(), |s| {
                let progress = state.progress.as_ref().filter(|p| p.total > 0);
                s.child(
                    gpui_component::progress::Progress::new("cloud-sync-progress")
                        .w_full()
                        .accessibility_label("当前同步阶段进度")
                        .loading(progress.is_none())
                        .value(progress.map_or(0., |p| p.completed as f32 * 100. / p.total as f32)),
                )
            })
            .when(!state.message.is_empty(), |s| {
                s.child(div().text_color(palette.muted).child(state.message.clone()))
            });
        let server = vec![
            field(
                "webdav-url-label",
                "服务器目录地址",
                "各设备使用同一个已存在的 WebDAV 目录；不同笔记库使用不同目录。建议使用 HTTPS。",
                "webdav-url-focus",
                "webdav-url-field",
                &state.url,
                false,
            ),
            field(
                "webdav-username-label",
                "用户名",
                "",
                "webdav-username-focus",
                "webdav-username-field",
                &state.username,
                true,
            ),
            field(
                "webdav-password-label",
                "密码 / 应用专用密码",
                "密码以明文保存在本机应用数据中，不写入笔记库或上传；建议使用应用专用密码。",
                "webdav-password-focus",
                "webdav-password-field",
                &state.password,
                true,
            ),
            div()
                .flex()
                .justify_end()
                .py_3()
                .border_t_1()
                .border_color(self.border())
                .child(FocusReveal::new(
                    "webdav-actions-focus",
                    &self.ui.settings_scroll,
                    self.settings_target("webdav-actions", div())
                        .debug_selector(|| "webdav-actions".into())
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("webdav-test")
                                .label("测试连接")
                                .disabled(disabled)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.test_cloud_connection(cx)),
                                ),
                        )
                        .child(
                            Button::new("webdav-save")
                                .primary()
                                .label("保存配置")
                                .disabled(disabled)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.save_cloud_settings(cx) {
                                        let message = if this
                                            .ui
                                            .cloud_sync
                                            .password
                                            .read(cx)
                                            .value()
                                            .is_empty()
                                        {
                                            "同步配置已更新，已清除保存的密码。"
                                        } else {
                                            "同步配置已更新，密码已保存在本机。"
                                        };
                                        this.cloud_message(message.into(), cx);
                                    }
                                })),
                        ),
                ))
                .into_any_element(),
        ];
        let minutes = self.ui.prefs.webdav.poll_minutes.clamp(1, 1440);
        let weak = cx.entity().downgrade();
        let poll = div().debug_selector(|| "webdav-poll-control".into()).child(
            Button::new("webdav-poll-interval")
                .accessibility_label("远端检查间隔")
                .disabled(disabled)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(format!("{minutes} 分钟"))
                        .child(super::ui::icon("chevrons-up-down")),
                )
                .dropdown_menu(move |mut menu, _, _| {
                    for value in [1, 5, 15, 30] {
                        let weak = weak.clone();
                        menu = menu.item(
                            PopupMenuItem::new(format!("{value} 分钟"))
                                .checked(minutes == value)
                                .on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.ui.prefs.webdav.poll_minutes = value;
                                        this.persist_workspace(cx);
                                        cx.notify();
                                    });
                                }),
                        );
                    }
                    menu
                }),
        );
        let sync = vec![
            self.settings_row(
                "webdav-auto-label",
                "自动同步",
                "打开笔记库或文件变更后自动同步，连续修改会合并处理；关闭后需点击立即同步。未保存正文需先手动保存。",
                div()
                    .id("webdav-auto-control")
                    .debug_selector(|| "webdav-auto-control".into())
                    .flex_shrink_0()
                    .child(
                        super::settings_ui::setting_switch("webdav-auto")
                            .accessibility_label("自动同步")
                            .checked(self.ui.prefs.webdav.auto)
                            .disabled(disabled)
                            .on_click(cx.listener(|this, enabled: &bool, window, cx| {
                                this.ui.prefs.webdav.auto = *enabled;
                                this.persist_workspace(cx);
                                if *enabled {
                                    this.schedule_auto_sync(false);
                                    this.tick_cloud_sync(window, cx);
                                } else {
                                    this.ui.cloud_sync.schedule.disable_automatic();
                                }
                                cx.notify();
                            })),
                    ),
                false,
                16.,
            ),
            self.settings_row(
                "webdav-poll-label",
                "远端检查间隔",
                "自动同步开启且应用打开时定期检查远端，重新激活窗口也会检查。",
                poll,
                true,
                16.,
            ),
        ];
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(self.settings_nav(cx))
            .child(
                self.settings_content()
                    .gap_2()
                    .whitespace_normal()
                    .child(self.settings_title("云同步"))
                    .when(self.vault.is_none(), |s| {
                        s.child(
                            div()
                                .w_full()
                                .max_w(px(700.))
                                .mx_auto()
                                .px_1()
                                .text_color(palette.muted)
                                .child("请先打开笔记库，再配置云同步。同步配置按笔记库分别保存。"),
                        )
                    })
                    .child(status)
                    .child(self.settings_group("WebDAV 服务器", server))
                    .child(self.settings_group("同步", sync))
                    .child(
                        div()
                            .w_full()
                            .max_w(px(700.))
                            .mx_auto()
                            .mt_2()
                            .px_1()
                            .text_color(palette.muted)
                            .child(self.settings_label(
                                "webdav-scope-label",
                                "双向同步笔记与附件，包括删除。",
                                "首次同步合并两端文件；同时修改时保留云端冲突副本，修改与删除冲突时保留修改。PDF 批注、解析附件、附件属性等隐藏文件仅保存在本机。空文件夹、工作区设置和历史不参与同步；单文件上限 128 MiB。中断后可复用已校验的下载。",
                            )),
                    )
                    .child(self.settings_group(
                        "存储空间",
                        vec![div()
                            .py_4()
                            .flex()
                            .flex_col()
                            .gap_4()
                            .child(self.cloud_capacity_panel(cx))
                            .child(self.cloud_cleanup_panel(cx))
                            .into_any_element()],
                    )),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests;
