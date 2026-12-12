mod accessible_text;
mod activity_trace;
mod agent;
mod file_drop;
mod file_sync;
mod file_undo;
mod file_writes;
mod focus_reveal;
mod folder_list;
mod history_catalog;
mod left_sidebar;
mod links;
mod modal_ui;
mod note_files;
mod note_open;
mod notifications;
mod paper_tasks;
mod pdf_parse;
mod property_editor;
mod ratings;
mod right_sidebar;
mod save_coordinator;
mod save_state;
mod saving;
mod search;
mod session;
mod settings_save;
mod settings_ui;
pub(crate) mod star_picker;
mod tabs;
#[cfg(test)]
mod tests;

use file_sync::make_tree;
#[cfg(test)]
use file_sync::refresh_created_index;
mod appearance;
mod attachment_properties;
mod attachments;
mod background_tasks;
mod backup_capacity;
mod backups;
mod bookmarks;
mod bulk_edit;
mod cloud_sync;
mod commands;
mod conflicts;
mod document;
mod drafts;
mod exports;
mod extras;
mod file_settings;
mod hotkeys;
mod image_preview;
mod link_health;
mod link_updates;
mod navigation;
pub(crate) mod pdf_preview;
mod recent_vault;
mod recovery;
mod recovery_metadata;
mod recovery_ui;
mod remote_check;
mod search_tools;
mod sync_recovery;
mod table_editor;
mod tree_name;
mod ui;
mod updates;
mod views;
mod webdav_secret;
mod welcome;
use crate::editor::{EditorEvent, EditorPane};
use gpui::{prelude::*, *};
use gpui_component::{
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement,
    tree::{TreeItem, TreeState},
};
use inkstone_core::index::{Index, Resolution, SearchHit};
use inkstone_core::vault::{
    RecoveryEntry, RecoverySummary, Vault, VaultError, is_markdown, is_pdf,
};
use notify::{RecursiveMode, Watcher};
use std::sync::Arc;
use std::{path::PathBuf, time::Duration};
type LinkEdits = Vec<(PathBuf, String, String)>;

actions!(
    inkstone,
    [
        AgentAsk,
        AgentPolish,
        AgentSummary,
        Save,
        SaveAll,
        OpenVault,
        QuickOpen,
        FullSearch,
        CommandPalette,
        NewNote,
        CloseTab,
        ClosePalette,
        ToggleLeft,
        ToggleRight,
        Settings,
        NavigateBack,
        NavigateForward,
        NextTab,
        PreviousTab,
        ReopenTab,
        ToggleReading,
        RenameNote,
        UndoFileOperation,
        Bold,
        Italic,
        InsertLink,
        NewTab,
        SplitRight,
        SplitDown,
        ToggleTaskLine
    ]
);

#[derive(Clone)]
enum TabPreview {
    Image(Entity<image_preview::Preview>),
    Pdf(Entity<pdf_preview::Reader>),
}

struct Tab {
    attachment_properties: Option<attachment_properties::AttachmentProperties>,
    preview: Option<TabPreview>,
    id: usize,
    pinned: bool,
    path: PathBuf,
    pane: Entity<EditorPane>,
    save: std::rc::Rc<document::DocumentState>,
    synced_text: SharedString,
    _subscription: Option<Subscription>,
    _links: Subscription,
    _focus: Subscription,
}
#[derive(Clone)]
enum JumpTarget {
    Offset(usize),
    Citation {
        range: std::ops::Range<usize>,
        hash: String,
    },
}

pub struct Workspace {
    background_tasks: background_tasks::Queue,
    agent: agent::State,
    updates: updates::State,
    activity_trace: Option<activity_trace::ActivityTrace>,
    settings_save: settings_save::State,
    file_writes: file_writes::FileWrites,
    file_history: file_undo::FileHistory,
    #[cfg(target_os = "macos")]
    quit_requested: bool,
    vault: Option<Vault>,
    standalone: bool,
    files: Vec<PathBuf>,
    tabs: Vec<Tab>,
    active: Option<usize>,
    next_id: usize,
    generation: u64,
    navigation_generation: u64,
    name: Entity<InputState>,
    notifications: notifications::Notifications,
    loading: bool,
    startup_pending: bool,
    _timer: Task<()>,
    watcher: Option<notify::RecommendedWatcher>,
    watch_events: Option<std::sync::mpsc::Receiver<notify::Result<notify::Event>>>,
    refresh_requested: bool,
    refreshing: bool,
    recoveries: Vec<RecoverySummary>,
    recoveries_loading: bool,
    folder_metadata: folder_list::Metadata,
    index: Arc<Index>,
    link_paths: std::collections::HashMap<
        Option<PathBuf>,
        std::sync::Weak<Vec<crate::editor_links::CompletionPath>>,
    >,
    link_paths_key: Option<(Arc<Index>, inkstone_core::locations::LinkFormat, bool)>,
    search: Entity<InputState>,
    search_results: Vec<SearchHit>,
    search_revision: u64,
    search_jobs: search::Jobs,
    fulltext: bool,
    _search_subscription: Subscription,
    _name_subscription: Subscription,
    _tree_subscription: Subscription,
    pending_jump: Option<(PathBuf, JumpTarget)>,
    pending_navigation: Option<navigation::PendingNavigation>,
    backlinks: Vec<PathBuf>,
    backlink_scroll: UniformListScrollHandle,
    tree: Entity<TreeState>,
    tree_files: Vec<PathBuf>,
    command_open: bool,
    changed_paths: std::collections::BTreeSet<PathBuf>,
    known_writes: std::collections::BTreeMap<PathBuf, String>,
    rescan: bool,
    structure_changed: bool,
    folder_revision: u64,
    ui: ui::UiState,
    views: views::Views,
}
#[cfg(not(test))]
fn app_dir() -> PathBuf {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    base.unwrap_or_else(std::env::temp_dir).join("Inkstone")
}
#[cfg(test)]
fn app_dir() -> PathBuf {
    std::env::temp_dir().join(format!("inkstone-ui-test-{}", std::process::id()))
}
impl Workspace {
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.poll_agent(window, cx);
        self.poll_update_progress(cx);
        let mut sync_paths = Vec::new();
        if let Some(receiver) = &self.watch_events {
            for event in receiver.try_iter() {
                match event {
                    Ok(event) if event.need_rescan() => {
                        sync_paths.push(PathBuf::new());
                        self.refresh_requested = true;
                        self.rescan = true;
                    }
                    Ok(event)
                        if !matches!(event.kind, notify::EventKind::Access(_))
                            && event.paths.iter().any(|p| {
                                !p.components().any(|c| {
                                    c.as_os_str().to_string_lossy().starts_with(".inkstone-")
                                })
                            }) =>
                    {
                        self.refresh_requested = true;
                        for path in event.paths {
                            if let Some(relative) = self
                                .vault
                                .as_ref()
                                .and_then(|v| path.strip_prefix(&v.root).ok())
                            {
                                sync_paths.push(relative.to_path_buf());
                            }
                            if path
                                .components()
                                .any(|c| c.as_os_str().to_string_lossy().starts_with(".inkstone-"))
                            {
                                continue;
                            }
                            if matches!(
                                event.kind,
                                notify::EventKind::Create(_)
                                    | notify::EventKind::Remove(_)
                                    | notify::EventKind::Modify(notify::event::ModifyKind::Name(_))
                            ) {
                                self.structure_changed = true;
                            }
                            if is_markdown(&path) {
                                if let Some(relative) = self
                                    .vault
                                    .as_ref()
                                    .and_then(|v| path.strip_prefix(&v.root).ok())
                                {
                                    self.changed_paths.insert(relative.to_path_buf());
                                } else {
                                    self.rescan = true;
                                }
                            } else if !matches!(event.kind, notify::EventKind::Create(_)) {
                                // A renamed or removed directory is not a content change.
                                // Reconcile the tree from a file listing; do not reread every note.
                                self.structure_changed = true;
                            }
                        }
                    }
                    Err(error) => {
                        // An error may have dropped path events. Reconcile once from disk.
                        self.rescan = true;
                        self.refresh_requested = true;
                        sync_paths.push(PathBuf::new());
                        self.notifications.publish(format!("文件监听错误：{error}"));
                        cx.notify();
                    }
                    _ => (),
                }
            }
        }
        self.note_sync_watch_paths(sync_paths);
        self.tick_sync_watch(cx);
        if self.refresh_requested && !self.refreshing {
            self.refresh(window, cx);
        }
        // Navigation saves its own source. Closing a tab must not flush unrelated drafts.
        if self.ui.window_close_requested {
            self.save_pending(window, cx);
        } else if !self.ui.close_pending.is_empty() {
            for id in self.ui.close_pending.clone() {
                self.save_pending_note(Some(id), window, cx);
            }
        }
        self.tick_drafts(cx);
        if self.ui.search_drafts_changed {
            self.run_search(cx);
        }
        self.finish_pending_navigation(window, cx);
        self.finish_pending_closes(window, cx);
        self.persist_workspace(cx);
        self.pump_auto_sync(window, cx);
        self.tick_cloud_sync(window, cx);
        self.tick_backups(window, cx);
        self.finish_window_close(window, cx);
    }
}
