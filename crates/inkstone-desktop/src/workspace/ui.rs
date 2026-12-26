use super::commands::command;
use super::*;
use crate::theme::MIN_UI_FONT_SIZE;
use gpui::{
    Animation, AnimationExt as _, AnyElement, InteractiveElement as _, IntoElement,
    StatefulInteractiveElement as _, Transformation, linear, percentage,
};
use gpui_component::date_picker::{DatePickerEvent, DatePickerState};
use gpui_component::menu::{ContextMenuExt, DropdownMenu, PopupMenuItem};
use gpui_component::select::{SearchableVec, SelectEvent, SelectState};
use gpui_component::slider::{SliderEvent, SliderState};
use gpui_component::tooltip::Tooltip;
use gpui_component::{
    Disableable, Icon, TitleBar,
    button::*,
    resizable::{h_resizable, resizable_panel},
};
use inkstone_core::file_order::SortBy;
use inkstone_core::preferences::Preferences;

/// Paint an open-bottom tab with outward curves that join the header divider.
/// Keep the curves inside the tab bounds so scrolling cannot clip an overhang.
fn active_tab_background(background: Rgba, border: Rgba) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let radius = px(6.);
            let top = bounds.top() + px(0.5);
            let bottom = bounds.bottom() - px(0.5);
            let left = bounds.left() + radius;
            let right = bounds.right() - radius;
            // Cubic approximation of a quarter circle, with tangent joins.
            let control = radius * 0.5522848;
            let outline = |path: &mut gpui::PathBuilder| {
                path.move_to(point(bounds.left(), bottom));
                path.cubic_bezier_to(
                    point(left, bottom - radius),
                    point(bounds.left() + control, bottom),
                    point(left, bottom - radius + control),
                );
                path.line_to(point(left, top + radius));
                path.cubic_bezier_to(
                    point(left + radius, top),
                    point(left, top + radius - control),
                    point(left + radius - control, top),
                );
                path.line_to(point(right - radius, top));
                path.cubic_bezier_to(
                    point(right, top + radius),
                    point(right - radius + control, top),
                    point(right, top + radius - control),
                );
                path.line_to(point(right, bottom - radius));
                path.cubic_bezier_to(
                    point(bounds.right(), bottom),
                    point(right, bottom - radius + control),
                    point(bounds.right() - control, bottom),
                );
            };
            let mut fill = gpui::PathBuilder::fill();
            outline(&mut fill);
            fill.line_to(point(bounds.right(), bounds.bottom()));
            fill.line_to(point(bounds.left(), bounds.bottom()));
            fill.close();
            if let Ok(path) = fill.build() {
                window.paint_path(path, background);
            }
            let mut stroke = gpui::PathBuilder::stroke(px(1.));
            outline(&mut stroke);
            if let Ok(path) = stroke.build() {
                window.paint_path(path, border);
            }
        },
    )
    .absolute()
    .inset_0()
    // Center the tab contents in the header while keeping the active outline
    // joined to the divider, three pixels below the centered tab bounds.
    .bottom(px(-3.))
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum NameMode {
    New,
    Rename,
    Folder,
    RenameFolder,
}

#[derive(PartialEq)]
pub(super) struct TabScrollKey {
    selected: Option<usize>,
    order: Vec<usize>,
    widths: [u32; 3],
}

#[derive(Clone, Debug)]
pub(super) struct ClosedTab {
    pub view: inkstone_core::preferences::ViewState,
    pub history: inkstone_core::preferences::Navigation,
}
impl ClosedTab {
    pub fn new(
        view: inkstone_core::preferences::ViewState,
        mut history: inkstone_core::preferences::Navigation,
    ) -> Self {
        if history.entries.is_empty() {
            history.visit(view.path.clone());
        }
        history.record_at(history.cursor, view.clone());
        Self { view, history }
    }
}
#[cfg(test)]
impl From<&str> for ClosedTab {
    fn from(path: &str) -> Self {
        Self::new(
            inkstone_core::preferences::ViewState {
                path: path.into(),
                ..Default::default()
            },
            Default::default(),
        )
    }
}
#[cfg(test)]
impl PartialEq<PathBuf> for ClosedTab {
    fn eq(&self, path: &PathBuf) -> bool {
        &self.view.path == path
    }
}

pub(super) struct UiState {
    pub prefs: Preferences,
    pub bookmark_candidates: super::bookmarks::CandidateCache,
    pub available_fonts: Arc<Vec<String>>,
    pub default_fonts: (SharedString, SharedString),
    pub font_selects: [Entity<SelectState<SearchableVec<super::appearance::FontChoice>>>; 3],
    _font_select_subscriptions: Vec<Subscription>,
    _appearance_subscription: Subscription,
    pub tab_width: Entity<SliderState>,
    pub font_size_slider: Entity<SliderState>,
    _font_size_subscription: Subscription,
    _tab_width_subscription: Subscription,
    pub closed: Vec<ClosedTab>,
    pub close_pending: std::collections::BTreeSet<usize>,
    pub window_close_requested: bool,
    pub link_update: Option<LinkEdits>,
    pub link_update_scroll: UniformListScrollHandle,
    pub left_mode: usize,
    pub right_mode: usize,
    pub quick_open: bool,
    pub name_mode: Option<NameMode>,
    pub folder_target: Option<PathBuf>,
    pub tree_name: Option<super::tree_name::TreeName>,
    pub folder_files: Option<std::collections::HashMap<PathBuf, Vec<PathBuf>>>,
    pub tree_active: Option<PathBuf>,
    pub settings: bool,
    pub settings_tab: usize,
    pub focus_mode: bool,
    pub settings_filter: Entity<InputState>,
    pub settings_target: Option<super::settings_ui::SearchTarget>,
    _settings_filter_subscription: Subscription,
    pub hotkey_recording: Option<usize>,
    pub hotkey_recording_focus: Option<FocusHandle>,
    pub hotkey_message: String,
    pub hotkey_filter: Entity<InputState>,
    _hotkey_subscription: Subscription,
    _hotkey_filter_subscription: Subscription,
    pub note_folder_input: Entity<InputState>,
    pub attachment_folder_input: Entity<InputState>,
    _location_subscriptions: Vec<Subscription>,
    pub property_row: Option<String>,
    pub property_details: bool,
    pub property_focus: FocusHandle,
    pub property_kind: inkstone_core::properties::Kind,
    pub property_error: String,
    _property_subscriptions: Vec<Subscription>,
    pub property_dates: [Entity<DatePickerState>; 2],
    _property_date_subscriptions: Vec<Subscription>,
    pub property_original: Option<String>,
    pub property_baseline: Option<(extras::PropertyTarget, String)>,
    pub property_key: Entity<InputState>,
    pub property_value: Entity<InputState>,
    pub property_list_entry: Entity<InputState>,
    pub outline_filter: Entity<InputState>,
    pub outline_filter_open: bool,
    pub outline: super::right_sidebar::OutlineState,
    _outline_filter_subscription: Subscription,
    pub search_collapsed: std::collections::BTreeSet<PathBuf>,
    pub search_group_scroll: ScrollHandle,
    pub search_group_query: String,
    pub search_limit: usize,
    pub search_has_more: bool,
    pub search_loading: bool,
    pub search_drafts_changed: bool,
    pub search_error: String,
    pub search_signature: Option<(String, bool, SortBy, bool)>,
    _property_list_subscription: Subscription,
    pub pdf_download_notice: bool,
    pub background_tasks_open: bool,
    pub trash_open: bool,
    pub recovery_source: super::recovery_ui::Source,
    pub recovery_filter: Entity<InputState>,
    _recovery_filter_subscription: Subscription,
    pub sync_recovery: super::sync_recovery::State,
    pub history: Option<super::recovery::Browser>,
    pub history_catalog: super::history_catalog::State,
    pub conflict_review: Option<super::conflicts::Review>,
    pub backup: super::backups::State,
    pub cloud_sync: super::cloud_sync::State,
    pub exporting: bool,
    pub diagram_preview: Option<Entity<super::image_preview::Preview>>,
    pub attachment_manager: Option<super::attachments::Manager>,
    pub link_health: Option<super::link_health::Review>,
    pub bulk_edit: Option<super::bulk_edit::Review>,
    pub table_editor: Option<super::table_editor::Review>,
    pub bulk_preview_revision: u64,
    pub recovery_refresh: u64,
    pub trash: Vec<inkstone_core::vault::TrashEntry>,
    pub trash_metadata: std::collections::BTreeMap<PathBuf, inkstone_core::vault::TrashMetadata>,
    pub command: Entity<InputState>,
    pub selected: usize,
    pub modal_scroll: ScrollHandle,
    pub settings_scroll: ScrollHandle,
    pub recovery_scroll: ScrollHandle,
    pub tab_scroll: ScrollHandle,
    pub tab_scroll_key: Option<TabScrollKey>,
    pub last_revealed_file: Option<(u64, PathBuf)>,
    pub middle_pressed_tab: Option<usize>,
    pub modal_focus: FocusHandle,
    pub workspace_focus: FocusHandle,
    pub pending_command: Option<(PathBuf, usize)>,
    pub discard_workspace_on_close: bool,
    pub folders: Vec<PathBuf>,
    pub tree_folders: Vec<PathBuf>,
    _command_subscription: Subscription,
}
impl UiState {
    pub(super) fn remember_closed(&mut self, closed: ClosedTab) {
        self.closed.push(closed);
        if self.closed.len() > 10 {
            self.closed.drain(..self.closed.len() - 10);
        }
    }

    pub fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let prefs = Preferences {
            light: Workspace::system_light(window),
            ..Default::default()
        };
        let mut available_fonts = cx.text_system().all_font_names();
        available_fonts.sort_by_key(|name| name.to_lowercase());
        available_fonts.dedup();
        let font_selects = std::array::from_fn(|_| {
            let choices: Vec<_> = std::iter::once(String::new())
                .chain(available_fonts.iter().cloned())
                .map(|name| super::appearance::FontChoice {
                    name,
                    missing: false,
                })
                .collect();
            cx.new(|cx| {
                SelectState::new(
                    SearchableVec::new(choices),
                    Some(gpui_component::IndexPath::new(0)),
                    window,
                    cx,
                )
                .searchable(true)
            })
        });
        let font_select_subscriptions = font_selects
            .iter()
            .enumerate()
            .map(|(role, select)| {
                cx.subscribe_in(
                    select,
                    window,
                    move |this,
                          _,
                          event: &SelectEvent<SearchableVec<super::appearance::FontChoice>>,
                          window,
                          cx| {
                        let SelectEvent::Confirm(Some(font)) = event else {
                            return;
                        };
                        match role {
                            0 => this.ui.prefs.interface_font = font.clone(),
                            1 => this.ui.prefs.text_font = font.clone(),
                            _ => this.ui.prefs.monospace_font = font.clone(),
                        }
                        this.apply_editor_preferences(window, cx);
                    },
                )
            })
            .collect();
        apply_theme(prefs.light, cx);
        let default_fonts = {
            let theme = gpui_component::Theme::global(cx);
            (theme.font_family.clone(), theme.mono_font_family.clone())
        };
        let weak = cx.entity().downgrade();
        let appearance_subscription = window.observe_window_appearance(move |window, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.update_system_theme(Workspace::system_light(window), window, cx);
            });
        });
        let font_size_slider = cx.new(|_| {
            SliderState::new()
                .min(10.)
                .max(30.)
                .step(1.)
                .default_value(16.)
        });
        let font_size_subscription = cx.subscribe_in(
            &font_size_slider,
            window,
            |this, _, event: &SliderEvent, window, cx| {
                if let SliderEvent::Change(value) = event {
                    this.ui.prefs.font_size = value.start().round().clamp(10., 30.);
                    this.apply_editor_preferences(window, cx);
                }
            },
        );
        let tab_width = cx.new(|_| {
            SliderState::new()
                .min(2.)
                .max(8.)
                .step(1.)
                .default_value(4.)
        });
        let tab_width_subscription = cx.subscribe_in(
            &tab_width,
            window,
            |this, _, event: &SliderEvent, window, cx| {
                if let SliderEvent::Change(value) = event {
                    this.ui.prefs.tab_size = (value.start().round() as usize).clamp(2, 8);
                    this.apply_editor_preferences(window, cx);
                }
            },
        );
        let workspace_focus = cx.focus_handle();
        window.focus(&workspace_focus, cx);
        let property_key =
            cx.new(|cx| InputState::new(window, cx).placeholder("属性名，如 aliases、status"));
        let property_value = cx.new(|cx| InputState::new(window, cx).placeholder("输入属性值"));
        let command = cx.new(|cx| InputState::new(window, cx).placeholder("选择命令…"));
        let recovery_filter =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索文件名或原路径…"));
        let recovery_filter_subscription =
            cx.subscribe_in(&recovery_filter, window, |this, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.ui.recovery_scroll.set_offset(point(px(0.), px(0.)));
                    cx.notify();
                }
            });
        let outline_filter = cx.new(|cx| InputState::new(window, cx).placeholder("筛选大纲…"));
        let outline_filter_subscription =
            cx.subscribe(&outline_filter, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            });
        let property_list_entry =
            cx.new(|cx| InputState::new(window, cx).placeholder("添加项目，按 Enter 确认"));
        let property_list_subscription = cx.subscribe_in(
            &property_list_entry,
            window,
            |this, _, event: &InputEvent, w, cx| {
                if this.ui.property_row.is_some() {
                    let changed = match event {
                        InputEvent::Change => !this
                            .ui
                            .property_list_entry
                            .update(cx, |s, cx| s.marked_text_range(w, cx).is_some()),
                        InputEvent::PressEnter { .. } => this.add_property_list_item(w, cx),
                        _ => false,
                    };
                    if changed {
                        this.autosave_property(w, cx);
                    }
                }
            },
        );
        let property_dates = [false, true].map(|time| {
            cx.new(|cx| {
                let state = DatePickerState::new(window, cx);
                if time {
                    state
                        .time_precision(gpui_component::time_field::TimePrecision::Second)
                        .date_format("%Y-%m-%d %H:%M:%S")
                } else {
                    state.date_format("%Y-%m-%d")
                }
            })
        });
        let property_date_subscriptions = property_dates
            .iter()
            .enumerate()
            .map(|(i, picker)| {
                cx.subscribe_in(
                    picker,
                    window,
                    move |this, _, event: &DatePickerEvent, w, cx| {
                        let DatePickerEvent::Change(value) = event;
                        this.accept_property_date(i, *value, w, cx);
                    },
                )
            })
            .collect();
        let property_subscriptions =
            [&property_key, &property_value]
                .into_iter()
                .map(|input| {
                    cx.subscribe_in(input, window, |this, input, event: &InputEvent, w, cx| {
                        match event {
                            InputEvent::Change => {
                                this.ui.property_error.clear();
                                this.sync_property_dates(w, cx);
                                if !input.update(cx, |s, cx| s.marked_text_range(w, cx).is_some()) {
                                    this.autosave_property(w, cx);
                                }
                                cx.notify();
                            }
                            InputEvent::PressEnter { .. } if this.ui.property_row.is_some() => {
                                this.save_property(w, cx)
                            }
                            _ => (),
                        }
                    })
                })
                .collect();
        let note_folder_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("笔记文件夹，如 收件箱"));
        let attachment_folder_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("附件文件夹，如 附件"));
        let location_subscriptions = [
            (&note_folder_input, false),
            (&attachment_folder_input, true),
        ]
        .into_iter()
        .map(|(input, attachment)| {
            cx.subscribe(input, move |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let value = input.read(cx).value().to_string();
                    if attachment {
                        this.ui.prefs.locations.attachment_folder = value;
                    } else {
                        this.ui.prefs.locations.note_folder = value;
                    }
                    this.persist_workspace(cx);
                    cx.notify();
                }
            })
        })
        .collect();
        let hotkey_filter = cx.new(|cx| InputState::new(window, cx).placeholder("搜索快捷键命令…"));
        let settings_filter = cx.new(|cx| InputState::new(window, cx).placeholder("搜索设置…"));
        let settings_filter_subscription =
            cx.subscribe(&settings_filter, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            });
        let hotkey_filter_subscription =
            cx.subscribe(&hotkey_filter, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            });
        let weak = cx.entity().downgrade();
        let window_id = window.window_handle().window_id();
        let hotkey_subscription = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle().window_id() == window_id {
                let _ = weak.update(cx, |this, cx| this.handle_hotkey(event, window, cx));
            }
        });
        let subscription =
            cx.subscribe_in(&command, window, |this, _, event, window, cx| match event {
                InputEvent::Change => {
                    this.ui.selected = 0;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } if this.command_open => {
                    if let Some((id, _, _)) =
                        this.filtered_commands(cx).get(this.ui.selected).copied()
                    {
                        this.execute_command(id, window, cx);
                    }
                }
                _ => (),
            });
        Self {
            bookmark_candidates: Default::default(),
            prefs,
            available_fonts: Arc::new(available_fonts),
            default_fonts,
            font_selects,
            _font_select_subscriptions: font_select_subscriptions,
            _appearance_subscription: appearance_subscription,
            tab_width,
            font_size_slider,
            _font_size_subscription: font_size_subscription,
            _tab_width_subscription: tab_width_subscription,
            closed: vec![],
            close_pending: Default::default(),
            window_close_requested: false,
            link_update: None,
            link_update_scroll: UniformListScrollHandle::new(),
            left_mode: 0,
            right_mode: 0,
            quick_open: false,
            name_mode: None,
            tree_name: None,
            folder_files: None,
            tree_active: None,
            folder_target: None,
            settings: false,
            settings_tab: 0,
            focus_mode: false,
            hotkey_recording: None,
            hotkey_recording_focus: None,
            hotkey_message: String::new(),
            hotkey_filter,
            settings_filter,
            settings_target: None,
            _settings_filter_subscription: settings_filter_subscription,
            _hotkey_subscription: hotkey_subscription,
            _hotkey_filter_subscription: hotkey_filter_subscription,
            note_folder_input,
            attachment_folder_input,
            _location_subscriptions: location_subscriptions,
            property_row: None,
            property_details: false,
            property_focus: cx.focus_handle(),
            property_kind: Default::default(),
            property_error: String::new(),
            _property_subscriptions: property_subscriptions,
            property_dates,
            _property_date_subscriptions: property_date_subscriptions,
            property_original: None,
            property_baseline: None,
            property_key,
            property_value,
            property_list_entry,
            outline_filter,
            outline_filter_open: false,
            outline: Default::default(),
            _outline_filter_subscription: outline_filter_subscription,
            search_collapsed: Default::default(),
            search_group_scroll: ScrollHandle::new(),
            search_group_query: String::new(),
            search_limit: 200,
            search_loading: false,
            search_drafts_changed: false,
            search_has_more: false,
            search_error: String::new(),
            search_signature: None,
            _property_list_subscription: property_list_subscription,
            pdf_download_notice: false,
            background_tasks_open: false,
            trash_open: false,
            recovery_source: Default::default(),
            recovery_filter,
            _recovery_filter_subscription: recovery_filter_subscription,
            sync_recovery: Default::default(),
            history: None,
            history_catalog: Default::default(),
            conflict_review: None,
            backup: Default::default(),
            cloud_sync: super::cloud_sync::State::new(window, cx),
            exporting: false,
            diagram_preview: None,
            attachment_manager: None,
            link_health: None,
            bulk_edit: None,
            table_editor: None,
            bulk_preview_revision: 0,
            recovery_refresh: 0,
            trash: vec![],
            trash_metadata: Default::default(),
            command,
            selected: 0,
            modal_scroll: ScrollHandle::new(),
            settings_scroll: ScrollHandle::new(),
            recovery_scroll: ScrollHandle::new(),
            tab_scroll: ScrollHandle::new(),
            tab_scroll_key: None,
            last_revealed_file: None,
            middle_pressed_tab: None,
            modal_focus: cx.focus_handle(),
            workspace_focus,
            pending_command: None,
            discard_workspace_on_close: false,
            folders: vec![],
            tree_folders: vec![],
            _command_subscription: subscription,
        }
    }
}

pub(super) fn apply_theme(light: bool, cx: &mut App) {
    use gpui_component::{Theme, ThemeMode};
    Theme::change(
        if light {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        },
        None,
        cx,
    );
    Theme::update(cx, |theme| {
        let colors = crate::theme::palette(light);
        let bg = colors.background.into();
        let side = colors.sidebar.into();
        let surface = colors.surface.into();
        let hover = colors.hover.into();
        let fg = colors.foreground.into();
        let muted = colors.muted.into();
        let border = colors.border.into();
        theme.font_size = px(14.);
        theme.radius = px(8.);
        theme.background = bg;
        theme.foreground = fg;
        theme.border = border;
        theme.window_border = border;
        theme.input = border;
        theme.caret = fg;
        theme.colors.list = side;
        theme.list_hover = hover;
        theme.list_active_border = colors.selected.into();
        theme.muted = side;
        theme.muted_foreground = muted;
        theme.sidebar = side;
        theme.sidebar_border = border;
        theme.sidebar_foreground = fg;
        theme.title_bar = side;
        theme.title_bar_border = border;
        theme.popover = if light { bg } else { surface };
        theme.popover_foreground = fg;
        theme.secondary = hover;
        theme.secondary_hover = hover;
        theme.secondary_active = colors.selected.into();
        theme.secondary_foreground = fg;
        theme.button = hover;
        theme.button_hover = hover;
        theme.button_active = colors.selected.into();
        theme.button_foreground = fg;
        theme.accent = hover;
        theme.accent_foreground = fg;
        theme.list.active_highlight = true;
        theme.list_active = colors.selected.into();
        theme.tokens.list_hover =
            Hsla::from(rgba(if light { 0x0a0a0a0c } else { 0xffffff10 })).into();
        theme.primary = colors.accent.into();
        theme.primary_hover = rgb(if light { 0x1565d8 } else { 0x73b2ff }).into();
        theme.primary_active = rgb(if light { 0x1155be } else { 0x3688ff }).into();
        theme.primary_foreground = rgb(if light { 0xffffff } else { 0x101010 }).into();
        theme.button_primary = theme.primary;
        theme.button_primary_hover = theme.primary_hover;
        theme.button_primary_active = theme.primary_active;
        theme.button_primary_foreground = theme.primary_foreground;
        theme.danger = colors.danger.into();
        theme.danger_hover = rgb(if light { 0xc41e2f } else { 0xff7884 }).into();
        theme.danger_active = rgb(if light { 0xa81827 } else { 0xe84353 }).into();
        theme.danger_foreground = rgb(if light { 0xffffff } else { 0x1f0508 }).into();
        theme.button_danger = theme.danger;
        theme.button_danger_hover = theme.danger_hover;
        theme.button_danger_active = theme.danger_active;
        theme.button_danger_foreground = theme.danger_foreground;
        theme.warning = colors.warning.into();
        theme.link = colors.accent.into();
        theme.link_hover = theme.primary_hover;
        theme.link_active = theme.primary_active;
        theme.ring = colors.accent.into();
        theme.drag_border = colors.accent.into();
        theme.drop_target = colors.accent_tint.into();
        theme.slider_bar = colors.accent.into();
        theme.switch = rgb(if light { 0xd4d4d4 } else { 0x303030 }).into();
        theme.switch_thumb = rgb(0xffffff).into();
        theme.slider_thumb = rgb(0xffffff).into();
        theme.selection = rgba(if light { 0x1a73e833 } else { 0x529eff42 }).into();
        theme.scrollbar_thumb = rgba(if light { 0x58585852 } else { 0xa5a5a552 }).into();
        theme.scrollbar_thumb_hover = rgba(if light { 0x58585880 } else { 0xa5a5a580 }).into();
    });
}
impl Workspace {
    pub(super) fn empty_state(&self, symbol: &str, title: &str, description: &str) -> AnyElement {
        let colors = crate::theme::palette(self.ui.prefs.light);
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .px_5()
            .py_8()
            .text_center()
            .child(
                div()
                    .size(px(44.))
                    .rounded(px(12.))
                    .bg(colors.accent_tint)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(symbol).size(px(20.)).text_color(colors.accent)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(colors.foreground)
                            .child(title.to_string()),
                    )
                    .child(
                        div()
                            .max_w(px(300.))
                            .text_size(px(MIN_UI_FONT_SIZE))
                            .line_height(relative(1.5))
                            .text_color(colors.muted)
                            .child(description.to_string()),
                    ),
            )
            .into_any_element()
    }
}

pub(super) const ICON_SIZE: f32 = 18.;

impl Workspace {
    pub(super) fn file_type_indicator(&self, path: &std::path::Path) -> AnyElement {
        use inkstone_core::vault::attachments::{Kind, kind};

        let (label, symbol) = if is_markdown(path) {
            ("Markdown", "file-markdown")
        } else {
            match kind(path) {
                Kind::Pdf => ("PDF", "file-pdf"),
                Kind::Image => ("图片", "file-image"),
                Kind::Media | Kind::Other => {
                    return div().flex_shrink_0().child("其他").into_any_element();
                }
            }
        };
        let glyph = if symbol == "file-pdf" {
            let fill = self
                .background_tasks
                .progress(&format!("pdf-parse-{path:?}"))
                .unwrap_or_else(|| {
                    if self.vault.as_ref().is_some_and(|vault| {
                        inkstone_core::properties::parsed_markdown(&vault.root.join(path)).is_file()
                    }) {
                        1.
                    } else {
                        0.
                    }
                });
            div()
                .relative()
                .size(px(ICON_SIZE))
                .child(div().opacity(0.30).child(icon(symbol)))
                .child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .w_full()
                        .h(px(ICON_SIZE * fill))
                        .overflow_hidden()
                        .child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .size(px(ICON_SIZE))
                                .child(icon(symbol)),
                        ),
                )
                .into_any_element()
        } else {
            icon(symbol).into_any_element()
        };
        div()
            .id("file-type")
            .flex_shrink_0()
            .flex()
            .items_center()
            .aria_label(label)
            .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
            .child(glyph)
            .into_any_element()
    }
}

pub(super) fn icon(name: &str) -> Icon {
    if matches!(
        name,
        "panel-left" | "panel-left-filled" | "panel-right" | "panel-right-filled"
    ) {
        let divider = if name.starts_with("panel-left") {
            9
        } else {
            15
        };
        let fill = match name {
            "panel-left-filled" => {
                r#"<path d="M5 3h4v18H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Z" fill="currentColor" stroke="none"/>"#
            }
            "panel-right-filled" => {
                r#"<path d="M15 3h4a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2h-4Z" fill="currentColor" stroke="none"/>"#
            }
            _ => "",
        };
        return Icon::default().size(px(ICON_SIZE))
            .data(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">{fill}<rect x="3" y="3" width="18" height="18" rx="2"/><path d="M{divider} 3v18"/></svg>"#).as_bytes());
    }
    let shape = match name {
        "sparkles" => {
            Some("m12 3 2.7 6.3L21 12l-6.3 2.7L12 21l-2.7-6.3L3 12l6.3-2.7ZM20 2v4M18 4h4")
        }
        "trash" => Some("M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7M14 10v7"),
        "history" => Some("M3 3v6h6M3 9a9 9 0 1 1 0 6M12 7v5l3 2"),
        "code" => Some("m8 5-7 7 7 7m8-14 7 7-7 7"),
        "columns" => Some("M3 4h18v16H3zM9 4v16M15 4v16"),
        "split-horizontal" => Some("M3 3h18v18H3zM12 3v18"),
        "split-vertical" => Some("M3 3h18v18H3zM3 12h18"),
        "text" => Some("M4 5h16M4 10h10M4 15h16M4 20h10"),
        "hash" => Some("M10 3 8 21M16 3l-2 18M4 9h17M3 15h17"),
        "check-square" => {
            Some("M9 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-8M9 11l3 3L22 4")
        }
        "plug" => Some("M8 3v5M16 3v5M5 8h14M6 8v4a6 6 0 0 0 12 0V8M12 18v3"),
        "square-pen" => Some(
            "M12 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7M16 3l5 5M9 15l1-5L18 2l4 4-8 8z",
        ),
        "monitor" => Some("M3 3h18v14H3zM12 17v4M8 21h8"),
        "command" => {
            Some("M9 7V5a2 2 0 1 0-2 2h10a2 2 0 1 0-2-2v14a2 2 0 1 0 2-2H7a2 2 0 1 0 2 2V7")
        }
        "chevrons-up-down" => Some("m8 9 4-4 4 4m-8 6 4 4 4-4"),
        "zoom-out" => Some("M21 21l-5-5M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0M6 10h8"),
        "zoom-in" => Some("M21 21l-5-5M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0M6 10h8M10 6v8"),
        "scan" => Some(
            "M8 3H5a2 2 0 0 0-2 2v3M16 3h3a2 2 0 0 1 2 2v3M21 16v3a2 2 0 0 1-2 2h-3M8 21H5a2 2 0 0 1-2-2v-3",
        ),
        "x" => Some("M6 6l12 12M18 6 6 18"),
        "file-markdown" => Some("M2 5h20v14H2zM5 15V9l3 3 3-3v6M17 9v6m-3-3 3 3 3-3"),
        "file-pdf" => {
            Some("M14 2H5v20h14V7zM14 2v5h5M7 18c3-2 6-10 4-10-2 0 2 9 6 7 2-2-8-2-10 3z")
        }
        "file-image" => Some("M3 3h18v18H3zM3 17l5-5 4 4 4-6 5 6M9 8a1 1 0 1 1-2 0 1 1 0 0 1 2 0z"),
        "file-plus" => Some(
            "M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8zM14 2v6h6M12 11v7M8.5 14.5h7",
        ),
        "folder-plus" => Some("M3 7V4h6l2 3h10v13H3zM12 10v7M8.5 13.5h7"),
        "bookmark" => Some("M6 3h12v18l-6-4-6 4z"),
        "arrow-up-down" => Some("M8 3v18M4 7l4-4 4 4M16 21V3M12 17l4 4 4-4"),
        "locate" => Some("M12 2v4M12 18v4M2 12h4M18 12h4M19 12a7 7 0 1 1-14 0 7 7 0 0 1 14 0"),
        "fold-vertical" => Some("M4 12h16M8 3l4 4 4-4M12 1v6M8 21l4-4 4 4M12 17v6"),
        "list" => Some("M8 6h13M8 12h13M8 18h13M3 6h.01M3 12h.01M3 18h.01"),
        "link" | "links" => Some(
            "M10 13a5 5 0 0 0 7 0l3-3a5 5 0 0 0-7-7l-2 2M14 11a5 5 0 0 0-7 0l-3 3a5 5 0 0 0 7 7l2-2",
        ),
        "refresh-cw" => Some(
            "M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8M3 3v5h5M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16M21 21v-5h-5",
        ),
        "cloud" => Some("M17.5 19a4.5 4.5 0 0 0 0-9 6 6 0 0 0-11.6-1.5A4 4 0 0 0 6 19z"),
        "info" => Some("M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20zM12 16v-4M12 8h.01"),
        "mouse-pointer-2" => Some("m4 3 6.8 17 2.4-7.1 7.2-2.5z"),
        "highlighter" => Some("m13 4 7 7-8 8-7-7zM6 13l-2 5 2 2 5-2M3 21h6"),
        "underline" => Some("M6 3v7a6 6 0 0 0 12 0V3M4 21h16"),
        "type" => Some("M4 7V4h16v3M12 4v16M8 20h8"),
        "undo" => Some("M9 4 4 9l5 5M4 9h10a6 6 0 0 1 0 12h-3"),
        "pencil" => Some("M16 3l5 5-13 13H3v-5zM13 6l5 5"),
        "message-square-plus" => {
            Some("M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2zM12 7v6M9 10h6")
        }
        "stop" => Some("M7 5h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2z"),
        "library" => Some("M4 4h4v16H4zM10 4h4v16h-4zM16.5 4.5l3.8-1 3.2 15.5-3.8 1z"),
        "quote" => Some("M3 20c3 0 7-1 7-8V5H3v7h4M14 20c3 0 7-1 7-8V5h-7v7h4"),
        "list-checks" => Some("M3 7l2 2 4-4M3 17l2 2 4-4M13 6h8M13 12h8M13 18h8"),
        "download" => Some("M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4M7 10l5 5 5-5M12 15V3"),
        "external-link" => {
            Some("M15 3h6v6M10 14 21 3M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6")
        }
        _ => None,
    };
    if let Some(shape) = shape {
        return Icon::default().size(px(ICON_SIZE)).data(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="{shape}"/></svg>"#).as_bytes());
    }
    Icon::default()
        .size(px(ICON_SIZE))
        .path(format!("icons/{name}.svg"))
}
pub(super) fn tool(id: &'static str, name: &str, tip: impl Into<SharedString>) -> Button {
    let tip = tip.into();
    Button::new(id)
        .accessibility_id(id)
        .accessibility_label(tip.clone())
        .ghost()
        .compact()
        .icon(icon(name))
        .tooltip(tip)
        .w(px(32.))
        .h(px(32.))
}
#[derive(Clone)]
struct DraggedTab {
    id: usize,
    label: String,
}
impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = gpui_component::Theme::global(cx);
        div()
            .px_3()
            .py_1p5()
            .border_1()
            .border_color(theme.border)
            .rounded(px(8.))
            .bg(theme.popover)
            .shadow_md()
            .text_size(px(MIN_UI_FONT_SIZE))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.popover_foreground)
            .child(self.label.clone())
    }
}

impl Workspace {
    pub(super) fn bg(&self) -> Rgba {
        crate::theme::palette(self.ui.prefs.light).background
    }
    pub(super) fn side(&self) -> Rgba {
        crate::theme::palette(self.ui.prefs.light).sidebar
    }
    fn fg(&self) -> Rgba {
        crate::theme::palette(self.ui.prefs.light).foreground
    }
    pub(super) fn border(&self) -> Rgba {
        crate::theme::palette(self.ui.prefs.light).border
    }
    fn status_corner_detail(&self) -> String {
        let sync = &self.ui.cloud_sync;
        let mut lines = Vec::new();
        if self.ui.prefs.webdav.url.trim().is_empty() {
            lines.push("云同步未配置".to_owned());
        } else {
            lines.push(sync.scheduling_label().to_owned());
            lines.push(self.sync_success_label());
        }
        let notice = self.notifications.text().trim();
        if !notice.is_empty() && lines.iter().all(|line| line != notice) {
            lines.push(notice.to_owned());
        }
        lines.join("\n")
    }
    pub(super) fn apply_editor_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_font_preferences(cx);
        self.sync_font_selects(window, cx);
        let text_font = self.resolved_text_font(&self.ui.prefs.text_font);
        let p = self.ui.prefs.clone();
        self.ui
            .font_size_slider
            .update(cx, |slider, cx| slider.set_value(p.font_size, window, cx));
        self.ui.tab_width.update(cx, |slider, cx| {
            slider.set_value(p.tab_size as f32, window, cx);
        });
        let panes: Vec<_> = self
            .tabs
            .iter()
            .map(|t| t.pane.clone())
            .chain(self.views.split.iter().map(|s| s.pane.clone()))
            .collect();
        for pane in panes {
            pane.update(cx, |pane, cx| {
                pane.font_size = p.font_size;
                pane.line_spacing = p.line_spacing;
                pane.quick_font_size = p.quick_font_size;
                pane.text_font = text_font.clone();
                pane.readable_width = p.readable_width;
                pane.text_width = p.text_width;
                pane.strict_line_breaks = p.strict_line_breaks;
                pane.light = p.light;
                pane.smart_lists = p.smart_lists;
                pane.set_fold_options(p.fold_headings, p.fold_indentation, window, cx);
                pane.set_auto_pairing(p.auto_pair_brackets, p.auto_pair_markdown, cx);
                pane.indentation = gpui_base::input::TabSize {
                    tab_size: p.tab_size.clamp(2, 8),
                    hard_tabs: p.use_tabs,
                };
                pane.editor.update(cx, |editor, cx| {
                    editor.set_line_number(p.line_numbers, window, cx);
                    editor.set_indent_guides(p.show_indent_guides, window, cx);
                    editor.set_tab_size(pane.indentation, cx);
                });
                cx.notify();
            });
        }
        self.persist_workspace(cx);
        cx.notify();
    }
    pub(super) fn set_default_view(&mut self, reading: bool, cx: &mut Context<Self>) {
        self.ui.prefs.default_reading = reading;
        self.persist_workspace(cx);
        cx.notify();
    }
    pub(super) fn set_default_editing_mode(&mut self, live: bool, cx: &mut Context<Self>) {
        self.ui.prefs.default_live_preview = live;
        let mut panes: Vec<_> = self.tabs.iter().map(|tab| tab.pane.clone()).collect();
        if let Some(split) = &self.views.split {
            panes.push(split.pane.clone());
        }
        for pane in panes {
            pane.update(cx, |pane, cx| {
                pane.live = live;
                cx.notify();
            });
        }
        self.persist_workspace(cx);
        cx.notify();
    }
    pub(super) fn prompt_name(
        &mut self,
        mut mode: NameMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if mode == NameMode::Rename
            && self
                .active
                .and_then(|i| self.tabs.get(i))
                .is_some_and(|t| t.path.as_os_str().is_empty())
        {
            mode = NameMode::New;
        }
        let path = match mode {
            NameMode::Rename => self
                .active
                .and_then(|i| self.tabs.get(i))
                .map(|t| t.path.clone()),
            NameMode::RenameFolder => self.ui.folder_target.clone(),
            NameMode::New => {
                self.focus_new(window, cx);
                return;
            }
            NameMode::Folder => Some(
                self.ui
                    .tree_active
                    .clone()
                    .filter(|path| self.ui.folders.contains(path))
                    .unwrap_or_default(),
            ),
        };
        if let Some(path) = path {
            self.begin_tree_name(mode, path, window, cx);
        }
    }
    pub(super) fn submit_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_writes.operation_active() || self.ui.link_update.is_some() {
            return;
        }
        if self.ui.tree_name.is_some() && !self.prepare_tree_name(window, cx) {
            return;
        }
        let Some(mode) = self.ui.name_mode.take() else {
            return;
        };
        match mode {
            NameMode::New => self.create_note(window, cx),
            NameMode::Rename => self.manage_note(false, window, cx),
            NameMode::RenameFolder => {
                if let Some(old) = self.ui.folder_target.take() {
                    let new = PathBuf::from(self.name.read(cx).value().as_ref());
                    self.manage_folder(old, Some(new), window, cx);
                }
            }
            NameMode::Folder => {
                let Some(vault) = self.vault.clone() else {
                    return;
                };
                let folder = PathBuf::from(self.name.read(cx).value().as_ref());
                let path = folder.clone();
                let generation = self.generation;
                let write_ticket = self.file_writes.begin();
                let task = cx.background_executor().spawn(async move {
                    vault
                        .create_folder(&path)
                        .map(|()| vault.file_revision(&path).ok())
                });
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    let _ = this.update(cx, |this, cx| {
                        this.file_writes.finish(write_ticket);
                        if this.generation != generation {
                            return;
                        }
                        let message = match result {
                            Ok(revision) => {
                                this.file_history.created(&folder, true, revision);
                                for path in folder.ancestors().filter(|p| !p.as_os_str().is_empty())
                                {
                                    if !this.ui.folders.iter().any(|p| p == path) {
                                        this.ui.folders.push(path.to_path_buf());
                                    }
                                }
                                this.ui.folders.sort();
                                this.folder_revision += 1;
                                this.ui.tree_folders = this.ui.folders.clone();
                                this.rebuild_sorted_tree(cx);
                                "文件夹已创建".into()
                            }
                            Err(e) => e.to_string(),
                        };
                        this.notifications.publish(message);
                        // Reconcile even on failure: mkdir may have created some parents.
                        this.structure_changed = true;
                        this.refresh_requested = true;
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        self.focus_after_link_update(window, cx);
        cx.notify();
    }
    pub(super) fn navigate(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.current_pane() else {
            return;
        };
        let cursor = pane.read(cx).navigation.cursor;
        let target = if forward {
            cursor.checked_add(1)
        } else {
            cursor.checked_sub(1)
        };
        if let Some(target) = target {
            self.navigate_to(target, window, cx);
        }
    }

    pub(super) fn navigate_to(
        &mut self,
        target: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut history = self.navigation_with_current_state(cx);
        if target == history.cursor {
            return;
        }
        let Some(entry) = history.entries.get(target) else {
            return;
        };
        let path = entry.path.clone();
        history.cursor = target;
        self.navigation_generation += 1;
        self.pending_navigation = None;
        self.pending_jump = None;
        self.open_current_note(path, history, window, cx);
    }

    fn navigate_to_new_tab(&mut self, target: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.current_pane() else {
            return;
        };
        if source.read(cx).navigation.entries.get(target).is_none() {
            return;
        }
        self.open_current_note_in_new_tab(window, cx);
        if self.current_pane().is_some_and(|pane| pane != source) {
            self.navigate_to(target, window, cx);
        }
    }

    fn focus_navigation_pane(
        &mut self,
        pane: &Entity<EditorPane>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self
            .views
            .split
            .as_ref()
            .is_some_and(|split| split.pane == *pane)
        {
            self.focus_secondary(cx);
            true
        } else if let Some(index) = self.tabs.iter().position(|tab| tab.pane == *pane) {
            self.focus_primary(index, window, cx);
            true
        } else {
            false
        }
    }

    fn navigation_button(
        &self,
        pane: Option<Entity<EditorPane>>,
        forward: bool,
        secondary: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entries: Vec<_> = pane
            .as_ref()
            .map(|pane| {
                let history = &pane.read(cx).navigation;
                let mut entries: Vec<_> = history
                    .entries
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| {
                        if forward {
                            *index > history.cursor
                        } else {
                            *index < history.cursor
                        }
                    })
                    .map(|(index, entry)| (index, entry.path.clone()))
                    .collect();
                if !forward {
                    entries.reverse();
                }
                entries
            })
            .unwrap_or_default();
        let disabled = entries.is_empty();
        let cursor = pane.as_ref().map(|pane| pane.read(cx).navigation.cursor);
        let click_pane = pane.clone();
        let (id, name, tip) = if forward {
            ("forward", "arrow-right", "前进 Alt+Right")
        } else {
            ("back", "arrow-left", "返回 Alt+Left")
        };
        let button = div()
            .id(("navigation-button", usize::from(forward)))
            .debug_selector(move || {
                format!(
                    "{}-history-{id}",
                    if secondary { "secondary" } else { "main" }
                )
            })
            .child(tool(id, name, tip).disabled(disabled).on_click(cx.listener(
                move |this, event: &ClickEvent, window, cx| {
                    if let Some(pane) = &click_pane
                        && this.focus_navigation_pane(pane, window, cx)
                    {
                        if event.modifiers().secondary() {
                            let cursor = pane.read(cx).navigation.cursor;
                            let target = if forward {
                                cursor.checked_add(1)
                            } else {
                                cursor.checked_sub(1)
                            };
                            if let Some(target) = target {
                                this.navigate_to_new_tab(target, window, cx);
                            }
                        } else {
                            this.navigate(forward, window, cx);
                        }
                    }
                },
            )));
        if disabled {
            return button.into_any_element();
        }
        let weak = cx.entity().downgrade();
        button
            .context_menu(move |mut menu, _, _| {
                for (target, path) in &entries {
                    let target = *target;
                    let path = path.clone();
                    let label: String = path
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .chars()
                        .take(50)
                        .collect();
                    let weak = weak.clone();
                    let pane = pane.clone();
                    menu = menu.item(PopupMenuItem::new(label).icon(icon("file")).on_click(
                        move |event, window, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                let Some(pane) = &pane else { return };
                                let history = &pane.read(cx).navigation;
                                if Some(history.cursor) != cursor
                                    || history
                                        .entries
                                        .get(target)
                                        .is_none_or(|entry| entry.path != path)
                                {
                                    return;
                                }
                                if this.focus_navigation_pane(pane, window, cx) {
                                    if event.modifiers().secondary() {
                                        this.navigate_to_new_tab(target, window, cx);
                                    } else {
                                        this.navigate_to(target, window, cx);
                                    }
                                }
                            });
                        },
                    ));
                }
                menu
            })
            .long_press(Duration::from_millis(400))
            .into_any_element()
    }
    pub(super) fn refresh_trash(&mut self, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let generation = self.generation;
        self.ui.recovery_refresh = self.ui.recovery_refresh.wrapping_add(1);
        self.recoveries_loading = true;
        let request = self.ui.recovery_refresh;
        self.refresh_sync_recovery(cx);
        self.refresh_history_catalog(cx);
        self.refresh_trash_metadata(cx);
        let task = cx
            .background_executor()
            .spawn(async move { (vault.trash_entries(), vault.recovery_summaries()) });
        cx.spawn(async move |this, cx| {
            let (trash, recoveries) = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation || this.ui.recovery_refresh != request {
                    return;
                }
                this.recoveries_loading = false;
                match trash {
                    Ok(entries) => this.ui.trash = entries,
                    Err(e) => this.notifications.publish(e.to_string()),
                }
                match recoveries {
                    Ok(entries) => this.recoveries = entries,
                    Err(e) => this.notifications.publish(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn restore_deleted(
        &mut self,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_writes.operation_active() {
            return;
        }
        let Some(entry) = self.ui.trash.get(i).cloned() else {
            return;
        };
        self.restore_entry(entry, false, window, cx);
    }

    pub(super) fn restore_entry(
        &mut self,
        entry: inkstone_core::vault::TrashEntry,
        undo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let generation = self.generation;
        let write_ticket = if undo {
            let Some(ticket) = self.file_writes.try_begin_exclusive_operation() else {
                return;
            };
            ticket
        } else {
            self.file_writes.begin()
        };
        let restored = entry.clone();
        let task = cx
            .background_executor()
            .spawn(async move { vault.restore_trash(&restored) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.file_writes.finish(write_ticket);
                if this.generation != generation {
                    return;
                }
                this.notifications.publish(match &result {
                    Ok(()) if undo => format!("已撤回删除：{}", entry.original.display()),
                    Ok(()) => "文件已恢复到原目录".into(),
                    Err(e) => e.to_string(),
                });
                if result.is_ok() {
                    this.file_history.restored(&entry.stored);
                    // Restored entries can be attachments as well as notes.
                    this.structure_changed = true;
                    this.changed_paths.insert(entry.original);
                    this.schedule_auto_sync(true);
                }
                this.refresh_requested = true;
                this.refresh(window, cx);
                if this.ui.trash_open {
                    this.refresh_trash(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn end_property_edit(&mut self) {
        self.ui.property_row = None;
        self.ui.property_error.clear();
        self.ui.property_baseline = None;
        self.ui.property_original = None;
    }

    pub(super) fn close_overlays(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ui.link_update.take().is_some() {
            self.notifications
                .publish("文件已移动，链接保持原样。".into());
            self.focus_after_link_update(window, cx);
            cx.notify();
            return;
        }
        self.command_open = false;
        self.close_quick_search(window, cx);
        self.cancel_tree_name(cx);
        self.ui.settings = false;
        self.ui.settings_target = None;
        self.ui.hotkey_recording = None;
        self.ui.hotkey_recording_focus = None;
        self.end_property_edit();
        self.close_review_panels(window, cx);
    }

    pub(super) fn close_review_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ui.diagram_preview = None;
        self.ui.background_tasks_open = false;
        self.ui.trash_open = false;
        self.ui.history = None;
        self.ui.history_catalog = Default::default();
        self.ui.attachment_manager = None;
        self.ui.link_health = None;
        self.ui.bulk_edit = None;
        self.ui.table_editor = None;
        self.ui.conflict_review = None;
        self.ui.recovery_refresh = self.ui.recovery_refresh.wrapping_add(1);
        if let Some(pane) = self.current_pane().filter(|_| {
            self.active
                .and_then(|i| self.tabs.get(i))
                .is_some_and(|tab| !tab.path.as_os_str().is_empty())
        }) {
            pane.update(cx, |p, cx| p.focus_view(window, cx));
        } else {
            window.focus(&self.ui.workspace_focus, cx);
        }
        cx.notify();
    }

    // On macOS the panel headers share the native title-bar row. Reuse TitleBar
    // so empty header space retains window dragging and system double-click behavior.
    pub(super) fn workspace_header(
        &self,
        content: impl IntoElement,
        leading: bool,
        merged_tab: bool,
    ) -> AnyElement {
        if cfg!(target_os = "macos") {
            let header = TitleBar::new()
                .h(crate::TITLE_BAR_HEIGHT)
                .pl(px(if leading { 80. } else { 0. }))
                .bg(self.side())
                .border_color(self.border())
                // The tab strip paints its own divider, interrupted by the active tab.
                .when(merged_tab, |bar| bar.border_b_0())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                            // Buttons prevent default on press; keep their gestures out
                            // of TitleBar's window-drag handling while leaving gaps draggable.
                            if window.default_prevented() {
                                cx.stop_propagation();
                            }
                        })
                        .child(content),
                );
            div()
                .relative()
                .flex_shrink_0()
                .child(header)
                .when(merged_tab && leading, |bar| {
                    // TitleBar nests its children after the traffic-light padding.
                    // Anchor this segment to the full header, outside that inset.
                    bar.child(
                        div()
                            .absolute()
                            .left_0()
                            .bottom_0()
                            .w(px(80.))
                            .h(px(1.))
                            .bg(self.border()),
                    )
                })
                .into_any_element()
        } else {
            content.into_any_element()
        }
    }

    pub(super) fn windows_workspace_header(
        &self,
        content: impl IntoElement,
        drag_width: f32,
    ) -> AnyElement {
        TitleBar::new()
            .h(crate::TITLE_BAR_HEIGHT)
            .pl_0()
            .bg(self.side())
            .border_color(self.border())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .occlude()
                    // The wrapper occludes the TitleBar drag hitbox, so it must provide
                    // its own hitbox across the entire remaining title-bar area.
                    .window_control_area(gpui::WindowControlArea::Drag)
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        if window.default_prevented() {
                            cx.stop_propagation();
                        }
                    })
                    .child(content),
            )
            // Keep a native window-drag target beside the toolbar buttons.
            .child(div().w(px(drag_width)).h_full().flex_shrink_0())
            .into_any_element()
    }

    pub(super) fn sidebar_toggle(&self, right: bool, open: bool, cx: &mut Context<Self>) -> Button {
        let (id, symbol, label, command) = match (right, open) {
            (false, false) => ("toggle-left", "panel-left", "展开左侧栏", 12),
            (false, true) => ("toggle-left", "panel-left-filled", "收起左侧栏", 12),
            (true, false) => ("toggle-right", "panel-right", "展开右侧栏", 13),
            (true, true) => ("toggle-right", "panel-right-filled", "收起右侧栏", 13),
        };
        tool(id, symbol, label)
            .occlude()
            .on_click(cx.listener(move |this, _, w, cx| this.execute_command(command, w, cx)))
    }

    fn tab_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = crate::theme::palette(self.ui.prefs.light);
        let menu_tabs: Vec<_> = self
            .tabs
            .iter()
            .map(|tab| {
                let name = if tab.path.as_os_str().is_empty() {
                    "新标签页".into()
                } else {
                    tab.path
                        .to_string_lossy()
                        .replace(std::path::MAIN_SEPARATOR, "/")
                };
                (
                    tab.id,
                    format!(
                        "{name}{}",
                        if tab.save.persistence.is_dirty() {
                            " •"
                        } else {
                            ""
                        }
                    ),
                    tab.pinned,
                )
            })
            .collect();
        let selected = self
            .main_tab()
            .and_then(|i| self.tabs.get(i))
            .map(|tab| tab.id);
        let weak = cx.entity().downgrade();
        let header = div()
            .flex()
            .w_full()
            .min_w_0()
            .h(px(40.))
            // Register inside the integrated title bar's occluding wrapper.
            // Only buttons and tabs occlude this native drag hitbox.
            .when(cfg!(target_os = "windows"), |bar| {
                bar.window_control_area(gpui::WindowControlArea::Drag)
            })
            .items_center()
            .bg(self.side())
            .relative()
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .w_full()
                    .h(px(1.))
                    .bg(self.border()),
            )
            .when(!self.ui.prefs.left_open, |bar| {
                bar.child(self.sidebar_toggle(false, false, cx))
            })
            .child(
                div()
                    .id("tabs")
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_x_scroll()
                    .track_scroll(&self.ui.tab_scroll)
                    .items_center()
                    .px_1()
                    .gap_0()
                    .children(self.tabs.iter().enumerate().map(|(i, t)| {
                        let tab_id = t.id;
                        let menu_weak = cx.entity().downgrade();
                        let next_selected = self.tabs.get(i + 1).map(|tab| tab.id) == selected;
                        let selected = selected == Some(tab_id);
                        let pinned = t.pinned;
                        div()
                            .id(("tab", t.id))
                            .debug_selector(move || format!("workspace-tab-{tab_id}"))
                            .occlude()
                            .on_drop(cx.listener(
                                |this, drag: &super::left_sidebar::DraggedFile, w, cx| {
                                    cx.stop_propagation();
                                    this.open_dropped_file(drag, w, cx);
                                },
                            ))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_mouse_down(
                                MouseButton::Middle,
                                cx.listener(move |this, _, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    this.ui.middle_pressed_tab = Some(tab_id);
                                }),
                            )
                            .on_mouse_up_out(
                                MouseButton::Middle,
                                cx.listener(move |this, _, _, _| {
                                    if this.ui.middle_pressed_tab == Some(tab_id) {
                                        this.ui.middle_pressed_tab = None;
                                    }
                                }),
                            )
                            .on_mouse_up(
                                MouseButton::Middle,
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    if this.ui.middle_pressed_tab.take() == Some(tab_id)
                                        && let Some(index) =
                                            this.tabs.iter().position(|tab| tab.id == tab_id)
                                    {
                                        this.close_tab_at(index, window, cx);
                                    }
                                }),
                            )
                            .on_drag(
                                DraggedTab {
                                    id: t.id,
                                    label: t
                                        .path
                                        .file_stem()
                                        .unwrap_or_default()
                                        .to_string_lossy()
                                        .to_string(),
                                },
                                |drag, _, _, cx| {
                                    cx.stop_propagation();
                                    cx.new(|_| drag.clone())
                                },
                            )
                            .on_drop(cx.listener(move |this, drag: &DraggedTab, _, cx| {
                                if let Some(from) = this.tabs.iter().position(|t| t.id == drag.id) {
                                    let active_id =
                                        this.active.and_then(|i| this.tabs.get(i)).map(|t| t.id);
                                    let tab = this.tabs.remove(from);
                                    this.tabs.insert(i.min(this.tabs.len()), tab);
                                    this.active = active_id
                                        .and_then(|id| this.tabs.iter().position(|t| t.id == id));
                                    this.persist_workspace(cx);
                                    cx.notify();
                                }
                            }))
                            .flex()
                            .relative()
                            .group(format!("note-tab-{}", t.id))
                            .items_center()
                            .h(px(34.))
                            .w(px(180.))
                            .min_w(px(120.))
                            .max_w(px(180.))
                            .pl(px(14.))
                            // Account for both button padding and the SVG's
                            // inset so the visible close glyph balances the title.
                            .pr(px(6.))
                            .gap_2()
                            .text_color(if selected {
                                colors.foreground
                            } else {
                                colors.muted
                            })
                            .cursor_pointer()
                            .when(!selected, |s| {
                                s.child(
                                    div()
                                        .absolute()
                                        .top(px(3.))
                                        .bottom(px(3.))
                                        .left(px(3.))
                                        .right(px(3.))
                                        .rounded(px(5.))
                                        .group_hover(format!("note-tab-{}", t.id), move |style| {
                                            style.bg(colors.hover)
                                        }),
                                )
                            })
                            // The active outline supplies its own separator on both sides.
                            .when(
                                !selected && !next_selected && i + 1 < self.tabs.len(),
                                |s| {
                                    s.child(
                                        div()
                                            .absolute()
                                            .right_0()
                                            .top(px(9.))
                                            .w(px(1.))
                                            .h(px(16.))
                                            .bg(colors.border)
                                            .group_hover(format!("note-tab-{}", t.id), |style| {
                                                style.opacity(0.)
                                            }),
                                    )
                                },
                            )
                            .when(selected, |s| {
                                s.child(active_tab_background(self.bg(), self.border()))
                            })
                            .child({
                                let title = if t.path.as_os_str().is_empty() {
                                    "新标签页".to_string()
                                } else if let Some(pdf) =
                                    inkstone_core::properties::parsed_pdf_source(&t.path)
                                {
                                    format!(
                                        "{} · Markdown",
                                        pdf.file_stem().unwrap_or_default().to_string_lossy()
                                    )
                                } else if t.preview.is_some() {
                                    t.path
                                        .file_name()
                                        .unwrap_or_default()
                                        .to_string_lossy()
                                        .to_string()
                                } else {
                                    t.path
                                        .file_stem()
                                        .unwrap_or_default()
                                        .to_string_lossy()
                                        .to_string()
                                };
                                let has_issue = t.save.persistence.has_conflict()
                                    || t.save.persistence.error().is_some();
                                let is_dirty = t.save.persistence.is_dirty();
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(MIN_UI_FONT_SIZE))
                                            .line_height(px(20.))
                                            .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                                            .child(title),
                                    )
                                    .when(has_issue, |d| {
                                        d.child(
                                            div()
                                                .size(px(7.))
                                                .flex_shrink_0()
                                                .rounded_full()
                                                .bg(colors.warning),
                                        )
                                    })
                                    .when(!has_issue && is_dirty, |d| {
                                        d.child(
                                            div()
                                                .size(px(6.))
                                                .flex_shrink_0()
                                                .rounded_full()
                                                .bg(colors.accent),
                                        )
                                    })
                            })
                            .child(
                                Button::new(("close-tab", t.id))
                                    .accessibility_id(format!("close-tab-{}", t.id))
                                    .accessibility_label(format!(
                                        "{} {}",
                                        if pinned {
                                            "取消固定标签页"
                                        } else {
                                            "关闭标签页"
                                        },
                                        if t.path.as_os_str().is_empty() {
                                            "新标签页".to_string()
                                        } else {
                                            t.path.to_string_lossy().to_string()
                                        }
                                    ))
                                    .ghost()
                                    .compact()
                                    .icon(
                                        icon(if pinned { "pin" } else { "x" })
                                            .size(px(14.))
                                            .text_color(colors.muted),
                                    )
                                    .when(!selected && !pinned, |button| {
                                        button
                                            .opacity(0.)
                                            .group_hover(format!("note-tab-{}", t.id), |style| {
                                                style.opacity(1.)
                                            })
                                    })
                                    .flex_shrink_0()
                                    .rounded(px(5.))
                                    .w(px(24.))
                                    .h(px(24.))
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        cx.stop_propagation();
                                        this.close_tab_at(i, w, cx);
                                    })),
                            )
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.focus_primary(i, w, cx)),
                            )
                            .context_menu(move |mut menu, _, _| {
                                let weak = menu_weak.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(if pinned {
                                        "取消固定"
                                    } else {
                                        "固定"
                                    })
                                    .on_click(
                                        move |_, window, cx| {
                                            let _ = weak.update(cx, |this, cx| {
                                                if let Some(index) = this
                                                    .tabs
                                                    .iter()
                                                    .position(|tab| tab.id == tab_id)
                                                {
                                                    this.focus_primary(index, window, cx);
                                                    this.execute_command(27, window, cx);
                                                }
                                            });
                                        },
                                    ),
                                );
                                let weak = menu_weak.clone();
                                menu = menu.item(PopupMenuItem::new("在新标签页中打开").on_click(
                                    move |_, window, cx| {
                                        let _ = weak.update(cx, |this, cx| {
                                            if let Some(index) =
                                                this.tabs.iter().position(|tab| tab.id == tab_id)
                                            {
                                                this.focus_primary(index, window, cx);
                                                this.execute_command(85, window, cx);
                                            }
                                        });
                                    },
                                ));
                                for (mode, label) in [
                                    (0, "关闭其他标签页"),
                                    (1, "关闭右侧标签页"),
                                    (2, "关闭所有未固定标签页"),
                                ] {
                                    let weak = menu_weak.clone();
                                    menu = menu.item(PopupMenuItem::new(label).on_click(
                                        move |_, w, cx| {
                                            let _ = weak.update(cx, |this, cx| {
                                                this.close_tab_group(Some(tab_id), mode, w, cx)
                                            });
                                        },
                                    ));
                                }
                                menu
                            })
                    })),
            )
            .child(
                tool(
                    "add-tab",
                    "plus",
                    format!("新建标签页 {}", self.hotkey_label(34)),
                )
                .occlude()
                .on_click(cx.listener(|this, _, w, cx| this.new_blank(w, cx))),
            )
            .child(
                div()
                    .debug_selector(|| "list-tabs".into())
                    // Shield title-bar dragging outside the dropdown's click target.
                    .occlude()
                    .flex_shrink_0()
                    .child(
                        tool("list-tabs", "chevron-down", "显示所有标签页").dropdown_menu(
                            move |mut menu, _, _| {
                                for (id, label, pinned) in &menu_tabs {
                                    let id = *id;
                                    let weak = weak.clone();
                                    menu = menu.item(
                                        PopupMenuItem::new(label.clone())
                                            .when(*pinned, |item| item.icon(icon("pin")))
                                            .checked(selected == Some(id))
                                            .on_click(move |_, window, cx| {
                                                let _ = weak.update(cx, |this, cx| {
                                                    if let Some(index) = this
                                                        .tabs
                                                        .iter()
                                                        .position(|tab| tab.id == id)
                                                    {
                                                        this.focus_primary(index, window, cx);
                                                    }
                                                });
                                            }),
                                    );
                                }
                                menu
                            },
                        ),
                    ),
            )
            .when(
                cfg!(target_os = "windows") || !self.ui.prefs.right_open,
                |bar| bar.child(self.sidebar_toggle(true, self.ui.prefs.right_open, cx)),
            );
        if cfg!(target_os = "windows") && !self.ui.prefs.right_open {
            self.windows_workspace_header(header, 24.)
        } else {
            self.workspace_header(header, !self.ui.prefs.left_open, true)
        }
    }
    fn editor_group(
        &self,
        index: Option<usize>,
        pane: Option<Entity<EditorPane>>,
        secondary: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(image) = index
            .and_then(|i| self.tabs.get(i))
            .and_then(|t| t.preview.clone())
        {
            let content = match image {
                TabPreview::Image(image) => {
                    if let Some(source) = index.and_then(|i| {
                        image_preview::source(self.vault.as_ref(), &self.tabs[i].path)
                    }) {
                        image.update(cx, |preview, _| preview.source = source);
                    }
                    image.into_any_element()
                }
                TabPreview::Pdf(pdf) => {
                    let target = self.pdf_note_target().map(|t| (t.id, t.path.clone()));
                    if pdf.read(cx).note_target != target {
                        pdf.update(cx, |reader, cx| {
                            reader.note_target = target;
                            cx.notify();
                        });
                    }
                    pdf.into_any_element()
                }
            };
            return div()
                .size_full()
                .bg(self.bg())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        if let Some(index) = index {
                            this.views.secondary_focused = false;
                            this.views.main = Some(this.tabs[index].id);
                            this.active = Some(index);
                            this.run_search(cx);
                            cx.notify();
                        }
                    }),
                )
                .child(content)
                .into_any_element();
        }
        let colors = crate::theme::palette(self.ui.prefs.light);
        let active = index
            .and_then(|i| self.tabs.get(i))
            .filter(|t| !t.path.as_os_str().is_empty());
        let pane = if active.is_some() { pane } else { None };
        let pdf_source = active.and_then(|t| inkstone_core::properties::parsed_pdf_source(&t.path));
        let mut back_to_pdf = pdf_source.clone().map(|pdf| {
            tool("back-to-pdf", "file-pdf", "返回 PDF 原文")
                .debug_selector(|| "back-to-pdf".into())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_preview_tab(pdf.clone(), window, cx)
                }))
        });
        let breadcrumb_parts: Vec<String> = active
            .map(|t| {
                pdf_source
                    .as_deref()
                    .unwrap_or(&t.path)
                    .with_extension("")
                    .iter()
                    .map(|part| part.to_string_lossy().to_string())
                    .collect()
            })
            .unwrap_or_default();
        let reading = pane.as_ref().is_some_and(|p| p.read(cx).reading);
        let numbered = pane.as_ref().is_some_and(|p| p.read(cx).heading_numbering);
        let menu_weak = cx.entity().downgrade();
        let menu_items: Vec<_> = [
            6, 7, 115, 31, 32, 8, 15, 11, 23, 111, 99, 100, 103, 104, 116, 19, 18, 10, 16,
        ]
        .into_iter()
        .filter_map(|id| command(id).map(|entry| (entry, self.hotkey_label(id))))
        .collect();
        let menu_pane = pane.clone();
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .bg(self.bg())
            .when(
                active.is_some() && self.ui.prefs.show_view_header && !self.ui.focus_mode,
                |s| {
                    s.child(
                        div()
                            .flex()
                            .items_center()
                            .h(px(42.))
                            .px_4()
                            .gap_1()
                            .child(self.navigation_button(pane.clone(), false, secondary, cx))
                            .child(self.navigation_button(pane.clone(), true, secondary, cx))
                            .child({
                                let last = breadcrumb_parts.len().saturating_sub(1);
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap_1p5()
                                    .overflow_hidden()
                                    .text_size(px(MIN_UI_FONT_SIZE))
                                    .children(breadcrumb_parts.into_iter().enumerate().flat_map(
                                        move |(idx, part)| {
                                            let is_last = idx == last;
                                            let sep = (idx > 0).then(|| {
                                                div()
                                                    .flex_shrink_0()
                                                    .text_color(colors.muted)
                                                    .opacity(0.45)
                                                    .child("/")
                                                    .into_any_element()
                                            });
                                            let label = div()
                                                .truncate()
                                                .when(is_last, |d| {
                                                    d.font_weight(FontWeight::MEDIUM)
                                                        .text_color(colors.foreground)
                                                })
                                                .when(!is_last, |d| d.text_color(colors.muted))
                                                .child(part)
                                                .into_any_element();
                                            sep.into_iter().chain(std::iter::once(label))
                                        },
                                    ))
                            })
                            .child(
                                tool(
                                    "read-mode",
                                    if reading { "pencil" } else { "book-open" },
                                    format!(
                                        "切换{}视图 {}",
                                        if reading { "编辑" } else { "阅读" },
                                        self.hotkey_label(6)
                                    ),
                                )
                                .when(active.is_none(), |s| s.hidden())
                                .on_click(
                                    cx.listener(|this, _, w, cx| this.execute_command(6, w, cx)),
                                ),
                            )
                            .child(
                                tool(
                                    if secondary {
                                        "secondary-file-menu"
                                    } else {
                                        "file-menu"
                                    },
                                    "ellipsis-vertical",
                                    "更多选项",
                                )
                                .debug_selector(move || {
                                    if secondary {
                                        "secondary-file-menu"
                                    } else {
                                        "file-menu"
                                    }
                                    .into()
                                })
                                .dropdown_menu_with_anchor(
                                    gpui::Anchor::TopRight,
                                    move |mut menu, _, _| {
                                        for (entry, shortcut) in &menu_items {
                                            let &(id, title, _) = *entry;
                                            if matches!(id, 31 | 8 | 23 | 10) {
                                                menu = menu.separator();
                                            }
                                            let label = if id == 6 {
                                                if reading {
                                                    "编辑视图"
                                                } else {
                                                    "阅读视图"
                                                }
                                            } else if id == 115 {
                                                if numbered {
                                                    "关闭标题自动编号"
                                                } else {
                                                    "开启标题自动编号"
                                                }
                                            } else if id == 16 {
                                                "文件恢复"
                                            } else {
                                                title
                                            };
                                            let symbol = match id {
                                                6 => {
                                                    if reading {
                                                        "pencil"
                                                    } else {
                                                        "book-open"
                                                    }
                                                }
                                                7 => "code",
                                                115 => "list",
                                                31 => "split-horizontal",
                                                32 => "split-vertical",
                                                8 => "pencil",
                                                15 => "bookmark",
                                                11 | 19 => "copy",
                                                23 => "search",
                                                18 => "folder",
                                                10 => "trash",
                                                _ => "history",
                                            };
                                            let shortcut = shortcut.clone();
                                            let weak = menu_weak.clone();
                                            let pane = menu_pane.clone();
                                            menu = menu.item(
                                                PopupMenuItem::element_with_label(
                                                    label,
                                                    move |_, _| {
                                                        div()
                                                            .w(px(220.))
                                                            .flex()
                                                            .items_center()
                                                            .gap_3()
                                                            .text_size(px(MIN_UI_FONT_SIZE))
                                                            .when(id == 10, |s| {
                                                                s.text_color(colors.danger)
                                                            })
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .child(label),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(MIN_UI_FONT_SIZE))
                                                                    .text_color(colors.muted)
                                                                    .child(shortcut.clone()),
                                                            )
                                                    },
                                                )
                                                .icon(icon(symbol))
                                                .on_click(move |_, window, cx| {
                                                    let _ = weak.update(cx, |this, cx| {
                                                        if let Some(pane) = &pane
                                                            && this.focus_navigation_pane(
                                                                pane, window, cx,
                                                            )
                                                        {
                                                            this.execute_command(id, window, cx);
                                                        }
                                                    });
                                                }),
                                            );
                                        }
                                        menu
                                    },
                                ),
                            )
                            .children(back_to_pdf.take()),
                    )
                },
            )
            .when_some(back_to_pdf, |group, button| {
                group.child(div().flex().justify_end().child(button))
            })
            .when(active.is_some(), |s| {
                s.child(div().flex_1().min_h_0().children(pane))
            })
            .when(active.is_none(), |s| s.child(self.blank_note(cx)))
            .relative()
            .id(if secondary {
                "secondary-editor-group"
            } else {
                "primary-editor-group"
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if secondary {
                        this.focus_secondary(cx);
                    } else if let Some(index) = index {
                        this.views.secondary_focused = false;
                        this.views.main = Some(this.tabs[index].id);
                        this.active = Some(index);
                        this.run_search(cx);
                        cx.notify();
                    }
                }),
            )
            .into_any_element()
    }
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.ui.tree_name.is_none() && self.ui.prefs.left_open && self.ui.left_mode == 0 {
            let key = self
                .active
                .and_then(|i| self.tabs.get(i))
                .filter(|t| !t.path.as_os_str().is_empty())
                .map(|t| (self.generation, t.path.clone()));
            if key.is_none() {
                self.ui.last_revealed_file = None;
            } else if self.ui.last_revealed_file != key {
                cx.defer_in(_window, |this, _, cx| {
                    if this.ui.tree_name.is_none()
                        && this.ui.prefs.left_open
                        && this.ui.left_mode == 0
                    {
                        this.reveal_current_file(cx);
                    }
                });
            }
        } else {
            self.ui.last_revealed_file = None;
        }
        let selected_tab = self.main_tab();
        let scroll_key = TabScrollKey {
            selected: selected_tab.and_then(|i| self.tabs.get(i)).map(|t| t.id),
            order: self.tabs.iter().map(|t| t.id).collect(),
            widths: [
                f32::from(_window.viewport_size().width).to_bits(),
                if self.ui.prefs.left_open {
                    self.ui.prefs.left_width.to_bits()
                } else {
                    0
                },
                if self.ui.prefs.right_open {
                    self.ui.prefs.right_width.to_bits()
                } else {
                    0
                },
            ],
        };
        if self.ui.tab_scroll_key.as_ref() != Some(&scroll_key) {
            self.ui.tab_scroll_key = Some(scroll_key);
            if let Some(i) = selected_tab {
                self.ui.tab_scroll.scroll_to_item(i);
            }
            cx.defer_in(_window, |this, _, cx| {
                if let Some(i) = this.main_tab() {
                    this.ui.tab_scroll.scroll_to_item(i);
                }
                cx.notify();
            });
        }
        if self.ui.link_update.is_some() && !self.ui.modal_focus.contains_focused(_window, cx) {
            _window.focus(&self.ui.modal_focus, cx);
        }
        let has_workspace =
            self.vault.is_some() || self.tabs.iter().any(|tab| !tab.path.as_os_str().is_empty());
        let active = self.active.and_then(|i| self.tabs.get(i));
        let pane = self.current_pane();
        let has_active_note =
            pane.is_some() && active.is_some_and(|tab| !tab.path.as_os_str().is_empty());
        let count = pane
            .as_ref()
            .filter(|_| active.is_some_and(|tab| !tab.path.as_os_str().is_empty()))
            .map(|p| {
                let counts = p.update(cx, |pane, cx| pane.text_counts(cx));
                format!("{} 词 · {} 字符", counts.words, counts.characters)
            })
            .unwrap_or_default();
        let error = active.and_then(|t| t.save.persistence.error().clone());
        _window.set_window_title(crate::product::name());
        let main_index = self.main_tab();
        let main_pane = main_index
            .and_then(|i| self.tabs.get(i))
            .map(|t| t.pane.clone());
        let primary = self.editor_group(main_index, main_pane, false, cx);
        let center = if self.showing_folder_list() {
            self.folder_file_list(_window, cx)
        } else if let Some(split) = &self.views.split {
            let secondary = self.editor_group(
                self.tabs.iter().position(|t| t.id == split.source),
                Some(split.pane.clone()),
                true,
                cx,
            );
            gpui_component::resizable::ResizablePanelGroup::new((
                "split-editors",
                usize::from(self.views.vertical),
            ))
            .axis(if self.views.vertical {
                Axis::Vertical
            } else {
                Axis::Horizontal
            })
            .child(
                resizable_panel()
                    .size_range(px(150.)..px(10000.))
                    .child(primary),
            )
            .child(
                resizable_panel()
                    .size_range(px(150.)..px(10000.))
                    .child(secondary),
            )
            .into_any_element()
        } else {
            primary
        };
        let center = div()
            .id("file-open-drop")
            .debug_selector(|| "file-open-drop".into())
            .on_drop(cx.listener(|this, paths: &ExternalPaths, w, cx| {
                cx.stop_propagation();
                this.open_external_files(paths.paths().to_vec(), w, cx);
            }))
            .on_drop(
                cx.listener(|this, drag: &super::left_sidebar::DraggedFile, w, cx| {
                    cx.stop_propagation();
                    this.open_dropped_file(drag, w, cx);
                }),
            )
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .min_h_0()
            .when(!self.ui.focus_mode, |s| s.child(self.tab_header(cx)))
            .child(div().flex_1().min_h_0().child(center));
        let weak = cx.entity().downgrade();
        let left_open = self.ui.prefs.left_open && !self.ui.focus_mode;
        let right_open = self.ui.prefs.right_open && !self.ui.focus_mode;
        if self.ui.property_row.is_some()
            && (!right_open || self.ui.right_mode != 4 || !self.property_target_is_current(cx))
        {
            self.end_property_edit();
        }
        let left_min = if cfg!(target_os = "macos") {
            240.
        } else {
            180.
        };
        let right_min = 208.;
        let panels = h_resizable((
            SharedString::from(format!(
                "workspace-panels-{}-{}-{}-{}",
                self.generation,
                self.ui.prefs.left_width.to_bits(),
                self.ui.prefs.right_width.to_bits(),
                f32::from(_window.viewport_size().width).to_bits()
            )),
            usize::from(left_open) + 2 * usize::from(right_open),
        ))
        .when(left_open, |s| {
            s.child(
                resizable_panel()
                    .size(px(self.ui.prefs.left_width))
                    .flex_none()
                    .size_range(px(left_min)..px(500.))
                    .child(self.left_panel(cx)),
            )
        })
        .child(
            resizable_panel()
                .size_range(px(260.)..px(10000.))
                .child(center),
        )
        .when(right_open, |s| {
            s.child(
                resizable_panel()
                    .size(px(self.ui.prefs.right_width))
                    .flex_none()
                    .size_range(px(right_min)..px(500.))
                    .child(self.right_panel(cx)),
            )
        })
        .on_resize_end(move |state, divider, position, window, cx| {
            let sizes = state.read(cx).sizes().clone();
            // Require a deliberate drag beyond the minimum width. Only the
            // sidebar adjacent to the dragged divider may collapse.
            let hide_left = left_open && divider == 0 && position.x < px(left_min - 48.);
            let hide_right = right_open
                && divider == usize::from(left_open)
                && window.viewport_size().width - position.x < px(right_min - 48.);
            let _ = weak.update(cx, |this, cx| {
                if hide_left {
                    this.ui.prefs.left_open = false;
                } else if left_open && let Some(size) = sizes.first() {
                    this.ui.prefs.left_width = f32::from(*size);
                }
                if hide_right {
                    this.ui.prefs.right_open = false;
                } else if right_open && let Some(size) = sizes.last() {
                    this.ui.prefs.right_width = f32::from(*size);
                }
                this.persist_workspace(cx);
                cx.notify();
            });
        });
        div()
            .id("workspace")
            .tab_group()
            .on_key_down(cx.listener(|this, event, window, cx| {
                if this.modal_is_open() {
                    this.navigate_modal_tab(event, window, cx);
                    return;
                }
                let key = &event.keystroke;
                if key.key == "tab"
                    && !key.modifiers.control
                    && !key.modifiers.alt
                    && !key.modifiers.platform
                {
                    if key.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .track_focus(&self.ui.workspace_focus)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(self.bg())
            .text_color(self.fg())
            .text_size(px(14.))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, w, cx| {
                cx.stop_propagation();
                if this.vault.is_none() {
                    this.open_external_files(paths.paths().to_vec(), w, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NewTab, w, cx| this.new_blank(w, cx)))
            .on_action(cx.listener(|this, _: &SplitRight, w, cx| this.split_active(false, w, cx)))
            .on_action(cx.listener(|this, _: &SplitDown, w, cx| this.split_active(true, w, cx)))
            .on_action(
                cx.listener(|this, _: &ToggleTaskLine, w, cx| this.execute_command(35, w, cx)),
            )
            .on_action(cx.listener(|this, _: &Save, w, cx| this.save_current(w, cx)))
            .on_action(cx.listener(|this, _: &SaveAll, w, cx| this.save_all(w, cx)))
            .on_action(cx.listener(|this, _: &OpenVault, w, cx| this.choose_vault(w, cx)))
            .on_action(cx.listener(|this, _: &QuickOpen, w, cx| this.focus_search(false, w, cx)))
            .on_action(cx.listener(|this, _: &FullSearch, w, cx| this.focus_search(true, w, cx)))
            .on_action(cx.listener(|this, _: &NewNote, w, cx| this.focus_new(w, cx)))
            .on_action(cx.listener(|this, _: &CloseTab, w, cx| this.close_tab(w, cx)))
            .on_action(cx.listener(|this, _: &CommandPalette, w, cx| this.open_commands(w, cx)))
            .on_action(cx.listener(|this, _: &ClosePalette, w, cx| this.close_overlays(w, cx)))
            .on_action(
                cx.listener(|this, _: &gpui_component::input::Escape, w, cx| {
                    if this.ui.tree_name.is_some() {
                        this.cancel_tree_name(cx);
                        this.ui.workspace_focus.focus(w, cx);
                    } else {
                        cx.propagate();
                    }
                }),
            )
            .on_action(cx.listener(|this, _: &ToggleLeft, w, cx| this.execute_command(12, w, cx)))
            .on_action(cx.listener(|this, _: &ToggleRight, w, cx| this.execute_command(13, w, cx)))
            .on_action(cx.listener(|this, _: &Settings, w, cx| this.execute_command(14, w, cx)))
            .on_action(cx.listener(|this, _: &NavigateBack, w, cx| this.navigate(false, w, cx)))
            .on_action(cx.listener(|this, _: &NavigateForward, w, cx| this.navigate(true, w, cx)))
            .on_action(cx.listener(|this, _: &NextTab, w, cx| this.cycle_tab(false, w, cx)))
            .on_action(cx.listener(|this, _: &PreviousTab, w, cx| this.cycle_tab(true, w, cx)))
            .on_action(cx.listener(|this, _: &ReopenTab, w, cx| this.execute_command(17, w, cx)))
            .on_action(cx.listener(|this, _: &ToggleReading, w, cx| this.execute_command(6, w, cx)))
            .on_action(cx.listener(|this, _: &RenameNote, w, cx| this.execute_command(8, w, cx)))
            .on_action(
                cx.listener(|this, _: &UndoFileOperation, w, cx| this.undo_file_operation(w, cx)),
            )
            .on_action(cx.listener(|this, _: &Bold, w, cx| this.execute_command(24, w, cx)))
            .on_action(cx.listener(|this, _: &Italic, w, cx| this.execute_command(25, w, cx)))
            .on_action(cx.listener(|this, _: &InsertLink, w, cx| this.execute_command(59, w, cx)))
            .when(
                !(cfg!(target_os = "macos") || cfg!(target_os = "windows"))
                    || !has_workspace
                    || self.ui.focus_mode,
                |s| s.child(TitleBar::new().h(crate::TITLE_BAR_HEIGHT).bg(self.side())),
            )
            .when(!has_workspace, |s| {
                if self.startup_pending || self.loading {
                    s.child(self.loading_workspace())
                } else {
                    s.child(self.welcome(cx))
                }
            })
            .when(has_workspace, |s| {
                s.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .child(div().flex_1().min_w_0().h_full().child(panels)),
                )
            })
            .when(error.is_some(), |s| {
                let colors = crate::theme::palette(self.ui.prefs.light);
                s.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .px_4()
                        .py_2()
                        .border_t_1()
                        .border_color(colors.border)
                        .bg(colors.warning_tint)
                        .text_size(px(MIN_UI_FONT_SIZE))
                        .text_color(colors.warning)
                        .child(div().flex_1().min_w_0().children(error))
                        .child(
                            Button::new("review-save-conflict")
                                .compact()
                                .label("比较并处理")
                                .on_click(
                                    cx.listener(|this, _, w, cx| this.open_conflict_review(w, cx)),
                                ),
                        ),
                )
            })
            .when(has_workspace, |s| {
                let colors = crate::theme::palette(self.ui.prefs.light);
                s.child(
                    div()
                        .id("workspace-status-bar")
                        .debug_selector(|| "workspace-status-bar".into())
                        .occlude()
                        .w_full()
                        .flex_shrink_0()
                        .border_t_1()
                        .border_color(colors.border)
                        .flex()
                        .items_center()
                        .h(px(30.))
                        .px_3()
                        .gap_2()
                        .bg(colors.sidebar)
                        .text_size(px(13.))
                        .text_color(colors.muted)
                        .when(has_active_note, |bar| {
                            let backlink_count = self.backlinks.len();
                            let backlink_tip = format!("{backlink_count} 条反向链接");
                            bar.child(
                                Button::new("status-backlinks")
                                    .ghost()
                                    .compact()
                                    .w(px(26.))
                                    .h(px(26.))
                                    .icon(icon("links").size(px(15.)))
                                    .accessibility_label(backlink_tip.clone())
                                    .tooltip(backlink_tip)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ui.focus_mode = false;
                                        this.ui.prefs.right_open = true;
                                        this.ui.right_mode = 1;
                                        this.persist_workspace(cx);
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(div().flex_shrink_0().px_1().child(count))
                        .when(self.settings_save.error().is_some(), |bar| {
                            bar.child(
                                Button::new("retry-workspace-save")
                                    .ghost()
                                    .compact()
                                    .label("重试保存设置")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings_save.retry();
                                        this.ui.discard_workspace_on_close = false;
                                        this.persist_workspace(cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("close-without-workspace")
                                    .ghost()
                                    .compact()
                                    .label("不保存布局并关闭")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.ui.discard_workspace_on_close = true;
                                        this.ui.window_close_requested = true;
                                        this.finish_window_close(window, cx);
                                    })),
                            )
                        })
                        .when(!self.index.errors.is_empty(), |bar| {
                            let detail = self
                                .index
                                .errors
                                .iter()
                                .take(20)
                                .map(|(path, error)| format!("{}：{error}", path.display()))
                                .collect::<Vec<_>>()
                                .join("\n");
                            bar.child(
                                Button::new("index-read-errors")
                                    .ghost()
                                    .compact()
                                    .label(format!("{} 个文件无法索引", self.index.errors.len()))
                                    .tooltip(detail),
                            )
                        })
                        .child(div().flex_1().min_w_0())
                        .when_some(self.sharing.status_label(), |bar, label| {
                            bar.child(
                                Button::new("status-sharing")
                                    .debug_selector(|| "status-sharing".into())
                                    .ghost()
                                    .compact()
                                    .w(px(26.))
                                    .h(px(26.))
                                    .accessibility_label(label)
                                    .icon(icon("plug").size(px(15.)))
                                    .text_color(colors.accent)
                                    .tooltip(format!("{label} · 管理 MCP 连接和共享范围"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_mcp_settings(window, cx)
                                    })),
                            )
                        })
                        .child({
                            let spinning = self.ui.cloud_sync.is_busy();
                            let detail = self.status_corner_detail();
                            let mark = icon("refresh-cw").size(px(15.)).text_color(if spinning {
                                colors.accent
                            } else {
                                colors.foreground
                            });
                            let mark: AnyElement = if spinning {
                                mark.with_animation(
                                    "status-sync-spin",
                                    Animation::new(Duration::from_millis(900))
                                        .repeat()
                                        .with_easing(linear),
                                    |icon, delta| {
                                        icon.transform(Transformation::rotate(percentage(delta)))
                                    },
                                )
                                .into_any_element()
                            } else {
                                mark.into_any_element()
                            };
                            div()
                                .id("status-sync")
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(26.))
                                .h(px(26.))
                                .rounded(px(6.))
                                .hover(move |s| s.bg(colors.hover))
                                .cursor_pointer()
                                .child(mark)
                                .tooltip(move |window, cx| {
                                    let lines = detail.clone();
                                    Tooltip::element(move |_, _| {
                                        div().flex().flex_col().gap_1().children(
                                            lines
                                                .lines()
                                                .filter(|line| !line.is_empty())
                                                .map(|line| div().child(line.to_owned())),
                                        )
                                    })
                                    .build(window, cx)
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if !this.ui.cloud_sync.is_busy() {
                                        this.request_cloud_sync(window, cx);
                                    }
                                }))
                        })
                        .child(
                            tool("status-trash", "trash", "回收站管理")
                                .w(px(26.))
                                .h(px(26.))
                                .on_click(
                                    cx.listener(|this, _, w, cx| this.execute_command(16, w, cx)),
                                ),
                        )
                        .when(self.ui.pdf_download_notice, |bar| {
                            bar.child(
                                Button::new("pdf-download-reminder")
                                    .ghost()
                                    .compact()
                                    .label("PDF 解析组件待下载")
                                    .tooltip("查看缺少的组件，在对应任务中点击「重试」下载并解析")
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        this.show_background_tasks(w, cx)
                                    })),
                            )
                        })
                        .child({
                            let active = self.background_tasks.active_count();
                            tool("status-background-tasks", "list-checks", "后台任务管理")
                                .h(px(26.))
                                .when(active == 0, |b| b.w(px(26.)))
                                .when(active > 0, |b| {
                                    b.w_auto().label(active.to_string()).accessibility_label(
                                        format!("后台任务管理，{active} 个活动任务"),
                                    )
                                })
                                .on_click(
                                    cx.listener(|this, _, w, cx| this.show_background_tasks(w, cx)),
                                )
                        })
                        .child(
                            tool("status-settings", "settings", "设置")
                                .w(px(26.))
                                .h(px(26.))
                                .on_click(
                                    cx.listener(|this, _, w, cx| this.execute_command(14, w, cx)),
                                ),
                        ),
                )
            })
            .when(!has_workspace, |s| {
                s.child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .justify_end()
                        .items_center()
                        .h(px(28.))
                        .px_2()
                        .child(
                            tool("welcome-settings", "settings", "设置")
                                .w(px(28.))
                                .h(px(28.))
                                .on_click(
                                    cx.listener(|this, _, w, cx| this.execute_command(14, w, cx)),
                                ),
                        ),
                )
            })
            .when(self.modal_is_open(), |s| s.child(self.modal(_window, cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[gpui::test]
    fn file_menu_does_not_retarget_when_its_pane_disappears(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for (secondary, stale) in [(true, true), (false, true), (false, false), (true, false)] {
            let handle = cx.add_window(Workspace::new);
            handle
                .update(cx, |w, window, cx| {
                    w.add_tab("a.md".into(), Some("A".into()), false, window, cx);
                    w.add_tab("b.md".into(), Some("B".into()), false, window, cx);
                    w.focus_primary(0, window, cx);
                    if secondary {
                        w.split_active(false, window, cx);
                    }
                })
                .unwrap();
            let mut visual = VisualTestContext::from_window(handle.into(), cx);
            visual.simulate_resize(size(px(1400.), px(900.)));
            visual.update(|window, cx| window.draw(cx).clear(cx));
            let selector = if secondary {
                "secondary-file-menu"
            } else {
                "file-menu"
            };
            let button = visual.debug_bounds(selector).unwrap().center();
            visual.simulate_click(button, Modifiers::default());
            visual.update(|window, cx| window.draw(cx).clear(cx));
            let item_selector = Box::leak(
                format!("popup-menu-item-{:?}", ElementId::from(0usize)).into_boxed_str(),
            );
            let item = visual.debug_bounds(item_selector).unwrap().center();
            // Replace the source while retaining the already-created popup callback.
            handle
                .update(&mut visual, |w, window, cx| {
                    if stale && secondary {
                        w.active = Some(1);
                        w.views.secondary_focused = false;
                        w.views.main = Some(w.tabs[1].id);
                        w.split_active(false, window, cx);
                    } else if stale {
                        w.tabs.remove(0);
                        w.active = Some(0);
                    }
                    cx.notify();
                })
                .unwrap();
            visual.simulate_click(item, Modifiers::default());
            handle
                .update(&mut visual, |w, _, cx| {
                    for (index, tab) in w.tabs.iter().enumerate() {
                        assert_eq!(
                            tab.pane.read(cx).reading,
                            !stale && !secondary && index == 0,
                            "primary menu, secondary={secondary}, stale={stale}"
                        );
                    }
                    if let Some(split) = &w.views.split {
                        assert_eq!(
                            split.pane.read(cx).reading,
                            !stale && secondary,
                            "secondary menu, stale={stale}"
                        );
                    }
                })
                .unwrap();
        }
    }
}
