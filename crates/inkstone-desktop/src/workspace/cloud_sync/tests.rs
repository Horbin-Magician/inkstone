use super::*;
use crate::test_support::PlatformKeys;
use core::prelude::v1::test;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

#[gpui::test]
fn background_work_waits_for_manual_note_save(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("inkstone-manual-save-{stamp}"));
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("note.md"), "original").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| w.load_vault(root.clone(), window, cx))
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            w.add_tab("note.md".into(), Some("original".into()), false, window, cx);
            let editor = w.tabs[0].save.editor.clone();
            editor.update(cx, |state, cx| {
                state.set_value("unsaved draft", window, cx);
            });
            w.flush_document_views(window, cx);
            assert!(w.tabs[0].save.persistence.is_dirty());
        })
        .unwrap();
    cx.run_until_parked();
    for _ in 0..3 {
        handle
            .update(cx, |w, window, cx| w.tick(window, cx))
            .unwrap();
        cx.run_until_parked();
    }
    handle
        .update(cx, |w, window, cx| {
            w.ui.cloud_sync.schedule.pending = true;
            w.ui.cloud_sync.schedule.automatic = true;
            w.tick_cloud_sync(window, cx);
            assert!(!w.tabs[0].save.persistence.is_saving());
            assert!(w.ui.cloud_sync.schedule.pending);
            w.ui.cloud_sync.schedule.pending = false;
            w.ui.cloud_sync.schedule.automatic = false;
            w.ui.backup.pending = Some(root.with_extension("backup"));
            w.tick_backups(window, cx);
            assert!(!w.tabs[0].save.persistence.is_saving());
            assert!(!w.ui.backup.busy);
            w.ui.backup.pending = None;
            assert!(w.tabs[0].save.persistence.is_dirty());
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(root.join("note.md")).unwrap(),
        "original"
    );
    handle
        .update(cx, |w, window, cx| w.save_all(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(root.join("note.md")).unwrap(),
        "unsaved draft"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn settings_remain_usable_while_auto_sync_waits(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("inkstone-sync-settings-{}", std::process::id()));
    std::fs::create_dir_all(root.join("vault")).unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(root.join("vault"), root.join("recovery")).unwrap());
            w.ui.settings = true;
            w.ui.settings_tab = 8;
            window.focus(&w.ui.modal_focus, cx);
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(1000.), px(720.)));
    for waiting in [false, true] {
        handle
            .update(&mut visual, |w, _, _| {
                w.ui.cloud_sync.schedule.pending = waiting;
                w.ui.cloud_sync.schedule.automatic = waiting;
                w.ui.cloud_sync.schedule.defer_quiet = waiting;
            })
            .unwrap();
        for (selector, value) in [
            ("webdav-url-field", "https://example.test/dav/"),
            ("webdav-username-field", "user"),
            ("webdav-password-field", "secret"),
        ] {
            visual.update(|window, cx| window.draw(cx).clear(cx));
            let position = visual.debug_bounds(selector).unwrap().center();
            visual.simulate_click(position, Modifiers::default());
            visual.simulate_platform_keystrokes("ctrl-a");
            visual.simulate_input(value);
            handle
                .update(&mut visual, |w, window, cx| {
                    let input = match selector {
                        "webdav-url-field" => &w.ui.cloud_sync.url,
                        "webdav-username-field" => &w.ui.cloud_sync.username,
                        _ => &w.ui.cloud_sync.password,
                    };
                    assert!(
                        input.read(cx).focus_handle(cx).is_focused(window),
                        "input {selector}, waiting={waiting}"
                    );
                    assert_eq!(input.read(cx).value().as_ref(), value);
                })
                .unwrap();
        }
    }
    // The switch must remain clickable so a queued attempt can be cancelled.
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let switch = visual.debug_bounds("webdav-auto-control").unwrap().center();
    handle
        .update(&mut visual, |w, _, _| {
            let scroll = &w.ui.settings_scroll;
            let center = scroll.bounds().center().y;
            scroll.set_offset(point(px(0.), scroll.offset().y + center - switch.y));
        })
        .unwrap();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let switch = visual.debug_bounds("webdav-auto-control").unwrap().center();
    visual.simulate_click(switch, Modifiers::default());
    handle
        .update(&mut visual, |w, _, _| {
            assert!(!w.ui.prefs.webdav.auto);
            assert!(!w.ui.cloud_sync.schedule.pending);
        })
        .unwrap();

    // Testing a corrected configuration must also bypass an automatic wait.
    let server = Server::new();
    handle
        .update(&mut visual, |w, window, cx| {
            configured(w, &server.url, true, window, cx);
            w.ui.cloud_sync.schedule.pending = true;
            w.ui.cloud_sync.schedule.automatic = true;
            w.ui.cloud_sync.schedule.defer_quiet = true;
            w.test_cloud_connection(cx);
            assert!(w.ui.cloud_sync.schedule.busy);
            assert_eq!(w.ui.prefs.webdav.url, server.url);
        })
        .unwrap();
    visual.run_until_parked();
    handle
        .update(&mut visual, |w, _, _| {
            assert!(!w.ui.cloud_sync.schedule.busy);
            assert!(w.ui.cloud_sync.message.starts_with("WebDAV 连接成功"));
        })
        .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn progress_updates_status_and_reset_discards_old_worker_events(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            let run = Run::default();
            run.publish(Progress {
                phase: Phase::Uploading,
                completed: 3,
                total: 8,
                bytes: 2 * 1024 * 1024,
            });
            w.ui.cloud_sync.schedule.busy = true;
            w.ui.cloud_sync.run = Some(run.clone());
            w.poll_cloud_progress(cx);
            assert!(w.ui.cloud_sync.message.contains("3/8"));
            assert!(w.ui.cloud_sync.message.contains("37%"));
            assert!(w.ui.cloud_sync.message.contains("2.00 MiB"));
            assert_eq!(w.notifications.text(), w.ui.cloud_sync.message);
            assert!(run.take_progress().is_none());
            assert_eq!(w.ui.cloud_sync.progress.as_ref().unwrap().completed, 3);
            w.apply_cloud_secret(None, window, cx);
            run.publish(Progress {
                phase: Phase::Downloading,
                completed: 1,
                total: 2,
                bytes: 128,
            });
            w.poll_cloud_progress(cx);
            assert!(w.ui.cloud_sync.message.is_empty());
            assert!(w.ui.cloud_sync.progress.is_none());
            assert!(w.ui.cloud_sync.run.is_none());
        })
        .unwrap();
}

#[gpui::test]
fn replaced_run_rejects_old_completion(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let server = Server::new();
    let root = std::env::temp_dir().join(format!(
        "inkstone-run-identity-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("vault")).unwrap();
    let handle = cx.add_window(Workspace::new);
    let replacement = Run::default();
    let replacement_ticket = handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(root.join("vault"), root.join("recovery")).unwrap());
            w.ui.prefs.webdav.url = server.url.clone();
            w.ui.prefs.webdav.username = "user".into();
            configured(w, &server.url, true, window, cx);
            w.schedule_auto_sync(false);
            w.tick_cloud_sync(window, cx);
            let old = w.ui.cloud_sync.run.as_ref().unwrap();
            assert!(old.request_cancel());
            // Simulate a replacement in the same workspace generation: identity is
            // a separate guard from the vault-generation check.
            w.ui.cloud_sync.run = Some(replacement.clone());
            w.ui.cloud_sync.message = "replacement still active".into();
            w.file_writes.begin_operation()
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| {
            assert!(w.ui.cloud_sync.run.as_ref().unwrap().same(&replacement));
            assert!(w.ui.cloud_sync.schedule.busy && w.file_writes.operation_active());
            assert_eq!(w.ui.cloud_sync.message, "replacement still active");
            assert!(w.ui.cloud_sync.last_success.is_none());
            assert_eq!(
                w.file_writes.pending(),
                1,
                "completed old worker must retain the replacement's guard"
            );
            // No second worker was launched; release its simulated guard.
            assert!(w.file_writes.finish(replacement_ticket));
            assert_eq!(w.file_writes.pending(), 0);
            w.ui.cloud_sync.run = None;
            w.ui.cloud_sync.schedule.finish();
            assert!(!w.file_writes.operation_active());
        })
        .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

struct Server {
    url: String,
    files: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    stop: Arc<AtomicBool>,
    offline: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Server {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let files = Arc::new(Mutex::new(BTreeMap::<String, Vec<u8>>::new()));
        let storage = files.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let done = stop.clone();
        let offline = Arc::new(AtomicBool::new(false));
        let disconnected = offline.clone();
        let thread = std::thread::spawn(move || {
            let mut revision = 0;
            while !done.load(Ordering::Relaxed) {
                let Ok((mut socket, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                };
                // macOS can inherit the listener's nonblocking mode.
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(&mut socket);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let parts: Vec<_> = line.split_whitespace().collect();
                let (method, path) = (parts[0].to_string(), parts[1].to_string());
                let mut headers = BTreeMap::new();
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    let (key, value) = line.split_once(':').unwrap();
                    headers.insert(key.to_lowercase(), value.trim().to_string());
                }
                let size = headers
                    .get("content-length")
                    .map(|n| n.parse().unwrap())
                    .unwrap_or(0);
                let mut body = vec![0; size];
                reader.read_exact(&mut body).unwrap();
                if disconnected.load(Ordering::Relaxed) {
                    continue;
                }
                let mut files = storage.lock().unwrap();
                let mut output = vec![];
                let status = match method.as_str() {
                    "PROPFIND" => "207 Multi-Status",
                    "MKCOL" => "201 Created",
                    "GET" => match files.get(&path) {
                        Some(b) => {
                            output = b.clone();
                            "200 OK"
                        }
                        None => "404 Not Found",
                    },
                    "PUT" => {
                        if headers.get("if-none-match").is_some_and(|v| v == "*")
                            && files.contains_key(&path)
                            || headers
                                .get("if-match")
                                .is_some_and(|v| *v != format!("\"{revision}\""))
                        {
                            "412 Precondition Failed"
                        } else {
                            files.insert(path.clone(), body);
                            if path.ends_with("manifest.json") {
                                revision += 1;
                            }
                            "201 Created"
                        }
                    }
                    _ => "405 Method Not Allowed",
                };
                write!(socket, "HTTP/1.1 {status}\r\nETag: \"{revision}\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", output.len()).unwrap();
                socket.write_all(&output).unwrap();
            }
        });
        Self {
            url,
            files,
            stop,
            offline,
            thread: Some(thread),
        }
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take().unwrap().join().unwrap();
    }
}

#[gpui::test]
fn sync_saves_drafts_downloads_refreshes_and_keeps_password_out_of_vault(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let server = Server::new();
    let root = std::env::temp_dir().join(format!(
        "inkstone-cloud-ui-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("local")).unwrap();
    std::fs::create_dir_all(root.join("source")).unwrap();
    std::fs::write(root.join("local/note.md"), "old").unwrap();
    std::fs::write(root.join("source/remote.md"), "downloaded").unwrap();
    let source = Vault::open(root.join("source"), root.join("recovery")).unwrap();
    let settings = Settings {
        url: server.url.clone(),
        username: "user".into(),
        auto: false,
        ..Settings::default()
    };
    let remote = WebDav::new(&settings, "secret").unwrap();
    remote.prepare().unwrap();
    sync::synchronize(&source, &remote, &remote.identity()).unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.load_vault(root.join("local"), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            w.open_note("note.md".into(), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            w.ui.cloud_sync
                .url
                .update(cx, |s, cx| s.set_value(server.url.clone(), window, cx));
            w.ui.cloud_sync
                .username
                .update(cx, |s, cx| s.set_value("user", window, cx));
            w.ui.cloud_sync.password.update(cx, |s, cx| {
                s.set_value("never-persist-this-secret", window, cx)
            });
            w.tabs[w.active.unwrap()]
                .save
                .editor
                .update(cx, |s, cx| s.replace_all("latest draft", window, cx));
            w.request_cloud_sync(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            w.tick_cloud_sync(window, cx);
            assert!(w.ui.cloud_sync.schedule.pending);
            assert!(!w.ui.cloud_sync.schedule.busy);
            assert!(w.ui.cloud_sync.message.contains("等待手动保存"));
            assert_eq!(
                std::fs::read_to_string(root.join("local/note.md")).unwrap(),
                "old"
            );
            w.save_all(window, cx);
        })
        .unwrap();
    for _ in 0..8 {
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| w.tick(window, cx))
            .unwrap();
    }
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert!(
                !w.ui.cloud_sync.schedule.busy && !w.ui.cloud_sync.schedule.pending,
                "{}",
                w.ui.cloud_sync.message
            );
            assert!(
                w.ui.cloud_sync.message.starts_with("同步完成"),
                "{}",
                w.ui.cloud_sync.message
            );
            assert!(w.ui.cloud_sync.progress.is_none());
            assert!(w.ui.cloud_sync.run.is_none());
            assert_eq!(w.file_writes.pending(), 0);
            assert!(!w.file_writes.operation_active());
            assert!(w.files.contains(&PathBuf::from("remote.md")));
            assert_eq!(
                std::fs::read_to_string(root.join("local/note.md")).unwrap(),
                "latest draft"
            );
            assert_eq!(
                std::fs::read_to_string(root.join("local/remote.md")).unwrap(),
                "downloaded"
            );
            let saved =
                std::fs::read_to_string(root.join("local/.inkstone-workspace.json")).unwrap();
            assert!(saved.contains(&server.url));
            assert!(!saved.contains("never-persist-this-secret"));
            let secrets =
                std::fs::read_to_string(super::app_dir().join("webdav-secrets.json")).unwrap();
            assert!(secrets.contains("never-persist-this-secret"));
            assert!(!secrets.contains(&server.url));
            let stored = crate::workspace::webdav_secret::load(
                &w.ui.prefs.webdav,
                w.vault.as_ref().unwrap().root.as_path(),
            )
            .unwrap();
            assert_eq!(stored.as_deref(), Some("never-persist-this-secret"));
            w.ui.cloud_sync
                .password
                .update(cx, |s, cx| s.set_value("", window, cx));
            assert!(w.save_cloud_settings(cx));
            assert!(
                crate::workspace::webdav_secret::load(
                    &w.ui.prefs.webdav,
                    w.vault.as_ref().unwrap().root.as_path(),
                )
                .unwrap()
                .is_none()
            );
            w.settings_save.test_error("disk full".into());
            w.ui.cloud_sync.schedule.pending = true;
            w.tick_cloud_sync(window, cx);
            assert!(!w.ui.cloud_sync.schedule.pending);
            assert!(w.ui.cloud_sync.message.starts_with("同步未开始"));
            w.watcher = None;
        })
        .unwrap();
    assert!(
        server
            .files
            .lock()
            .unwrap()
            .values()
            .any(|v| v == b"latest draft")
    );
    std::fs::remove_dir_all(root).unwrap();
}

fn configured(
    w: &mut Workspace,
    url: &str,
    auto: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    w.ui.prefs.webdav.auto = auto;
    w.ui.cloud_sync
        .url
        .update(cx, |s, cx| s.set_value(url, window, cx));
    w.ui.cloud_sync
        .username
        .update(cx, |s, cx| s.set_value("user", window, cx));
    w.ui.cloud_sync
        .password
        .update(cx, |s, cx| s.set_value("secret", window, cx));
}

#[gpui::test]
fn opening_and_switching_vaults_reads_each_vaults_sync_time(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let server = Server::new();
    let root = std::env::temp_dir().join(format!(
        "inkstone-sync-time-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    for name in ["a", "b"] {
        std::fs::create_dir(root.join(name)).unwrap();
    }
    let settings = Settings {
        url: server.url.clone(),
        username: "user".into(),
        auto: false,
        ..Settings::default()
    };
    for name in ["a", "b"] {
        std::fs::write(
            root.join(name).join(".inkstone-workspace.json"),
            serde_json::json!({"webdav": settings}).to_string(),
        )
        .unwrap();
    }
    let vault = Vault::open(root.join("a"), app_dir().join("recovery")).unwrap();
    std::fs::write(vault.root.join("note.md"), "synced in A").unwrap();
    let remote = WebDav::new(&settings, "secret").unwrap();
    remote.prepare().unwrap();
    let completed = sync::synchronize(&vault, &remote, &remote.identity())
        .unwrap()
        .completed_at_ms;
    let handle = cx.add_window(Workspace::new);
    for (name, expected) in [("a", Some(completed)), ("b", None), ("a", Some(completed))] {
        handle
            .update(cx, |w, window, cx| {
                w.load_vault(root.join(name), window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |w, _, _| {
                assert_eq!(
                    w.vault.as_ref().unwrap().root,
                    root.join(name).canonicalize().unwrap()
                );
                assert_eq!(w.ui.cloud_sync.last_success, expected, "vault {name}");
                assert!(!w.ui.cloud_sync.schedule.pending);
                assert!(!w.ui.cloud_sync.schedule.busy);
                w.watcher = None;
            })
            .unwrap();
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn opening_a_configured_vault_syncs_without_a_manual_click(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let server = Server::new();
    let root = std::env::temp_dir().join(format!(
        "inkstone-auto-open-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("local")).unwrap();
    std::fs::write(root.join("local/note.md"), "local").unwrap();
    std::fs::write(
        root.join("local/.inkstone-workspace.json"),
        serde_json::json!({"webdav": {"url": server.url, "username": "user"}}).to_string(),
    )
    .unwrap();
    let settings = Settings {
        url: server.url.clone(),
        username: "user".into(),
        auto: true,
        ..Settings::default()
    };
    let account = crate::workspace::webdav_secret::account(&settings, &root.join("local")).unwrap();
    crate::workspace::webdav_secret::store(&account, "secret").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.load_vault(root.join("local"), window, cx)
        })
        .unwrap();
    for _ in 0..8 {
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| w.tick(window, cx))
            .unwrap();
    }
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| {
            assert!(
                w.ui.cloud_sync.message.starts_with("同步完成"),
                "{}",
                w.ui.cloud_sync.message
            );
            assert!(!w.ui.cloud_sync.schedule.busy);
            assert!(!w.ui.cloud_sync.schedule.pending);
            w.watcher = None;
        })
        .unwrap();
    assert!(
        server
            .files
            .lock()
            .unwrap()
            .values()
            .any(|bytes| bytes == b"local")
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn saving_and_deleting_queue_one_sync_after_the_quiet_period(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let server = Server::new();
    let root = std::env::temp_dir().join(format!(
        "inkstone-auto-change-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("local")).unwrap();
    std::fs::create_dir_all(root.join("recovery")).unwrap();
    std::fs::write(root.join("local/keep.md"), "kept").unwrap();
    std::fs::write(root.join("local/gone.md"), "gone").unwrap();
    let vault = Vault::open(root.join("local"), root.join("recovery")).unwrap();
    let settings = Settings {
        url: server.url.clone(),
        username: "user".into(),
        auto: true,
        ..Settings::default()
    };
    let remote = WebDav::new(&settings, "secret").unwrap();
    remote.prepare().unwrap();
    sync::synchronize(&vault, &remote, &remote.identity()).unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(vault);
            w.ui.prefs.webdav = settings;
            w.files = vec!["gone.md".into(), "keep.md".into()];
            w.add_tab("keep.md".into(), Some("kept".into()), false, window, cx);
            w.add_tab("gone.md".into(), Some("gone".into()), false, window, cx);
            configured(w, &server.url, true, window, cx);
            w.schedule_auto_sync(true);
            w.pump_auto_sync(window, cx);
            assert!(w.ui.cloud_sync.schedule.pending);
            assert!(w.ui.cloud_sync.schedule.wait.is_some());
            assert!(!w.ui.cloud_sync.schedule.busy);
            w.tabs[0]
                .save
                .editor
                .update(cx, |s, cx| s.replace_all("revised", window, cx));
            w.tabs[0].save.persistence.test_set_dirty(true);
            w.save_pending(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert!(w.ui.cloud_sync.schedule.pending);
            assert!(!w.ui.cloud_sync.schedule.busy);
            w.manage_named_note(w.tabs[1].id, true, String::new(), window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(
        !root.join("local/gone.md").exists(),
        "trash did not remove the note"
    );
    let before = server.files.lock().unwrap().clone();
    let before_manifest = before
        .iter()
        .find(|(path, _)| path.ends_with("manifest.json"))
        .map(|(_, bytes)| String::from_utf8_lossy(bytes).into_owned())
        .unwrap_or_default();
    assert!(
        before_manifest.contains("gone.md"),
        "quiet period synced too early: {before_manifest}"
    );
    handle
        .update(cx, |w, window, cx| {
            w.tick_cloud_sync(window, cx);
            assert!(
                w.ui.cloud_sync.schedule.pending,
                "quiet period should still hold"
            );
            assert!(w.ui.cloud_sync.schedule.wait.is_some());
            assert!(!w.ui.cloud_sync.schedule.busy);
        })
        .unwrap();
    cx.executor().advance_clock(AUTO_SYNC_QUIET);
    cx.run_until_parked();
    for _ in 0..8 {
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| w.tick(window, cx))
            .unwrap();
    }
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| {
            assert!(
                w.ui.cloud_sync.message.starts_with("同步完成"),
                "{}",
                w.ui.cloud_sync.message
            );
            assert!(!w.ui.cloud_sync.schedule.busy);
            assert!(!w.ui.cloud_sync.schedule.pending);
            w.watcher = None;
        })
        .unwrap();
    let files = server.files.lock().unwrap().clone();
    assert!(files.values().any(|bytes| bytes == b"revised"));
    let manifest = files
        .iter()
        .find(|(path, _)| path.ends_with("manifest.json"))
        .map(|(_, bytes)| String::from_utf8(bytes.clone()).unwrap())
        .unwrap_or_default();
    assert!(manifest.contains("keep.md"), "{manifest}");
    assert!(!manifest.contains("gone.md"), "{manifest}");
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn closing_window_starts_queued_sync_and_upload_survives_window_removal(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let server = Server::new();
    let root = std::env::temp_dir().join(format!(
        "inkstone-sync-close-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("vault")).unwrap();
    std::fs::write(root.join("vault/note.md"), "upload after close").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(root.join("vault"), root.join("recovery")).unwrap());
            w.ui.prefs.webdav = Settings {
                url: server.url.clone(),
                username: "user".into(),
                auto: true,
                ..Settings::default()
            };
            configured(w, &server.url, true, window, cx);
            w.ui.discard_workspace_on_close = true;
            w.schedule_auto_sync(true);
            w.pump_auto_sync(window, cx);
            assert!(w.ui.cloud_sync.schedule.wait.is_some());
            assert!(w.request_window_close(window, cx));
            assert!(w.ui.cloud_sync.schedule.busy);
            assert!(w.ui.cloud_sync.schedule.wait.is_none());
            // Removing the native window must not cancel the detached collector.
            window.remove_window();
        })
        .unwrap();
    cx.run_until_parked();
    assert!(handle.update(cx, |_, _, _| ()).is_err());
    assert!(
        server
            .files
            .lock()
            .unwrap()
            .values()
            .any(|bytes| bytes == b"upload after close")
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn active_sync_does_not_block_close_but_local_writes_and_conflicts_do(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.ui.cloud_sync.schedule.busy = true;
            let _sync = w.file_writes.begin();
            assert!(w.request_window_close(window, cx));
            let local_write = w.file_writes.begin();
            assert!(!w.request_window_close(window, cx));
            w.file_writes.finish(local_write);
            w.add_tab("note.md".into(), Some("saved".into()), false, window, cx);
            w.tabs[0].save.persistence.test_set_conflict(true);
            assert!(!w.request_window_close(window, cx));
        })
        .unwrap();
}

#[gpui::test]
fn disabled_auto_sync_waits_for_a_manual_request(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!(
        "inkstone-auto-off-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("vault")).unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(root.join("vault"), root.join("recovery")).unwrap());
            w.ui.prefs.webdav = Settings {
                url: "https://example.test/dav/".into(),
                username: "user".into(),
                auto: false,
                ..Settings::default()
            };
            w.apply_cloud_secret(Some(Ok(Some("secret".into()))), window, cx);
            assert!(!w.ui.cloud_sync.schedule.pending);
            w.schedule_auto_sync(true);
            w.tick(window, cx);
            assert!(!w.ui.cloud_sync.schedule.pending);
            assert!(!w.ui.cloud_sync.schedule.busy);
            let pending = w.file_writes.begin();
            let epoch = w.ui.cloud_sync.watch.epoch;
            w.ui.cloud_sync.schedule.manual();
            w.tick_cloud_sync(window, cx);
            assert!(w.ui.cloud_sync.schedule.pending);
            assert!(!w.ui.cloud_sync.schedule.busy);
            assert!(w.ui.cloud_sync.run.is_none());
            assert_eq!(w.ui.cloud_sync.watch.epoch, epoch);
            assert_eq!(w.file_writes.pending(), 1);
            assert!(!w.file_writes.operation_active());
            w.ui.cloud_sync.schedule.clear_request();
            assert!(w.file_writes.finish(pending));
            w.watcher = None;
        })
        .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
#[gpui::test]
fn idle_device_receives_periodic_and_activation_updates_but_keeps_unsaved_text(
    cx: &mut TestAppContext,
) {
    cx.update(gpui_kit::init);
    let server = Server::new();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("inkstone-remote-poll-{stamp}"));
    std::fs::create_dir_all(root.join("a")).unwrap();
    std::fs::create_dir_all(root.join("b")).unwrap();
    let a = Vault::open(root.join("a"), root.join("recovery-a")).unwrap();
    let settings = Settings {
        url: server.url.clone(),
        username: "user".into(),
        ..Settings::default()
    };
    let remote = WebDav::new(&settings, "secret").unwrap();
    remote.prepare().unwrap();
    std::fs::write(a.root.join("note.md"), "version 1").unwrap();
    sync::synchronize(&a, &remote, &remote.identity()).unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| w.load_vault(root.join("b"), window, cx))
        .unwrap();
    cx.run_until_parked();
    let now = std::time::Instant::now();
    handle
        .update(cx, |w, window, cx| {
            w.ui.prefs.webdav = settings.clone();
            configured(w, &server.url, true, window, cx);
            w.poll_remote_checks(now, false);
            assert!(!w.ui.cloud_sync.schedule.pending);
            w.poll_remote_checks(now + Duration::from_secs(300), false);
            assert!(w.ui.cloud_sync.schedule.pending);
            w.tick_cloud_sync(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(root.join("b/note.md")).unwrap(),
        "version 1"
    );
    std::fs::write(a.root.join("note.md"), "version 2").unwrap();
    sync::synchronize(&a, &remote, &remote.identity()).unwrap();
    handle
        .update(cx, |w, window, cx| {
            w.poll_remote_checks(now + Duration::from_secs(321), true);
            assert!(w.ui.cloud_sync.schedule.pending);
            w.tick_cloud_sync(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(root.join("b/note.md")).unwrap(),
        "version 2"
    );
    handle
        .update(cx, |w, window, cx| {
            w.open_note("note.md".into(), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    std::fs::write(a.root.join("note.md"), "version 3").unwrap();
    sync::synchronize(&a, &remote, &remote.identity()).unwrap();
    handle
        .update(cx, |w, window, cx| {
            w.tabs[w.active.unwrap()]
                .save
                .editor
                .clone()
                .update(cx, |s, cx| s.set_value("unsaved B", window, cx));
            w.flush_document_views(window, cx);
            w.poll_remote_checks(now + Duration::from_secs(700), true);
            w.tick_cloud_sync(window, cx);
            assert!(w.ui.cloud_sync.schedule.pending);
            assert!(!w.ui.cloud_sync.schedule.busy);
            assert!(w.tabs[w.active.unwrap()].save.persistence.is_dirty());
            w.watcher = None;
        })
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("b/note.md")).unwrap(),
        "version 2"
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[gpui::test]
fn queued_sync_can_be_cancelled_or_left_by_switching_vault(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("inkstone-sync-switch-{stamp}"));
    std::fs::create_dir_all(root.join("a")).unwrap();
    std::fs::create_dir_all(root.join("b")).unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| w.load_vault(root.join("a"), window, cx))
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            w.ui.prefs.webdav.url = "https://example.test/dav/".into();
            w.schedule_auto_sync(true);
            w.pump_auto_sync(window, cx);
            assert!(w.ui.cloud_sync.schedule.wait.is_some());
            w.cancel_queued_sync();
            assert!(!w.ui.cloud_sync.schedule.pending);
            assert!(w.ui.cloud_sync.schedule.wait.is_none());
            w.schedule_auto_sync(true);
            w.pump_auto_sync(window, cx);
            w.add_tab("note.md".into(), Some("original".into()), false, window, cx);
            let editor = w.tabs[0].save.editor.clone();
            editor.update(cx, |s, cx| s.set_value("unsaved", window, cx));
            w.flush_document_views(window, cx);
            w.load_vault(root.join("b"), window, cx);
            assert_eq!(
                w.vault.as_ref().unwrap().root,
                root.join("a").canonicalize().unwrap()
            );
            assert!(
                w.ui.cloud_sync.schedule.pending,
                "rejected switch must preserve the queue"
            );
            editor.update(cx, |s, cx| s.set_value("original", window, cx));
            w.flush_document_views(window, cx);
            w.load_vault(root.join("b"), window, cx);
            assert!(w.loading);
            assert!(!w.ui.cloud_sync.schedule.pending);
            assert!(w.ui.cloud_sync.schedule.wait.is_none());
        })
        .unwrap();
    cx.run_until_parked();
    cx.executor()
        .advance_clock(AUTO_SYNC_RETRY + AUTO_SYNC_QUIET);
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| {
            assert_eq!(
                w.vault.as_ref().unwrap().root,
                root.join("b").canonicalize().unwrap()
            );
            assert!(!w.ui.cloud_sync.schedule.pending);
            assert!(!w.ui.cloud_sync.schedule.busy);
            w.watcher = None;
        })
        .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
#[gpui::test]
fn external_binary_events_upload_and_completed_sync_events_do_not_loop(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let server = Server::new();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("inkstone-watch-upload-{stamp}"));
    std::fs::create_dir_all(root.join("local")).unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.load_vault(root.join("local"), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let (sender, receiver) = std::sync::mpsc::channel();
    let path = root
        .join("local")
        .canonicalize()
        .unwrap()
        .join("external.bin");
    std::fs::write(&path, [0, 9, 255]).unwrap();
    handle
        .update(cx, |w, window, cx| {
            w.watcher = None;
            w.watch_events = Some(receiver);
            w.ui.prefs.webdav = Settings {
                url: server.url.clone(),
                username: "user".into(),
                ..Settings::default()
            };
            configured(w, &server.url, true, window, cx);
            sender
                .send(Ok(notify::Event::new(notify::EventKind::Modify(
                    notify::event::ModifyKind::Any,
                ))
                .add_path(path.clone())))
                .unwrap();
            w.tick(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, cx| {
            w.tick_sync_watch_at(std::time::Instant::now() + Duration::from_secs(6), cx)
        })
        .unwrap();
    cx.run_until_parked();
    for _ in 0..4 {
        handle
            .update(cx, |w, window, cx| w.tick(window, cx))
            .unwrap();
        cx.run_until_parked();
    }
    assert!(
        server
            .files
            .lock()
            .unwrap()
            .values()
            .any(|bytes| bytes == &[0, 9, 255])
    );
    handle
        .update(cx, |w, window, cx| {
            assert!(!w.ui.cloud_sync.schedule.pending);
            assert!(!w.ui.cloud_sync.schedule.busy);
            sender
                .send(Ok(notify::Event::new(notify::EventKind::Modify(
                    notify::event::ModifyKind::Any,
                ))
                .add_path(path)))
                .unwrap();
            w.tick(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, cx| {
            w.tick_sync_watch_at(std::time::Instant::now() + Duration::from_secs(6), cx)
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| {
            assert!(
                !w.ui.cloud_sync.schedule.pending,
                "unchanged sync output must not queue a new transfer"
            );
            assert!(!w.ui.cloud_sync.schedule.again);
        })
        .unwrap();
    let completed = handle
        .update(cx, |w, _, cx| {
            let completed =
                w.ui.cloud_sync
                    .last_success
                    .expect("successful HTTP sync records time");
            assert!(!w.sync_success_label().contains("暂无"));
            w.load_sync_success(cx);
            assert_eq!(w.ui.cloud_sync.last_success, None);
            completed
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, cx| {
            assert_eq!(w.ui.cloud_sync.last_success, Some(completed));
            // A result for the old account must not appear under the next account.
            w.load_sync_success(cx);
            w.ui.prefs.webdav.username = "another-account".into();
            w.load_sync_success(cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| {
            assert_eq!(w.ui.cloud_sync.last_success, None);
            assert!(w.sync_success_label().contains("暂无时间记录"));
        })
        .unwrap();
    // Cancellation invalidates a classification already running in the background.
    std::fs::write(root.join("local/external.bin"), [1, 2, 3]).unwrap();
    handle
        .update(cx, |w, _, cx| {
            w.note_sync_watch_paths(vec![PathBuf::from("external.bin")]);
            w.tick_sync_watch_at(std::time::Instant::now() + Duration::from_secs(6), cx);
            w.cancel_queued_sync();
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| {
            assert!(!w.ui.cloud_sync.schedule.pending);
            assert!(!w.ui.cloud_sync.schedule.again);
        })
        .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
#[gpui::test]
fn offline_retry_preserves_backoff_and_converges_after_reconnection(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let server = Server::new();
    server.offline.store(true, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "inkstone-offline-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("local")).unwrap();
    std::fs::write(root.join("local/note.md"), "before").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(root.join("local"), root.join("recovery")).unwrap());
            w.ui.prefs.webdav = Settings {
                url: server.url.clone(),
                username: "user".into(),
                ..Settings::default()
            };
            configured(w, &server.url, true, window, cx);
            w.schedule_auto_sync(false);
            w.tick_cloud_sync(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert!(!w.ui.cloud_sync.schedule.busy);
            assert!(w.ui.cloud_sync.message.starts_with("同步未完成"));
            assert!(w.ui.cloud_sync.last_success.is_none());
            assert!(w.ui.cloud_sync.scheduling_label().contains("重试"));
            w.pump_auto_sync(window, cx);
            assert!(w.ui.cloud_sync.schedule.wait.is_some());
            w.schedule_auto_sync(true);
            w.pump_auto_sync(window, cx);
            assert!(w.ui.cloud_sync.schedule.retry_waiting());
            assert!(!w.ui.cloud_sync.schedule.defer_quiet);
        })
        .unwrap();
    std::fs::write(root.join("local/note.md"), "latest while offline").unwrap();
    server.offline.store(false, Ordering::Relaxed);
    cx.executor().advance_clock(AUTO_SYNC_QUIET);
    cx.run_until_parked();
    assert!(
        server.files.lock().unwrap().is_empty(),
        "local edits must not shorten retry backoff"
    );
    cx.executor()
        .advance_clock(AUTO_SYNC_RETRY - AUTO_SYNC_QUIET);
    cx.run_until_parked();
    for _ in 0..4 {
        handle
            .update(cx, |w, window, cx| w.tick(window, cx))
            .unwrap();
        cx.run_until_parked();
    }
    handle
        .update(cx, |w, _, _| {
            assert!(
                w.ui.cloud_sync.message.starts_with("同步完成"),
                "{}",
                w.ui.cloud_sync.message
            );
            assert!(w.ui.cloud_sync.last_success.is_some());
            assert_eq!(w.ui.cloud_sync.scheduling_label(), "当前没有同步任务");
        })
        .unwrap();
    assert!(
        server
            .files
            .lock()
            .unwrap()
            .values()
            .any(|bytes| bytes == b"latest while offline")
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[gpui::test]
fn cancelling_running_sync_waits_for_worker_and_does_not_retry(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let server = Server::new();
    let root = std::env::temp_dir().join(format!(
        "inkstone-cancel-ui-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("local")).unwrap();
    std::fs::write(root.join("local/note.md"), "local").unwrap();
    let handle = cx.add_window(Workspace::new);
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(root.join("local"), root.join("recovery")).unwrap());
            w.ui.prefs.webdav = Settings {
                url: server.url.clone(),
                username: "user".into(),
                ..Settings::default()
            };
            configured(w, &server.url, true, window, cx);
            w.schedule_auto_sync(false);
            w.tick_cloud_sync(window, cx);
            w.cancel_running_sync(cx);
            assert!(w.ui.cloud_sync.schedule.busy);
            assert!(w.file_writes.operation_active());
            assert!(w.file_writes.pending() > 0);
            assert!(w.ui.cloud_sync.scheduling_label().contains("正在取消"));
            assert!(!w.ui.cloud_sync.schedule.pending);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            assert!(!w.ui.cloud_sync.schedule.busy);
            assert!(!w.file_writes.operation_active());
            assert_eq!(w.file_writes.pending(), 0);
            assert!(w.ui.cloud_sync.message.starts_with("本次同步已取消"));
            assert!(w.ui.cloud_sync.run.is_none());
            assert!(w.ui.cloud_sync.last_success.is_none());
            w.pump_auto_sync(window, cx);
            assert!(!w.ui.cloud_sync.schedule.retry_waiting());
        })
        .unwrap();
    cx.executor().advance_clock(AUTO_SYNC_RETRY);
    cx.run_until_parked();
    assert!(
        !server
            .files
            .lock()
            .unwrap()
            .keys()
            .any(|p| p.ends_with("manifest.json"))
    );
    assert_eq!(
        std::fs::read_to_string(root.join("local/note.md")).unwrap(),
        "local"
    );
    handle
        .update(cx, |w, window, cx| w.request_cloud_sync(window, cx))
        .unwrap();
    for _ in 0..4 {
        cx.run_until_parked();
        handle
            .update(cx, |w, window, cx| w.tick(window, cx))
            .unwrap();
    }
    cx.run_until_parked();
    handle
        .update(cx, |w, _, _| {
            assert!(w.ui.cloud_sync.last_success.is_some());
            assert!(!w.ui.cloud_sync.schedule.busy);
        })
        .unwrap();
    assert!(
        server
            .files
            .lock()
            .unwrap()
            .values()
            .any(|bytes| bytes == b"local")
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[gpui::test]
fn settings_input_tab_leaves_field_without_editing_and_editor_tab_still_indents(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        // Match the application binding installed by main, including Root actions.
        cx.bind_keys([KeyBinding::new("escape", ClosePalette, None)]);
    });
    let root = std::env::temp_dir().join(format!(
        "inkstone-form-tab-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("local")).unwrap();
    let mut workspace = None;
    let (_, visual) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| Workspace::new(window, cx));
        workspace = Some(view.clone());
        gpui_component::Root::new(view, window, cx)
    });
    let handle = workspace.unwrap();
    visual.run_until_parked();
    let editor = handle.update_in(&mut *visual, |w, window, cx| {
        w.vault = Some(Vault::open(root.join("local"), root.join("recovery")).unwrap());
        w.add_tab("keyboard.md".into(), Some("word".into()), false, window, cx);
        let editor = w.current_pane().unwrap().read(cx).editor.clone();
        editor.update(cx, |s, cx| s.set_selected_range(0..0, cx));
        w.ui.settings = true;
        editor
    });
    for field in 0..5 {
        let input = handle.update_in(&mut *visual, |w, window, cx| {
            w.ui.settings_filter
                .update(cx, |s, cx| s.set_value("", window, cx));
            w.ui.settings_tab = match field {
                0 => 0,
                1 => 1,
                _ => 8,
            };
            let input = match field {
                0 => w.ui.settings_filter.clone(),
                1 => w.ui.hotkey_filter.clone(),
                2 => w.ui.cloud_sync.url.clone(),
                3 => w.ui.cloud_sync.username.clone(),
                _ => w.ui.cloud_sync.password.clone(),
            };
            input.update(cx, |s, cx| s.set_value("测试 text", window, cx));
            input
        });
        for key in ["tab", "shift-tab"] {
            handle.update_in(&mut *visual, |_, window, cx| {
                window.focus(&input.read(cx).focus_handle(cx), cx)
            });
            visual.update(|window, cx| window.draw(cx).clear(cx));
            let keystroke = Keystroke::parse(key).unwrap();
            visual.simulate_event(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            });
            visual.simulate_event(KeyUpEvent { keystroke });
            visual.update(|window, cx| window.draw(cx).clear(cx));
            handle.update_in(&mut *visual, |w, window, cx| {
                assert!(
                    !input.read(cx).focus_handle(cx).is_focused(window),
                    "{key} must leave field {field}"
                );
                assert!(w.ui.modal_focus.contains_focused(window, cx));
                assert_eq!(input.read(cx).value().as_ref(), "测试 text");
            });
        }
    }
    visual.simulate_platform_keystrokes("escape");
    visual.update(|window, cx| window.draw(cx).clear(cx));
    handle.update_in(&mut *visual, |w, window, cx| {
        assert!(!w.ui.settings, "Escape must close the settings dialog");
        assert!(gpui_base::active_focus_trap(window, cx).is_none());
        assert!(editor.read(cx).focus_handle(cx).is_focused(window));
        assert_eq!(editor.read(cx).value().as_ref(), "word");
    });
    let keystroke = Keystroke::parse("tab").unwrap();
    visual.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    visual.simulate_event(KeyUpEvent { keystroke });
    handle.update_in(&mut *visual, |_, window, cx| {
        assert!(editor.read(cx).focus_handle(cx).is_focused(window))
    });
    editor.read_with(&*visual, |s, _| {
        assert!(s.value().ends_with("word") && s.value().len() > 4);
        assert_eq!(s.value().trim(), "word");
    });
    visual.simulate_platform_keystrokes("ctrl-z");
    editor.read_with(&*visual, |s, _| assert_eq!(s.value().as_ref(), "word"));
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn tabbing_through_cloud_fields_reveals_them_in_small_settings_window(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!(
        "inkstone-focus-reveal-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("local")).unwrap();
    let handle = cx.add_window(Workspace::new);
    cx.run_until_parked();
    handle
        .update(cx, |w, window, cx| {
            w.vault = Some(Vault::open(root.join("local"), root.join("recovery")).unwrap());
            w.ui.settings = true;
            w.ui.settings_tab = 8;
            window.focus(&w.ui.cloud_sync.url.read(cx).focus_handle(cx), cx);
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(800.), px(500.)));
    visual.update(|window, _| window.set_rem_size(px(24.)));
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let viewport = handle
        .update(&mut visual, |w, _, _| w.ui.settings_scroll.bounds())
        .unwrap();
    assert!(
        visual
            .debug_bounds("webdav-password-field")
            .unwrap()
            .bottom()
            > viewport.bottom(),
        "fixture must initially hide the password"
    );
    for (key, selector) in [
        ("tab", "webdav-username-field"),
        ("tab", "webdav-password-field"),
        ("tab", "webdav-actions"),
        ("tab", "webdav-actions"),
        ("tab", "webdav-auto-control"),
        ("tab", "webdav-poll-control"),
        ("tab", "cloud-capacity-control"),
        ("tab", "cloud-cleanup-preview-control"),
        ("shift-tab", "cloud-capacity-control"),
        ("shift-tab", "webdav-poll-control"),
        ("shift-tab", "webdav-auto-control"),
        ("shift-tab", "webdav-actions"),
        ("shift-tab", "webdav-actions"),
        ("shift-tab", "webdav-password-field"),
        ("shift-tab", "webdav-username-field"),
        ("shift-tab", "webdav-url-field"),
    ] {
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
        let bounds = visual.debug_bounds(selector).unwrap();
        assert!(
            bounds.top() >= viewport.top() && bounds.bottom() <= viewport.bottom(),
            "{key}: {selector} {bounds:?} outside {viewport:?}"
        );
        handle
            .update(&mut visual, |w, window, cx| {
                let input = match selector {
                    "webdav-url-field" => &w.ui.cloud_sync.url,
                    "webdav-username-field" => &w.ui.cloud_sync.username,
                    "webdav-password-field" => &w.ui.cloud_sync.password,
                    _ => return,
                };
                assert!(input.read(cx).focus_handle(cx).is_focused(window));
            })
            .unwrap();
    }
    // A user can scroll away from the focused field; redraw must not fight it.
    handle
        .update(&mut visual, |w, _, _| {
            w.ui.settings_scroll.scroll_to_bottom()
        })
        .unwrap();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let offset = handle
        .update(&mut visual, |w, _, _| w.ui.settings_scroll.offset())
        .unwrap();
    assert!(visual.debug_bounds("webdav-url-field").unwrap().top() < viewport.top());
    for _ in 0..3 {
        visual.update(|window, cx| window.draw(cx).clear(cx));
    }
    handle
        .update(&mut visual, |w, _, _| {
            assert_eq!(w.ui.settings_scroll.offset(), offset)
        })
        .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
