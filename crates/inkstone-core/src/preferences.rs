//! Local workspace preferences. Note contents always remain in the vault.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSearch {
    pub query: String,
    pub case_sensitive: bool,
    pub sort_by: crate::file_order::SortBy,
    pub descending: bool,
}

/// A semantic destination, resolved again when opened rather than storing a stale offset.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BookmarkAnchor {
    Heading { title: String, occurrence: usize },
    Block { id: String },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnchorBookmark {
    pub path: PathBuf,
    pub anchor: BookmarkAnchor,
}
impl AnchorBookmark {
    pub fn label(&self) -> String {
        match &self.anchor {
            BookmarkAnchor::Heading { title, occurrence } => {
                if *occurrence == 0 {
                    format!("{} # {}", self.path.display(), title)
                } else {
                    format!(
                        "{} # {} ({})",
                        self.path.display(),
                        title,
                        *occurrence as u128 + 1
                    )
                }
            }
            BookmarkAnchor::Block { id } => format!("{} # ^{}", self.path.display(), id),
        }
    }
    pub fn offset(&self, parsed: &crate::index::ParsedNote) -> Option<usize> {
        match &self.anchor {
            BookmarkAnchor::Heading { title, occurrence } => parsed
                .headings
                .iter()
                .filter(|h| &h.title == title)
                .nth(*occurrence)
                .map(|h| h.offset),
            BookmarkAnchor::Block { id } => parsed
                .blocks
                .iter()
                .find(|b| &b.id == id)
                .map(|b| b.range.start),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}
impl ThemeMode {
    pub fn is_light(self, system_light: bool) -> bool {
        match self {
            Self::System => system_light,
            Self::Light => true,
            Self::Dark => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReadingPosition {
    pub block: usize,
    pub offset: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewState {
    pub path: PathBuf,
    pub pinned: Option<bool>,
    pub reading: bool,
    pub live: bool,
    pub selection: std::ops::Range<usize>,
    pub scroll_x: f32,
    pub scroll_y: f32,
    pub folded_lines: Vec<usize>,
    pub reading_position: Option<ReadingPosition>,
    pub callout_states: std::collections::BTreeMap<u64, bool>,
}
impl Default for ViewState {
    fn default() -> Self {
        Self {
            path: PathBuf::new(),
            pinned: None,
            reading: false,
            live: true,
            selection: 0..0,
            scroll_x: 0.,
            scroll_y: 0.,
            folded_lines: vec![],
            reading_position: None,
            callout_states: Default::default(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub pdf_auto_import: bool,
    pub pdf_layout: bool,
    pub pdf_tables: bool,
    pub pdf_ocr: bool,
    pub pdf_formulas: bool,
    pub saved_searches: Vec<SavedSearch>,
    pub backup: crate::vault::backup::Preferences,
    pub webdav: crate::vault::sync::Settings,
    pub history: crate::vault::Retention,
    pub property_types: std::collections::BTreeMap<String, crate::properties::Kind>,
    pub hotkeys: std::collections::BTreeMap<usize, Vec<String>>,
    pub locations: crate::locations::Locations,
    pub always_update_links: bool,
    pub link_format: crate::locations::LinkFormat,
    pub use_markdown_links: bool,
    pub auto_reveal_file: bool,
    pub light: bool,
    pub theme: ThemeMode,
    pub font_size: f32,
    pub line_spacing: f32,
    pub quick_font_size: bool,
    pub interface_font: String,
    pub text_font: String,
    pub monospace_font: String,
    pub line_numbers: bool,
    pub readable_width: bool,
    pub text_width: f32,
    pub strict_line_breaks: bool,
    pub default_live_preview: bool,
    pub default_reading: bool,
    pub use_tabs: bool,
    pub show_indent_guides: bool,
    pub auto_pair_brackets: bool,
    pub auto_pair_markdown: bool,
    pub smart_lists: bool,
    pub fold_headings: bool,
    pub fold_indentation: bool,
    pub tab_size: usize,
    pub show_inline_title: bool,
    pub show_view_header: bool,
    pub expanded_folders: Vec<PathBuf>,
    pub left_open: bool,
    pub right_open: bool,
    pub left_panel: usize,
    pub right_panel: usize,
    pub search_query: String,
    pub search_case_sensitive: bool,
    pub search_sort_by: crate::file_order::SortBy,
    pub search_descending: bool,
    pub left_width: f32,
    pub right_width: f32,
    /// Visible folder columns in display order. The empty key denotes the filename.
    pub folder_columns: Vec<String>,
    /// Relative shares of space above the minimum width, including hidden columns.
    pub folder_column_weights: std::collections::BTreeMap<String, f32>,
    /// Legacy half-star scores awaiting migration into file properties.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub file_ratings: std::collections::BTreeMap<PathBuf, u8>,
    pub sort_descending: bool,
    pub sort_by: crate::file_order::SortBy,
    pub bookmarks: Vec<PathBuf>,
    pub numbered_notes: std::collections::BTreeSet<PathBuf>,
    pub anchor_bookmarks: Vec<AnchorBookmark>,
    pub pinned_paths: Vec<PathBuf>,
    pub open_paths: Vec<PathBuf>,
    pub active_path: Option<PathBuf>,
    pub active_tab_index: Option<usize>,
    pub views: Vec<ViewState>,
    pub split_view: Option<ViewState>,
    pub main_path: Option<PathBuf>,
    pub main_tab_index: Option<usize>,
    pub split_source_tab_index: Option<usize>,
    pub split_vertical: bool,
    pub split_focused: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            pdf_auto_import: true,
            pdf_layout: true,
            pdf_tables: true,
            pdf_ocr: false,
            pdf_formulas: false,
            saved_searches: vec![],
            backup: Default::default(),
            webdav: Default::default(),
            history: Default::default(),
            property_types: Default::default(),
            hotkeys: Default::default(),
            locations: Default::default(),
            always_update_links: false,
            link_format: Default::default(),
            use_markdown_links: false,
            auto_reveal_file: true,
            light: false,
            theme: ThemeMode::System,
            font_size: 16.,
            line_spacing: 1.5,
            quick_font_size: false,
            interface_font: String::new(),
            text_font: String::new(),
            monospace_font: String::new(),
            line_numbers: false,
            readable_width: true,
            text_width: 700.,
            strict_line_breaks: false,
            default_live_preview: true,
            default_reading: false,
            use_tabs: true,
            show_indent_guides: true,
            auto_pair_brackets: true,
            auto_pair_markdown: true,
            smart_lists: true,
            fold_headings: true,
            fold_indentation: true,
            tab_size: 4,
            show_inline_title: true,
            show_view_header: true,
            expanded_folders: vec![],
            left_open: true,
            right_open: true,
            left_panel: 0,
            right_panel: 0,
            search_query: String::new(),
            search_case_sensitive: false,
            search_sort_by: Default::default(),
            search_descending: false,
            left_width: 250.,
            right_width: 260.,
            folder_columns: [
                "",
                "title",
                "authors",
                "year",
                "publication",
                crate::properties::RATING,
            ]
            .map(str::to_owned)
            .to_vec(),
            folder_column_weights: Default::default(),
            file_ratings: Default::default(),
            sort_descending: false,
            sort_by: Default::default(),
            bookmarks: vec![],
            numbered_notes: Default::default(),
            anchor_bookmarks: vec![],
            pinned_paths: vec![],
            open_paths: vec![],
            active_path: None,
            active_tab_index: None,
            views: vec![],
            split_view: None,
            main_path: None,
            main_tab_index: None,
            split_source_tab_index: None,
            split_vertical: false,
            split_focused: false,
        }
    }
}

impl Preferences {
    pub fn load(path: &Path) -> Self {
        Self::load_with_warning(path).0
    }
    pub fn load_with_warning(path: &Path) -> (Self, Option<String>) {
        let read_valid = |path: &Path| -> Option<(Self, bool)> {
            let json: serde_json::Value =
                serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
            let legacy_theme = json.get("theme").is_none() && json.get("light").is_some();
            Some((serde_json::from_value(json).ok()?, legacy_theme))
        };
        let main = read_valid(path);
        let backup = if main.is_none() {
            read_valid(&path.with_extension("backup"))
        } else {
            None
        };
        let warning = if backup.is_some() {
            Some("工作区配置无法读取，已从备份恢复；原配置会保留供检查。".into())
        } else if main.is_none() && (path.exists() || path.with_extension("backup").exists()) {
            Some("工作区配置和备份无法读取，已使用默认设置；原文件会保留供检查。".into())
        } else {
            None
        };
        let (mut value, legacy_theme) = main.or(backup).unwrap_or_default();
        if value.folder_columns.iter().any(|key| key == "\0rating") {
            value
                .folder_columns
                .retain(|key| key != crate::properties::RATING);
            for key in &mut value.folder_columns {
                if key == "\0rating" {
                    *key = crate::properties::RATING.to_owned();
                }
            }
        }
        if let Some(weight) = value.folder_column_weights.remove("\0rating") {
            value
                .folder_column_weights
                .insert(crate::properties::RATING.into(), weight);
        }
        if legacy_theme {
            value.theme = if value.light {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            };
        }
        value.font_size = value.font_size.clamp(10., 30.);
        value.text_width = value.text_width.clamp(240., 2400.);
        value.line_spacing = value.line_spacing.clamp(1., 3.);
        value.tab_size = value.tab_size.clamp(2, 8);
        value.left_width = value.left_width.clamp(180., 500.);
        value.right_width = value.right_width.clamp(180., 500.);
        if value.left_panel > 2 {
            value.left_panel = 0;
        }
        if value.right_panel == 3 || value.right_panel > 4 {
            value.right_panel = 0;
        }
        (value, warning)
    }
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(parent)?;
        // Own this attempt's temporary file; another save may still be in flight.
        let mut pending = tempfile::Builder::new()
            .prefix(".inkstone-settings-")
            .tempfile_in(parent)?;
        std::io::Write::write_all(&mut pending, &serde_json::to_vec_pretty(self)?)?;
        pending.as_file().sync_all()?;
        // A retained backup keeps the previous session available if replacement fails.
        if path.exists() {
            let bytes = std::fs::read(path)?;
            if serde_json::from_slice::<Self>(&bytes).is_ok() {
                std::fs::copy(path, path.with_extension("backup"))?;
                std::fs::OpenOptions::new()
                    .write(true)
                    .open(path.with_extension("backup"))?
                    .sync_all()?;
            } else {
                // Never replace the last valid backup with a corrupt main file.
                let stamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos();
                let corrupt =
                    path.with_extension(format!("corrupt-{}-{stamp}", std::process::id()));
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(corrupt)?;
                std::io::Write::write_all(&mut file, &bytes)?;
                file.sync_all()?;
            }
        }
        pending.persist(path).map_err(|error| error.error)?;
        #[cfg(unix)]
        std::fs::File::open(parent)?.sync_all()?;
        Ok(())
    }
}

#[derive(Clone, Default, Debug)]
pub struct Navigation {
    pub entries: Vec<NavigationEntry>,
    pub cursor: usize,
}
#[derive(Clone, Debug)]
pub struct NavigationEntry {
    pub path: PathBuf,
    pub state: Option<ViewState>,
}
impl Navigation {
    pub fn record_at(&mut self, index: usize, state: ViewState) {
        if let Some(entry) = self.entries.get_mut(index)
            && entry.path == state.path
        {
            entry.state = Some(state);
        }
    }
    pub fn current_state(&self) -> Option<&ViewState> {
        self.entries.get(self.cursor)?.state.as_ref()
    }
    pub fn visit(&mut self, path: PathBuf) {
        if self
            .entries
            .get(self.cursor)
            .is_some_and(|entry| entry.path == path)
        {
            return;
        }
        if !self.entries.is_empty() {
            self.entries.truncate(self.cursor + 1);
        }
        self.entries.push(NavigationEntry { path, state: None });
        if self.entries.len() > 200 {
            self.entries.remove(0);
        }
        self.cursor = self.entries.len() - 1;
    }
    pub fn back(&mut self) -> Option<PathBuf> {
        if self.cursor == 0 {
            return None;
        }
        self.cursor -= 1;
        self.entries
            .get(self.cursor)
            .map(|entry| entry.path.clone())
    }
    pub fn forward(&mut self) -> Option<PathBuf> {
        if self.cursor + 1 >= self.entries.len() {
            return None;
        }
        self.cursor += 1;
        self.entries
            .get(self.cursor)
            .map(|entry| entry.path.clone())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn heading_numbering_preferences_default_off_and_round_trip_per_note() {
        let mut prefs: Preferences = serde_json::from_str("{}").unwrap();
        assert!(prefs.numbered_notes.is_empty());
        prefs.numbered_notes.insert("目录/文章.md".into());
        let recovered: Preferences =
            serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
        assert!(
            recovered
                .numbered_notes
                .contains(std::path::Path::new("目录/文章.md"))
        );
        assert!(
            !recovered
                .numbered_notes
                .contains(std::path::Path::new("其他.md"))
        );
    }

    #[test]
    fn saving_owns_its_temporary_file_and_cleans_up_failed_replacements() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("workspace.json");
        let pending = path.with_extension("pending");
        std::fs::write(&pending, b"another writer's temporary contents").unwrap();
        let prefs = Preferences {
            font_size: 23.,
            ..Default::default()
        };
        prefs.save(&path).unwrap();
        assert_eq!(Preferences::load(&path).font_size, 23.);
        assert_eq!(
            std::fs::read(&pending).unwrap(),
            b"another writer's temporary contents"
        );
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(prefs.save(&path).is_err());
        let mut names: Vec<_> = std::fs::read_dir(root.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(names, ["workspace.json", "workspace.pending"]);
        assert_eq!(
            std::fs::read(&pending).unwrap(),
            b"another writer's temporary contents"
        );
    }

    #[test]
    fn corrupt_config_recovers_backup_and_preserves_damaged_bytes() {
        let root =
            std::env::temp_dir().join(format!("inkstone-config-recovery-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("workspace.json");
        let prefs = Preferences {
            font_size: 23.,
            bookmarks: vec!["important.md".into()],
            ..Default::default()
        };
        prefs.save(&path).unwrap();
        prefs.save(&path).unwrap();
        std::fs::write(&path, b"broken-json").unwrap();
        let (recovered, warning) = Preferences::load_with_warning(&path);
        assert_eq!(recovered.font_size, 23.);
        assert_eq!(recovered.bookmarks, prefs.bookmarks);
        assert!(warning.is_some());
        recovered.save(&path).unwrap();
        assert_eq!(
            Preferences::load(&path.with_extension("backup")).font_size,
            23.
        );
        assert!(std::fs::read_dir(&root).unwrap().any(|e| {
            let path = e.unwrap().path();
            path.extension()
                .is_some_and(|e| e.to_string_lossy().starts_with("corrupt-"))
                && std::fs::read(path).unwrap() == b"broken-json"
        }));
        assert!(Preferences::load_with_warning(&path).1.is_none());
        std::fs::remove_file(&path).unwrap();
        assert_eq!(Preferences::load(&path).font_size, 23.);
        std::fs::write(&path, r#"{"font_size":"wrong type"}"#).unwrap();
        assert_eq!(Preferences::load(&path).font_size, 23.);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn removed_feature_settings_do_not_reset_existing_workspace() {
        let path = std::env::temp_dir().join(format!(
            "inkstone-legacy-features-{}.json",
            std::process::id()
        ));
        std::fs::write(
            &path,
            r#"{
                "daily": {"folder": "日记", "format": "YYYY-MM-DD"},
                "templates": {"folder": "模板"},
                "graph": {"node_size": 2},
                "local_graph": {"depth": 3},
                "tags": {"query": "work"},
                "right_panel": 3,
                "font_size": 21,
                "open_paths": ["笔记.md"],
                "bookmarks": ["收藏.md"],
                "show_ribbon": true,
                "ribbon_commands": [43, 39, 2]
            }"#,
        )
        .unwrap();
        let prefs = Preferences::load(&path);
        assert_eq!(prefs.font_size, 21.);
        assert_eq!(prefs.right_panel, 0);
        assert_eq!(prefs.open_paths, [PathBuf::from("笔记.md")]);
        assert_eq!(prefs.bookmarks, [PathBuf::from("收藏.md")]);
        prefs.save(&path).unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for removed in [
            "daily",
            "templates",
            "graph",
            "local_graph",
            "tags",
            "show_ribbon",
            "ribbon_commands",
        ] {
            assert!(saved.get(removed).is_none());
        }
        assert_eq!(Preferences::load(&path).open_paths, prefs.open_paths);
        std::fs::remove_file(path.with_extension("backup")).unwrap();
        std::fs::remove_file(path).unwrap();
    }
    use super::*;
    #[test]
    fn theme_migration_preserves_manual_choices_and_persists_system_mode() {
        let path = std::env::temp_dir().join(format!("inkstone-theme-{}.json", std::process::id()));
        for (json, expected) in [
            (r#"{"light":true}"#, ThemeMode::Light),
            (r#"{"light":false}"#, ThemeMode::Dark),
            (r#"{}"#, ThemeMode::System),
        ] {
            std::fs::write(&path, json).unwrap();
            assert_eq!(Preferences::load(&path).theme, expected);
        }
        let prefs = Preferences {
            light: true,
            theme: ThemeMode::System,
            ..Default::default()
        };
        prefs.save(&path).unwrap();
        assert_eq!(Preferences::load(&path).theme, ThemeMode::System);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_file(path.with_extension("backup")).unwrap();
    }
    #[test]
    fn navigation_discards_forward_branch_and_deduplicates() {
        let mut h = Navigation::default();
        h.visit("a.md".into());
        h.visit("b.md".into());
        h.visit("b.md".into());
        assert_eq!(h.entries.len(), 2);
        assert_eq!(h.back(), Some("a.md".into()));
        h.visit("c.md".into());
        assert_eq!(h.forward(), None);
        assert_eq!(h.back(), Some("a.md".into()));
        assert_eq!(h.forward(), Some("c.md".into()));
    }
    #[test]
    fn navigation_states_belong_to_each_visit_and_survive_branching() {
        let mut history = Navigation::default();
        history.visit("a.md".into());
        history.record_at(
            0,
            ViewState {
                path: "a.md".into(),
                selection: 2..4,
                ..Default::default()
            },
        );
        history.visit("b.md".into());
        history.visit("a.md".into());
        history.record_at(
            2,
            ViewState {
                path: "a.md".into(),
                selection: 9..9,
                ..Default::default()
            },
        );
        history.back();
        history.back();
        assert_eq!(history.current_state().unwrap().selection, 2..4);
        let mut independent = history.clone();
        independent.record_at(
            0,
            ViewState {
                path: "a.md".into(),
                selection: 6..6,
                ..Default::default()
            },
        );
        assert_eq!(history.current_state().unwrap().selection, 2..4);
        history.visit("c.md".into());
        assert!(history.current_state().is_none());
        assert!(history.forward().is_none());
        history.back();
        assert_eq!(history.current_state().unwrap().selection, 2..4);
        history.record_at(
            0,
            ViewState {
                path: "wrong.md".into(),
                ..Default::default()
            },
        );
        assert_eq!(history.current_state().unwrap().selection, 2..4);
        for i in 0..205 {
            history.visit(format!("{i}.md").into());
        }
        assert_eq!(history.entries.len(), 200);
        assert_eq!(history.entries[0].path, PathBuf::from("5.md"));
    }
    #[test]
    fn old_preferences_accept_new_defaults() {
        let p: Preferences = serde_json::from_str(r#"{"font_size":20}"#).unwrap();
        assert!(p.left_open);
        assert!(!p.always_update_links);
        assert!(!p.use_markdown_links);
        assert!(p.auto_reveal_file);
        assert!(p.show_inline_title);
        assert!(p.show_view_header);
        assert!(p.show_indent_guides);
        assert!(p.auto_pair_brackets && p.auto_pair_markdown);
        assert!(p.smart_lists);
        assert!(!p.strict_line_breaks);
        assert!(p.fold_headings && p.fold_indentation);
        assert_eq!(p.link_format, crate::locations::LinkFormat::Shortest);
        assert_eq!(p.font_size, 20.);
        assert_eq!(p.line_spacing, 1.5);
        assert_eq!(p.text_width, 700.);
        assert!(!p.quick_font_size);
        assert!(p.webdav.auto);
    }
    #[test]
    fn preferences_replace_existing_file_and_retain_previous_backup() {
        let root = std::env::temp_dir().join(format!("inkstone-prefs-{}", std::process::id()));
        let path = root.join("workspace.json");
        let mut prefs = Preferences::default();
        prefs.save(&path).unwrap();
        prefs.font_size = 10.;
        prefs.line_spacing = 2.;
        prefs.text_width = 840.;
        prefs.quick_font_size = true;
        prefs.interface_font = "Segoe UI".into();
        prefs.text_font = "Microsoft YaHei UI".into();
        prefs.monospace_font = "Consolas".into();
        prefs.default_live_preview = false;
        prefs.default_reading = true;
        prefs.use_tabs = false;
        prefs.show_indent_guides = false;
        prefs.auto_pair_brackets = false;
        prefs.auto_pair_markdown = false;
        prefs.smart_lists = false;
        prefs.strict_line_breaks = true;
        prefs.fold_headings = false;
        prefs.fold_indentation = false;
        prefs.tab_size = 6;
        prefs.search_case_sensitive = true;
        prefs.search_sort_by = crate::file_order::SortBy::Modified;
        prefs.search_descending = true;
        prefs.left_panel = 2;
        prefs.right_panel = 4;
        prefs
            .property_types
            .insert("code".into(), crate::properties::Kind::Text);
        prefs.always_update_links = true;
        prefs.use_markdown_links = true;
        prefs.auto_reveal_file = false;
        prefs.show_inline_title = false;
        prefs.show_view_header = false;
        prefs.link_format = crate::locations::LinkFormat::Relative;
        prefs.sort_by = crate::file_order::SortBy::Created;
        prefs.sort_descending = true;
        prefs.locations.notes = crate::locations::Location::Folder;
        prefs.locations.note_folder = "收件箱".into();
        prefs.locations.attachments = crate::locations::Location::Subfolder;
        prefs.locations.attachment_folder = "media".into();
        prefs.open_paths = vec!["中文.md".into()];
        prefs.views = vec![ViewState {
            path: "中文.md".into(),
            reading_position: Some(ReadingPosition {
                block: 20,
                offset: 7.,
            }),
            ..Default::default()
        }];
        prefs.views[0].callout_states.insert(42, true);
        prefs.save(&path).unwrap();
        assert_eq!(Preferences::load(&path).font_size, 10.);
        assert_eq!(Preferences::load(&path).line_spacing, 2.);
        assert_eq!(Preferences::load(&path).text_width, 840.);
        assert!(Preferences::load(&path).quick_font_size);
        assert_eq!(Preferences::load(&path).interface_font, "Segoe UI");
        assert_eq!(Preferences::load(&path).text_font, "Microsoft YaHei UI");
        assert_eq!(Preferences::load(&path).monospace_font, "Consolas");
        assert!(!Preferences::load(&path).default_live_preview);
        assert!(Preferences::load(&path).default_reading);
        assert!(!Preferences::load(&path).use_tabs);
        assert!(!Preferences::load(&path).show_indent_guides);
        assert!(!Preferences::load(&path).auto_pair_brackets);
        assert!(!Preferences::load(&path).auto_pair_markdown);
        assert!(!Preferences::load(&path).smart_lists);
        assert!(Preferences::load(&path).strict_line_breaks);
        assert!(!Preferences::load(&path).fold_headings);
        assert!(!Preferences::load(&path).fold_indentation);
        assert_eq!(Preferences::load(&path).tab_size, 6);
        assert!(Preferences::load(&path).search_case_sensitive);
        assert_eq!(
            Preferences::load(&path).search_sort_by,
            crate::file_order::SortBy::Modified
        );
        assert!(Preferences::load(&path).search_descending);
        assert_eq!(Preferences::load(&path).left_panel, 2);
        assert_eq!(Preferences::load(&path).right_panel, 4);
        assert_eq!(
            Preferences::load(&path).property_types["code"],
            crate::properties::Kind::Text
        );
        assert_eq!(
            Preferences::load(&path).views[0].callout_states.get(&42),
            Some(&true)
        );
        assert_eq!(
            Preferences::load(&path).views[0].reading_position,
            Some(ReadingPosition {
                block: 20,
                offset: 7.
            })
        );
        assert!(Preferences::load(&path).always_update_links);
        assert!(Preferences::load(&path).use_markdown_links);
        assert!(!Preferences::load(&path).auto_reveal_file);
        assert!(!Preferences::load(&path).show_inline_title);
        assert!(!Preferences::load(&path).show_view_header);
        assert_eq!(
            Preferences::load(&path).link_format,
            crate::locations::LinkFormat::Relative
        );
        assert_eq!(
            Preferences::load(&path).sort_by,
            crate::file_order::SortBy::Created
        );
        assert!(Preferences::load(&path).sort_descending);
        assert_eq!(Preferences::load(&path).locations.note_folder, "收件箱");
        assert_eq!(
            Preferences::load(&path).locations.attachments,
            crate::locations::Location::Subfolder
        );
        assert_eq!(
            Preferences::load(&path).locations.attachment_folder,
            "media"
        );
        assert_eq!(
            Preferences::load(&path).open_paths,
            vec![PathBuf::from("中文.md")]
        );
        assert_eq!(
            Preferences::load(&path.with_extension("backup")).font_size,
            16.
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod anchor_bookmark_tests {
    use super::*;

    #[test]
    fn oversized_saved_heading_occurrence_does_not_overflow_its_label() {
        let json = serde_json::json!({
            "anchor_bookmarks": [{
                "path": "a.md",
                "anchor": {"Heading": {"title": "标题", "occurrence": usize::MAX}}
            }]
        });
        let prefs: Preferences = serde_json::from_value(json).unwrap();
        let bookmark = &prefs.anchor_bookmarks[0];
        assert!(bookmark.label().starts_with("a.md # 标题 ("));
        assert!(!bookmark.label().ends_with("(0)"));
        assert_eq!(bookmark.offset(&crate::index::parse("# 标题")), None);
    }

    #[test]
    fn old_preferences_and_semantic_destinations_roundtrip() {
        let mut prefs: Preferences = serde_json::from_str(r#"{"bookmarks":["a.md"]}"#).unwrap();
        assert!(prefs.anchor_bookmarks.is_empty());
        prefs.anchor_bookmarks = vec![
            AnchorBookmark {
                path: "a.md".into(),
                anchor: BookmarkAnchor::Heading {
                    title: "同名".into(),
                    occurrence: 1,
                },
            },
            AnchorBookmark {
                path: "a.md".into(),
                anchor: BookmarkAnchor::Block {
                    id: "target".into(),
                },
            },
        ];
        let recovered: Preferences =
            serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
        assert_eq!(recovered.anchor_bookmarks, prefs.anchor_bookmarks);
        assert_eq!(recovered.bookmarks, prefs.bookmarks);
        let source = "前置文本\n\n# 同名\n\n正文\n\n# 同名\n\n段落 ^target\n";
        let parsed = crate::index::parse(source);
        assert_eq!(
            prefs.anchor_bookmarks[0].offset(&parsed),
            source.rfind("# 同名")
        );
        assert_eq!(
            prefs.anchor_bookmarks[1].offset(&parsed),
            source.find("段落")
        );
        assert_eq!(
            prefs.anchor_bookmarks[0].offset(&crate::index::parse("# 已删除")),
            None
        );
    }
}
