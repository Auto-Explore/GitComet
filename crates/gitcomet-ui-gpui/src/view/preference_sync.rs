use super::panes::diff::services::DiffPreference;
use super::preference_change::PreferenceChange;
use super::*;
use gitcomet_state::model::RepoTabMode;
use gitcomet_state::msg::RepoTabsMsg;

struct TabGrouping(bool);
gitcomet_ui_kit::global_state!(TabGrouping);

pub(super) fn current_tab_grouping(cx: &App) -> Option<bool> {
    cx.try_read_global::<TabGrouping>().map(|setting| setting.0)
}

pub(super) fn publish_tab_grouping(enabled: bool, cx: &mut App) {
    gitcomet_ui_kit::globals::set(cx, TabGrouping(enabled));
    preferences::patch::enqueue(
        session::UiSettings {
            group_worktree_tabs: Some(enabled),
            ..Default::default()
        },
        cx,
    );
    apply_to_windows_after_this_update(PreferenceChange::GroupWorktreeTabs, cx);
}

pub(super) fn set_tab_grouping(enabled: bool) -> Msg {
    let mode = if enabled {
        RepoTabMode::Grouped
    } else {
        RepoTabMode::Flat
    };
    Msg::RepoTabs(RepoTabsMsg::SetMode(mode))
}

/// The store's selection mode for the stream toggle being `on`.
pub(in crate::view) fn diff_selection_mode(on: bool) -> gitcomet_state::model::DiffSelectionMode {
    if on {
        gitcomet_state::model::DiffSelectionMode::Stream
    } else {
        gitcomet_state::model::DiffSelectionMode::Single
    }
}

pub(in crate::view) fn set_show_marker_map(enabled: bool, cx: &mut App) {
    if crate::session_ui::show_marker_map(cx) == enabled {
        return;
    }
    gitcomet_ui_kit::globals::set(cx, crate::session_ui::ShowMarkerMap(enabled));
    preferences::patch::enqueue(
        session::UiSettings {
            show_marker_map: Some(enabled),
            ..Default::default()
        },
        cx,
    );
    cx.refresh_windows();
}

pub(in crate::view) fn update_italic_comments(
    cx: &mut App,
    change: impl FnOnce(bool) -> bool + 'static,
) {
    cx.defer(move |cx| {
        let mut next = crate::appearance::current(cx);
        next.italic_comments = change(next.italic_comments);
        publish_appearance(next, cx);
    });
}

pub(in crate::view) fn publish_appearance(next: crate::appearance::Appearance, cx: &mut App) {
    let current = crate::appearance::current(cx);
    if current == next {
        return;
    }
    gitcomet_ui_kit::globals::set(cx, next);
    preferences::patch::enqueue(appearance_ui_settings(current, next), cx);
    apply_to_windows_after_this_update(PreferenceChange::Fonts, cx);
    cx.refresh_windows();
}

fn appearance_ui_settings(
    previous: crate::appearance::Appearance,
    appearance: crate::appearance::Appearance,
) -> session::UiSettings {
    session::UiSettings {
        ui_density: (previous.density != appearance.density)
            .then(|| appearance.density.key().to_owned()),
        ui_font_size_px: (previous.ui_font_size_px != appearance.ui_font_size_px)
            .then_some(appearance.ui_font_size_px),
        editor_font_size_px: (previous.editor_font_size_px != appearance.editor_font_size_px)
            .then_some(appearance.editor_font_size_px),
        markdown_preview_font_size_px: (previous.markdown_preview_font_size_px
            != appearance.markdown_preview_font_size_px)
            .then_some(appearance.markdown_preview_font_size_px),
        italic_comments: (previous.italic_comments != appearance.italic_comments)
            .then_some(appearance.italic_comments),
        ..session::UiSettings::default()
    }
}

/// Sends `change` to every main window, and to the settings window for the
/// changes a main window can make too, once the caller's update is over.
pub(in crate::view) fn apply_to_windows_after_this_update(change: PreferenceChange, cx: &mut App) {
    let windows = cx.windows();
    cx.spawn(async move |cx: &mut gpui::AsyncApp| {
        cx.update(move |cx| {
            for window in windows {
                if let Some(main_window) = window.downcast::<GitCometView>() {
                    let _ = main_window.update(cx, |view, window, cx| {
                        view.apply_preference_change(&change, window, cx)
                    });
                } else if let Some(settings) =
                    window.downcast::<settings_window::SettingsWindowView>()
                {
                    let _ = settings
                        .update(cx, |view, _, cx| view.apply_preference_change(&change, cx));
                }
            }
        });
    })
    .detach();
}

/// A side panel header's minimum width. Shaping the tab labels is the cost,
/// so the width is measured again only when the kit's measure changes.
#[derive(Default)]
pub(in crate::view) struct HeaderMinimum {
    measure: Option<components::PanelHeaderMeasure>,
    width: Pixels,
}

impl HeaderMinimum {
    /// Whether the width changed; `None` is a pane without a header.
    fn update(&mut self, measure: Option<components::PanelHeaderMeasure>, window: &Window) -> bool {
        if self.measure == measure {
            return false;
        }
        let width = measure
            .as_ref()
            .map_or(px(0.0), |measure| measure.minimum_width(window));
        self.measure = measure;
        std::mem::replace(&mut self.width, width) != width
    }
}

impl GitCometView {
    pub(in crate::view) fn set_diff_engine(
        &mut self,
        next: DiffEngine,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.ui_model.read(cx).preferences.diff.engine == next {
            return;
        }
        self.update_ui_preferences(cx, move |preferences| preferences.diff.engine = next);
        self.ui_model.update(cx, |_, cx| cx.notify());
        self.diff_renderer
            .update(cx, |pane, cx| pane.set_diff_engine_default(next, cx));
        self.save_preference(PreferenceChange::DiffEngine(next), cx);
    }
    pub(in crate::view) fn set_remote_url_policy(
        &mut self,
        next: RemoteUrlPolicy,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.remote_url_policy == next {
            return;
        }
        self.remote_url_policy = next;
        self.store.dispatch(Msg::SetRemoteUrlPolicy(next));
        self.update_ui_preferences(cx, move |preferences| {
            preferences.security.remote_url_policy = next;
        });
        self.save_preference(PreferenceChange::RemoteUrlPolicy(next), cx);
    }

    pub(in crate::view) fn set_remote_markdown_image_policy(
        &mut self,
        next: RemoteMarkdownImagePolicy,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.remote_markdown_image_policy == next {
            return;
        }
        self.remote_markdown_image_policy = next;
        self.update_ui_preferences(cx, move |preferences| {
            preferences.security.remote_markdown_images = next;
        });
        self.diff_renderer.update(cx, |pane, cx| {
            pane.set_remote_markdown_image_policy(next, cx);
        });
        self.save_preference(PreferenceChange::RemoteMarkdownImagePolicy(next), cx);
    }

    pub(in crate::view) fn set_check_for_updates_on_startup(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.check_for_updates_on_startup == next {
            return;
        }
        self.check_for_updates_on_startup = next;
        self.update_ui_preferences(cx, move |preferences| {
            preferences.security.check_for_updates_on_startup = next;
        });
        self.save_preference(PreferenceChange::CheckForUpdatesOnStartup(next), cx);
    }

    pub(super) fn ui_scale(&self) -> ui_scale::UiScale {
        ui_scale::UiScale::from_percent(self.ui_scale_percent).with_appearance(self.theme.metrics)
    }

    pub(in crate::view) fn update_ui_preferences(
        &self,
        cx: &mut gpui::Context<Self>,
        update: impl FnOnce(&mut UiPreferences) + 'static,
    ) {
        self.ui_model
            .update(cx, |model, _cx| model.update_preferences(update));
    }

    pub(super) fn sync_cached_pane_widths_from_design(&mut self) {
        let scale = self.ui_scale();
        self.sidebar_width = scale.px(self.sidebar_width_design);
        self.details_width = scale.px(self.details_width_design);
    }

    pub(super) fn set_sidebar_width_from_pixels(&mut self, width: Pixels) {
        self.sidebar_width = width;
        self.sidebar_width_design = self.ui_scale().design_units_from_pixels(width);
    }

    pub(super) fn set_details_width_from_pixels(&mut self, width: Pixels) {
        self.details_width = width;
        self.details_width_design = self.ui_scale().design_units_from_pixels(width);
    }

    pub(super) fn scaled_px(&self, value: f32) -> Pixels {
        self.ui_scale().px(value)
    }

    pub(super) fn pane_collapsed_width(&self) -> Pixels {
        self.scaled_px(PANE_COLLAPSED_PX)
    }

    /// The room a side pane takes: its collapsed strip, or `width` and its
    /// resize handle.
    pub(super) fn pane_footprint(&self, collapsed: bool, width: Pixels) -> Pixels {
        if collapsed {
            self.pane_collapsed_width()
        } else {
            width + self.pane_resize_handle_width()
        }
    }

    pub(super) fn main_min_width(&self) -> Pixels {
        self.scaled_px(MAIN_MIN_PX)
    }

    pub(super) fn sidebar_min_width(&self) -> Pixels {
        self.scaled_px(SIDEBAR_MIN_PX)
            .max(self.sidebar_header_minimum.width)
    }

    pub(super) fn sync_panel_header_layout(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let scale = self.ui_scale();
        let theme = self.theme;
        let sidebar = self
            .sidebar_pane
            .update(cx, |pane, cx| pane.header_measure(theme, scale, window, cx));
        let details = self.details_listing().map(|listing| {
            Self::details_header(&listing, cx)
                .0
                .measure(theme, scale, window)
        });
        let sidebar_changed = self.sidebar_header_minimum.update(Some(sidebar), window);
        let details_changed = self.details_header_minimum.update(details, window);
        if sidebar_changed || details_changed {
            self.pane_resize = None;
        }
        if !renders_full_chrome(self.view_mode) {
            self.pane_window_size_request = None;
            return;
        }
        let base_minimum = crate::app::main_window_min_size_for_percent(self.ui_scale_percent);
        let current = window.viewport_size();
        let required = gpui::size(
            base_minimum.width.max(
                self.pane_footprint(self.sidebar_collapsed, self.sidebar_min_width())
                    + self.main_min_width()
                    + self.pane_footprint(self.details_collapsed, self.details_min_width()),
            ),
            current.height,
        );
        if current.width >= required.width {
            self.pane_window_size_request = None;
        } else if self.pane_window_size_request != Some((required, current)) {
            self.pane_window_size_request = Some((required, current));
            crate::app::ensure_window_respects_min_size(window, required);
        }
    }

    pub(super) fn details_min_width(&self) -> Pixels {
        self.scaled_px(DETAILS_MIN_PX)
            .max(self.details_header_minimum.width)
    }

    pub(super) fn pane_resize_handle_width(&self) -> Pixels {
        self.scaled_px(PANE_RESIZE_HANDLE_PX)
    }

    pub(crate) fn apply_ui_scale_percent(
        &mut self,
        percent: u32,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let percent = ui_scale::sanitize_percent(Some(percent));
        if self.ui_scale_percent == percent {
            return;
        }

        let previous_percent = self.ui_scale_percent;
        self.ui_scale_percent = percent;
        self.update_ui_preferences(cx, move |preferences| {
            preferences.appearance.ui_scale_percent = percent;
        });
        self.pane_resize = None;
        self.sidebar_width_anim_seq = self.sidebar_width_anim_seq.wrapping_add(1);
        self.details_width_anim_seq = self.details_width_anim_seq.wrapping_add(1);
        self.sidebar_width_animating = false;
        self.details_width_animating = false;

        ui_scale::apply_to_window(window, percent);
        crate::app::ensure_window_respects_min_size(
            window,
            crate::app::main_window_min_size_for_percent(percent),
        );

        self.last_window_size = window.viewport_size();
        self.sync_cached_pane_widths_from_design();

        let change_tracking_view = self.change_tracking_view;
        self.details_pane.update(cx, |pane, cx| {
            pane.apply_ui_scale_percent(previous_percent, percent, change_tracking_view, cx);
        });
        self.diff_renderer.update(cx, |pane, cx| {
            pane.apply_ui_scale_percent(previous_percent, percent, cx);
        });
        self.main_pane
            .read(cx)
            .history_view
            .clone()
            .update(cx, |history, cx| {
                history.apply_ui_scale_percent(previous_percent, percent, cx);
            });
        self.reflog_pane.update(cx, |pane, cx| {
            pane.set_ui_scale_percent(percent, cx);
        });
        self.popover_host.update(cx, |_host, cx| {
            cx.notify();
        });

        self.clamp_pane_widths_to_window();
        self.notify_font_preferences_changed(cx);
        self.schedule_layout_persist(cx);
    }

    /// Change the global theme preference. A window whose workspace
    /// overrides the theme records it but keeps its own look.
    pub(super) fn set_theme_mode(
        &mut self,
        mode: ThemeMode,
        appearance: gpui::WindowAppearance,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.theme_mode == mode {
            return;
        }

        self.theme_mode = mode.clone();
        self.window_appearance = appearance;
        let shared_mode = mode.clone();
        self.update_ui_preferences(cx, move |preferences| {
            preferences.appearance.theme_mode = shared_mode;
        });
        if self.workspace_theme_mode.is_none() {
            self.set_theme(mode.resolve_theme(appearance), cx);
        }
        self.save_preference(PreferenceChange::ThemeMode(mode), cx);
    }

    pub(super) fn effective_theme_mode(&self) -> &ThemeMode {
        self.workspace_theme_mode
            .as_ref()
            .unwrap_or(&self.theme_mode)
    }

    /// Re-read this window's workspace theme override from the manager.
    /// An unknown key (for example a deleted user theme) counts as no override.
    pub(crate) fn sync_workspace_theme_override(&mut self, cx: &mut gpui::Context<Self>) {
        let mode = self.workspace_id.and_then(|id| {
            crate::workspaces::with_workspace(cx, id, |workspace| {
                workspace
                    .theme_mode
                    .as_deref()
                    .and_then(ThemeMode::from_key)
            })
            .flatten()
        });
        if self.workspace_theme_mode == mode {
            return;
        }
        self.workspace_theme_mode = mode;
        let theme = self
            .effective_theme_mode()
            .resolve_theme(self.window_appearance);
        self.set_theme(theme, cx);
    }

    fn sync_date_preferences_to_children(&mut self, cx: &mut gpui::Context<Self>) {
        let format = self.date_time_format;
        let timezone = self.timezone;
        let show_timezone = self.show_timezone;
        self.diff_renderer.update(cx, |pane, cx| {
            pane.set_date_time_format(format, cx);
        });
        self.main_pane.update(cx, |pane, cx| {
            pane.history_view
                .update(cx, |history, cx| history.set_date_time_format(format, cx));
            pane.set_timezone(timezone, cx);
            pane.set_show_timezone(show_timezone, cx);
        });
        self.details_pane.update(cx, |pane, cx| {
            pane.set_date_settings(format, timezone, show_timezone, cx)
        });
        self.reflog_pane.update(cx, |pane, cx| {
            pane.set_date_settings(format, timezone, show_timezone, cx)
        });
        if let Some(pane) = self.sidebar_pane.read(cx).file_history_pane().cloned() {
            pane.update(cx, |pane, cx| {
                pane.set_date_settings(format, timezone, show_timezone, cx)
            });
        }
        self.sidebar_pane.update(cx, |pane, cx| {
            pane.set_date_settings(format, timezone, show_timezone, cx)
        });
        self.popover_host.update(cx, |host, cx| {
            host.set_date_time_format(format, cx);
            host.set_timezone(timezone, cx);
            host.set_show_timezone(show_timezone, cx);
        });
    }

    pub(in crate::view) fn set_date_time_format_preference(
        &mut self,
        format: DateTimeFormat,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.date_time_format == format {
            return;
        }
        self.date_time_format = format;
        self.update_ui_preferences(cx, move |preferences| {
            preferences.appearance.date_time_format = format;
        });
        self.sync_date_preferences_to_children(cx);
        self.save_preference(PreferenceChange::DateTimeFormat(format), cx);
    }

    pub(in crate::view) fn set_timezone_preference(
        &mut self,
        timezone: Timezone,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.timezone == timezone {
            return;
        }
        self.timezone = timezone;
        self.update_ui_preferences(cx, move |preferences| {
            preferences.appearance.timezone = timezone;
        });
        self.sync_date_preferences_to_children(cx);
        self.save_preference(PreferenceChange::Timezone(timezone), cx);
    }

    pub(in crate::view) fn set_show_timezone_preference(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.show_timezone == enabled {
            return;
        }
        self.show_timezone = enabled;
        self.update_ui_preferences(cx, move |preferences| {
            preferences.appearance.show_timezone = enabled;
        });
        self.sync_date_preferences_to_children(cx);
        self.save_preference(PreferenceChange::ShowTimezone(enabled), cx);
    }

    pub(in crate::view) fn set_sidebar_sections_preference(
        &mut self,
        sidebar: super::preferences::SidebarPreferences,
        cx: &mut gpui::Context<Self>,
    ) {
        let preference = sidebar.clone();
        self.update_ui_preferences(cx, move |preferences| {
            preferences.sidebar = preference;
        });
        self.sidebar_pane
            .update(cx, |pane, cx| pane.set_sidebar_preferences(sidebar, cx));
        // Redraws the rail and closes the flyout of a section now hidden.
        self.collapsed_rail_changed(cx);
    }

    pub(in crate::view) fn set_show_repo_tab_close_button_preference(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.update_ui_preferences(cx, move |preferences| {
            preferences.appearance.show_repo_tab_close_button = enabled;
        });
        self.repo_tabs_bar.update(cx, |bar, cx| {
            bar.set_show_close_button(enabled, cx);
        });
    }

    pub(in crate::view) fn set_change_tracking_view(
        &mut self,
        next: ChangeTrackingView,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.change_tracking_view == next {
            return;
        }

        self.change_tracking_view = next;
        self.update_ui_preferences(cx, move |preferences| {
            preferences.change_tracking.view = next;
        });
        self.details_pane
            .update(cx, |pane, cx| pane.set_change_tracking_view(next, cx));
        self.popover_host
            .update(cx, |host, cx| host.sync_change_tracking_view(next, cx));
        self.save_preference(PreferenceChange::ChangeTrackingView(next), cx);
    }

    pub(in crate::view) fn set_file_list_layout(
        &mut self,
        next: FileListLayout,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.file_list_layout == next {
            return;
        }

        self.file_list_layout = next;
        self.update_ui_preferences(cx, move |preferences| {
            preferences.file_lists.layout = next;
        });
        gitcomet_ui_kit::globals::update_default::<crate::view::FileListDefaults, _>(
            cx,
            |defaults| {
                defaults.layout = next;
            },
        );
        self.details_pane
            .update(cx, |pane, cx| pane.set_file_list_layout(next, cx));
        self.save_preference(PreferenceChange::FileListLayout(next), cx);
    }

    pub(in crate::view) fn set_file_list_sort(
        &mut self,
        next: crate::view::rows::CommitFileSort,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.file_list_sort == next {
            return;
        }

        self.file_list_sort = next;
        self.update_ui_preferences(cx, move |preferences| {
            preferences.file_lists.sort = next;
        });
        gitcomet_ui_kit::globals::update_default::<crate::view::FileListDefaults, _>(
            cx,
            |defaults| {
                defaults.sort = next;
            },
        );
        self.details_pane
            .update(cx, |pane, cx| pane.set_default_file_list_sort(next, cx));
        self.save_preference(PreferenceChange::FileListSort(next), cx);
    }

    pub(in crate::view) fn set_diff_scroll_sync(
        &mut self,
        next: DiffScrollSync,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.diff_scroll_sync == next {
            return;
        }

        self.diff_scroll_sync = next;
        self.update_ui_preferences(cx, move |preferences| {
            preferences.diff.scroll_sync = next;
        });
        self.diff_renderer
            .update(cx, |pane, cx| pane.set_diff_scroll_sync(next, cx));
        self.save_preference(PreferenceChange::DiffScrollSync(next), cx);
    }

    pub(in crate::view) fn set_diff_view_mode(
        &mut self,
        next: DiffViewMode,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.diff_view_mode == next {
            return;
        }

        self.diff_view_mode = next;
        self.update_ui_preferences(cx, move |preferences| {
            preferences.diff.view_mode = next;
        });
        self.diff_renderer
            .update(cx, |pane, cx| pane.set_diff_view_mode(next, cx));
        self.save_preference(PreferenceChange::DiffViewMode(next), cx);
    }

    pub(in crate::view) fn set_annotate_enabled(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.annotate_enabled == next {
            return;
        }

        self.annotate_enabled = next;
        self.update_ui_preferences(cx, move |preferences| {
            preferences.diff.annotate_enabled = next;
        });
        // Blame is an annotation column, not a view mode: it renders in the left
        // column in Split (see `rows::diff`, `annotation_active() && is_left`)
        // just as it does in Inline, and the wrap widths already account for it
        // in both. Toggling it must leave the selected mode alone.
        self.diff_renderer
            .update(cx, |pane, cx| pane.set_annotate_enabled(next, cx));
        preferences::patch::enqueue(
            session::UiSettings {
                annotate_enabled: Some(next),
                ..Default::default()
            },
            cx,
        );
    }

    pub(super) fn apply_diff_content_mode_preference(
        &mut self,
        next: DiffContentMode,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.diff_content_mode == next {
            return false;
        }

        self.diff_content_mode = next;
        self.update_ui_preferences(cx, move |preferences| {
            preferences.diff.content_mode = next;
        });
        self.save_preference(PreferenceChange::DiffContentMode(next), cx);
        true
    }

    /// Takes a diff setting changed in a pane as the window's preference.
    pub(in crate::view) fn sync_diff_preference_from_pane(
        &mut self,
        preference: DiffPreference,
        cx: &mut gpui::Context<Self>,
    ) {
        match preference {
            DiffPreference::Content(value) => self.sync_diff_content_mode_from_pane(value, cx),
            DiffPreference::Stream(on) => self.set_diff_stream(on, cx),
            DiffPreference::Whitespace(value) => {
                self.sync_diff_whitespace_mode_from_pane(value, cx)
            }
            DiffPreference::Case(value) => self.sync_diff_case_mode_from_pane(value, cx),
            DiffPreference::LayoutMode(value) => self.sync_diff_layout_mode_from_pane(value, cx),
            DiffPreference::RevealWhitespace(value) => {
                self.sync_diff_reveal_whitespace_chars_from_pane(value, cx)
            }
            DiffPreference::Wrap(value) => self.sync_diff_word_wrap_from_pane(value, cx),
            DiffPreference::Lens(value) => self.sync_diff_lens_from_pane(value, cx),
            DiffPreference::LineNumbers(value) => {
                self.sync_diff_show_line_numbers_from_pane(value, cx)
            }
            DiffPreference::Layout(value) => self.set_diff_view_mode(value, cx),
            DiffPreference::Annotate(value) => self.set_annotate_enabled(value, cx),
        }
    }

    /// Shows every file of the list as one stream, or one at a time, and
    /// remembers the choice.
    pub(in crate::view) fn set_diff_stream(&mut self, on: bool, cx: &mut gpui::Context<Self>) {
        let changed = self.ui_model.read(cx).preferences.diff.stream != on;
        self.update_ui_preferences(cx, move |preferences| {
            preferences.diff.stream = on;
        });
        if changed {
            preferences::patch::enqueue(
                session::UiSettings {
                    diff_stream: Some(on),
                    ..Default::default()
                },
                cx,
            );
        }
        self.store
            .dispatch(gitcomet_state::diff_session::DiffStreamMsg::SetMode {
                mode: diff_selection_mode(on),
            });
    }

    // DiffRenderer sometimes owns the active GPUI update when the diff-header
    // toggle is clicked, so syncing the root preference must not call back into
    // `diff_renderer.update(...)`.
    pub(in crate::view) fn sync_diff_content_mode_from_pane(
        &mut self,
        next: DiffContentMode,
        cx: &mut gpui::Context<Self>,
    ) {
        let _ = self.apply_diff_content_mode_preference(next, cx);
    }

    pub(in crate::view) fn set_diff_content_mode(
        &mut self,
        next: DiffContentMode,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.apply_diff_content_mode_preference(next, cx) {
            return;
        }

        self.diff_renderer
            .update(cx, |pane, cx| pane.set_diff_content_mode(next, cx));
    }

    pub(super) fn apply_diff_whitespace_mode_preference(
        &mut self,
        next: DiffWhitespaceMode,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.diff_whitespace_mode == next {
            return false;
        }

        self.diff_whitespace_mode = next;
        self.update_ui_preferences(cx, move |preferences| {
            preferences.diff.whitespace_mode = next;
        });
        self.save_preference(PreferenceChange::DiffWhitespaceMode(next), cx);
        true
    }

    pub(in crate::view) fn sync_diff_whitespace_mode_from_pane(
        &mut self,
        next: DiffWhitespaceMode,
        cx: &mut gpui::Context<Self>,
    ) {
        let _ = self.apply_diff_whitespace_mode_preference(next, cx);
    }

    pub(in crate::view) fn set_diff_whitespace_mode(
        &mut self,
        next: DiffWhitespaceMode,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.apply_diff_whitespace_mode_preference(next, cx) {
            return;
        }

        self.diff_renderer
            .update(cx, |pane, cx| pane.choose_diff_whitespace_mode(next, cx));
    }

    pub(super) fn apply_diff_case_mode_preference(
        &mut self,
        next: DiffCaseMode,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.ui_model.read(cx).preferences.diff.case_mode == next {
            return false;
        }

        self.update_ui_preferences(cx, move |preferences| {
            preferences.diff.case_mode = next;
        });
        self.save_preference(PreferenceChange::DiffCaseMode(next), cx);
        true
    }

    pub(in crate::view) fn sync_diff_case_mode_from_pane(
        &mut self,
        next: DiffCaseMode,
        cx: &mut gpui::Context<Self>,
    ) {
        let _ = self.apply_diff_case_mode_preference(next, cx);
    }

    pub(in crate::view) fn set_diff_case_mode(
        &mut self,
        next: DiffCaseMode,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.apply_diff_case_mode_preference(next, cx) {
            return;
        }

        self.diff_renderer
            .update(cx, |pane, cx| pane.set_diff_case_mode(next, cx));
    }

    pub(super) fn apply_diff_layout_mode_preference(
        &mut self,
        next: DiffLayoutMode,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.ui_model.read(cx).preferences.diff.layout_mode == next {
            return false;
        }

        self.update_ui_preferences(cx, move |preferences| {
            preferences.diff.layout_mode = next;
        });
        self.save_preference(PreferenceChange::DiffLayoutMode(next), cx);
        true
    }

    pub(in crate::view) fn sync_diff_layout_mode_from_pane(
        &mut self,
        next: DiffLayoutMode,
        cx: &mut gpui::Context<Self>,
    ) {
        let _ = self.apply_diff_layout_mode_preference(next, cx);
    }

    pub(in crate::view) fn set_diff_layout_mode(
        &mut self,
        next: DiffLayoutMode,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.apply_diff_layout_mode_preference(next, cx) {
            return;
        }

        self.diff_renderer
            .update(cx, |pane, cx| pane.set_diff_layout_mode(next, cx));
    }

    pub(super) fn apply_diff_reveal_whitespace_chars_preference(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.diff_reveal_whitespace_chars == next {
            return false;
        }

        self.diff_reveal_whitespace_chars = next;
        self.update_ui_preferences(cx, move |preferences| {
            preferences.diff.reveal_whitespace_chars = next;
        });
        self.save_preference(PreferenceChange::DiffRevealWhitespaceChars(next), cx);
        true
    }

    pub(in crate::view) fn sync_diff_reveal_whitespace_chars_from_pane(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let _ = self.apply_diff_reveal_whitespace_chars_preference(next, cx);
    }

    pub(in crate::view) fn set_diff_reveal_whitespace_chars(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.apply_diff_reveal_whitespace_chars_preference(next, cx) {
            return;
        }

        self.diff_renderer.update(cx, |pane, cx| {
            pane.set_diff_reveal_whitespace_chars(next, cx)
        });
    }

    pub(super) fn apply_diff_word_wrap_preference(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.diff_word_wrap == next {
            return false;
        }

        self.diff_word_wrap = next;
        self.update_ui_preferences(cx, move |preferences| {
            preferences.diff.word_wrap = next;
        });
        self.save_preference(PreferenceChange::DiffWordWrap(next), cx);
        true
    }

    pub(in crate::view) fn sync_diff_word_wrap_from_pane(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let _ = self.apply_diff_word_wrap_preference(next, cx);
    }

    pub(in crate::view) fn set_diff_word_wrap(&mut self, next: bool, cx: &mut gpui::Context<Self>) {
        if !self.apply_diff_word_wrap_preference(next, cx) {
            return;
        }

        self.diff_renderer
            .update(cx, |pane, cx| pane.set_diff_word_wrap(next, cx));
    }

    pub(super) fn apply_diff_lens_preference(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.ui_model.read(cx).preferences.diff.lens == next {
            return false;
        }

        self.update_ui_preferences(cx, move |preferences| {
            preferences.diff.lens = next;
        });
        self.save_preference(PreferenceChange::DiffLens(next), cx);
        true
    }

    pub(in crate::view) fn sync_diff_lens_from_pane(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let _ = self.apply_diff_lens_preference(next, cx);
    }

    pub(in crate::view) fn set_diff_lens(&mut self, next: bool, cx: &mut gpui::Context<Self>) {
        if !self.apply_diff_lens_preference(next, cx) {
            return;
        }

        self.diff_renderer
            .update(cx, |pane, cx| pane.set_diff_lens(next, cx));
    }

    /// The default tab size, from the settings window.
    pub(in crate::view) fn set_diff_tab_size(&mut self, next: u8, cx: &mut gpui::Context<Self>) {
        let next = next.clamp(1, crate::view::tab_width::MAX_TAB_WIDTH);
        if self.diff_tab_size == next {
            return;
        }
        self.diff_tab_size = next;
        self.update_ui_preferences(cx, move |preferences| {
            preferences.diff.tab_size = next;
        });
        self.save_preference(PreferenceChange::DiffTabSize(next), cx);
        self.diff_renderer
            .update(cx, |pane, cx| pane.set_default_tab_size(next, cx));
    }

    pub(super) fn apply_diff_show_line_numbers_preference(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.diff_show_line_numbers == next {
            return false;
        }

        self.diff_show_line_numbers = next;
        self.update_ui_preferences(cx, move |preferences| {
            preferences.diff.show_line_numbers = next;
        });
        self.save_preference(PreferenceChange::DiffShowLineNumbers(next), cx);
        true
    }

    pub(in crate::view) fn sync_diff_show_line_numbers_from_pane(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let _ = self.apply_diff_show_line_numbers_preference(next, cx);
    }

    pub(in crate::view) fn set_diff_show_line_numbers(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.apply_diff_show_line_numbers_preference(next, cx) {
            return;
        }

        self.diff_renderer
            .update(cx, |pane, cx| pane.set_diff_show_line_numbers(next, cx));
    }

    /// Show the file the main pane has open in the sidebar's file explorer,
    /// expanding the folders on the way to it and scrolling it into view.
    ///
    /// Switches the sidebar to Files when it is showing Branches — the action is
    /// reachable from the menu, the palette and a shortcut, so the tree it acts
    /// on may not even be visible.
    pub(crate) fn locate_open_file_in_explorer(&mut self, cx: &mut gpui::Context<Self>) {
        if self.sidebar_collapsed {
            self.set_sidebar_collapsed(false, cx);
        }
        self.sidebar_pane
            .update(cx, |pane, cx| pane.locate_open_file(cx));
        cx.notify();
    }

    /// Mirrors the settings window's auto-save toggle into the pane that owns
    /// the file editor. The main window never writes this back (the settings
    /// window is the only writer), so there is no persist call here.
    pub(in crate::view) fn set_auto_save_file_edits(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.auto_save_file_edits == next {
            return;
        }
        self.auto_save_file_edits = next;
        self.update_ui_preferences(cx, move |preferences| {
            preferences.file_editing.auto_save = next;
        });
        self.diff_renderer
            .update(cx, |pane, cx| pane.set_auto_save_file_edits(next, cx));
    }

    /// Mirrors the settings window's toggle, its only writer, into the pane.
    pub(in crate::view) fn set_open_next_file_after_last_change(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.update_ui_preferences(cx, move |preferences| {
            preferences.staging.open_next_file_after_last_change = next;
        });
        self.diff_renderer.update(cx, |pane, _cx| {
            pane.set_open_next_file_after_last_change(next);
        });
    }

    fn sync_commit_message_settings(&self, cx: &mut gpui::Context<Self>) {
        let staging = self.ui_model.read(cx).preferences.staging;
        self.details_pane.update(cx, |pane, cx| {
            pane.set_commit_message_settings(
                staging.commit_message_limits,
                staging.commit_message_auto_wrap,
                cx,
            )
        });
    }

    fn dismiss_history_layout_popovers(&mut self, cx: &mut gpui::Context<Self>) {
        self.dismiss_history_refs_menus(cx);
        self.dismiss_commit_message_hover(cx);
        if self.active_context_menu_invoker.as_deref() == Some("history_mode_header") {
            self.popover_host
                .update(cx, |host, cx| host.close_popover(cx));
        }
    }

    pub(in crate::view) fn set_history_branch_names(
        &mut self,
        next: HistoryBranchNamesMode,
        cx: &mut gpui::Context<Self>,
    ) {
        self.dismiss_history_layout_popovers(cx);
        self.update_ui_preferences(cx, move |preferences| {
            preferences.history.branch_names = next;
        });
        self.main_pane
            .update(cx, |pane, cx| pane.set_history_branch_names(next, cx));
    }

    pub(in crate::view) fn set_history_column_preferences(
        &mut self,
        show_graph: bool,
        show_author: bool,
        show_date: bool,
        show_sha: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.dismiss_history_layout_popovers(cx);
        self.update_ui_preferences(cx, move |preferences| {
            preferences.history.show_graph = show_graph;
            preferences.history.show_author = show_author;
            preferences.history.show_date = show_date;
            preferences.history.show_sha = show_sha;
        });
        self.main_pane.update(cx, |pane, cx| {
            pane.set_history_column_preferences(show_graph, show_author, show_date, show_sha, cx);
        });
        self.save_preference(
            PreferenceChange::HistoryColumns {
                graph: show_graph,
                author: show_author,
                date: show_date,
                sha: show_sha,
            },
            cx,
        );
    }

    pub(in crate::view) fn reset_history_column_widths(&mut self, cx: &mut gpui::Context<Self>) {
        self.dismiss_history_layout_popovers(cx);
        self.main_pane
            .update(cx, |pane, cx| pane.reset_history_column_widths(cx));
        self.schedule_layout_persist(cx);
    }

    pub(in crate::view) fn set_history_highlight_commit_chain(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.update_ui_preferences(cx, move |preferences| {
            preferences.history.highlight_commit_chain = enabled;
        });
        self.main_pane.update(cx, |pane, cx| {
            pane.set_history_highlight_commit_chain(enabled, cx);
        });
        cx.notify();
    }

    pub(in crate::view) fn set_history_show_graph_gradient(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.update_ui_preferences(cx, move |preferences| {
            preferences.history.show_graph_gradient = enabled;
        });
        self.main_pane.update(cx, |pane, cx| {
            pane.set_history_show_graph_gradient(enabled, cx);
        });
        cx.notify();
    }

    pub(in crate::view) fn set_history_relative_dates(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.update_ui_preferences(cx, move |preferences| {
            preferences.history.relative_dates = enabled;
        });
        self.main_pane.update(cx, |pane, cx| {
            pane.set_history_relative_dates(enabled, cx);
        });
        if let Some(pane) = self.sidebar_pane.read(cx).file_history_pane().cloned() {
            pane.update(cx, |pane, cx| pane.set_relative_dates(enabled, cx));
        }
        self.popover_host
            .update(cx, |host, cx| host.set_history_relative_dates(enabled, cx));
        self.save_preference(PreferenceChange::HistoryRelativeDates(enabled), cx);
    }

    pub(in crate::view) fn set_history_tag_preferences(
        &mut self,
        show_tags: bool,
        tag_fetch_mode: gitcomet_state::model::GitLogTagFetchMode,
        cx: &mut gpui::Context<Self>,
    ) {
        self.update_ui_preferences(cx, move |preferences| {
            preferences.history.show_tags = show_tags;
            preferences.history.tag_fetch_mode = tag_fetch_mode;
        });
        let auto_fetch_tags_on_repo_activation = matches!(
            tag_fetch_mode,
            gitcomet_state::model::GitLogTagFetchMode::OnRepositoryActivation
        );
        self.main_pane.update(cx, |pane, cx| {
            pane.set_history_tag_preferences(show_tags, auto_fetch_tags_on_repo_activation, cx);
        });
        let verify_commit_signatures = self
            .ui_model
            .read(cx)
            .preferences
            .history
            .verify_commit_signatures;
        // The reducer loads whatever tags the new settings need.
        self.store.dispatch(Msg::SetGitLogSettings {
            show_history_tags: show_tags,
            tag_fetch_mode,
            verify_commit_signatures,
        });
        self.save_preference(
            PreferenceChange::HistoryTags {
                show: show_tags,
                fetch_mode: tag_fetch_mode,
            },
            cx,
        );
    }

    pub(in crate::view) fn set_verify_commit_signatures_preference(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.update_ui_preferences(cx, move |preferences| {
            preferences.history.verify_commit_signatures = enabled;
        });
        let (show_history_tags, tag_fetch_mode) = {
            let history = &self.ui_model.read(cx).preferences.history;
            (history.show_tags, history.tag_fetch_mode)
        };
        self.store.dispatch(Msg::SetGitLogSettings {
            show_history_tags,
            tag_fetch_mode,
            verify_commit_signatures: enabled,
        });
        if enabled {
            self.refresh_signing_tools(true, cx);
        } else {
            self.cancel_signing_tools_probe();
        }
        self.save_preference(PreferenceChange::VerifyCommitSignatures(enabled), cx);
    }

    pub(in crate::view) fn set_default_tag_type_preference(
        &mut self,
        tag_type: DefaultTagType,
        cx: &mut gpui::Context<Self>,
    ) {
        self.update_ui_preferences(cx, move |preferences| {
            preferences.repository.default_tag_type = tag_type;
        });
        self.store.dispatch(Msg::SetDefaultTagType(tag_type));
    }

    pub(in crate::view) fn set_hidden_ref_settings_preference(
        &mut self,
        settings: gitcomet_state::model::HiddenRefSettings,
        cx: &mut gpui::Context<Self>,
    ) {
        let filter = settings.filter(gitcomet_core::identity::current().history_ref_presets());
        self.update_ui_preferences(cx, move |preferences| {
            preferences.history.hidden_ref_settings = settings;
        });
        self.store.dispatch(Msg::SetHistoryHiddenRefs(filter));
    }

    pub(in crate::view) fn set_large_file_settings_preference(
        &mut self,
        settings: gitcomet_state::model::LargeFileSettings,
        cx: &mut gpui::Context<Self>,
    ) {
        self.update_ui_preferences(cx, move |preferences| {
            preferences.large_files = settings;
        });
        self.store.dispatch(Msg::SetLargeFileSettings(settings));
    }

    pub(in crate::view) fn set_remote_prune_preference(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.update_ui_preferences(cx, move |preferences| {
            preferences.remotes.prune_deleted_remote_branches_on_fetch = enabled;
        });
        self.dispatch_remote_settings(cx);
    }

    pub(in crate::view) fn set_pull_fetch_scope_preference(
        &mut self,
        scope: gitcomet_core::services::PullFetchScope,
        cx: &mut gpui::Context<Self>,
    ) {
        self.update_ui_preferences(cx, move |preferences| {
            preferences.remotes.pull_fetch_scope = scope;
        });
        self.dispatch_remote_settings(cx);
    }

    fn dispatch_remote_settings(&mut self, cx: &mut gpui::Context<Self>) {
        let settings = self.ui_model.read(cx).preferences.remotes.store_settings();
        self.store.dispatch(Msg::SetRemoteSettings(settings));
    }

    pub(in crate::view) fn set_auto_fetch_preference(
        &mut self,
        settings: gitcomet_state::model::AutoFetchSettings,
        cx: &mut gpui::Context<Self>,
    ) {
        self.update_ui_preferences(cx, move |preferences| {
            preferences.remotes.auto_fetch = settings;
        });
        self.dispatch_remote_settings(cx);
    }

    pub(in crate::view) fn set_maintenance_recommendation_preference(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.update_ui_preferences(cx, move |preferences| {
            preferences.maintenance.recommend = enabled;
        });
        self.store
            .dispatch(Msg::SetMaintenanceSettings(MaintenanceSettings {
                recommend: enabled,
            }));
    }

    pub(in crate::view) fn set_submodule_settings_preference(
        &mut self,
        settings: gitcomet_state::model::SubmoduleSettings,
        cx: &mut gpui::Context<Self>,
    ) {
        self.update_ui_preferences(cx, move |preferences| {
            preferences.submodules = settings;
        });
        self.store.dispatch(Msg::SetSubmoduleSettings(settings));
    }

    pub(in crate::view) fn set_files_follow_selected_commit_preference(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.update_ui_preferences(cx, move |preferences| {
            preferences.history.files_follow_selected_commit = enabled;
        });
        self.store
            .dispatch(Msg::SetFileBrowserSettings(FileBrowserSettings {
                follow_selected_commit: enabled,
            }));
    }

    pub(in crate::view) fn set_default_history_mode_preference(
        &mut self,
        mode: gitcomet_core::domain::HistoryMode,
        cx: &mut gpui::Context<Self>,
    ) {
        self.update_ui_preferences(cx, move |preferences| {
            preferences.history.default_mode = mode;
        });
    }
}

impl GitCometView {
    /// Applies a change the settings window broadcast to every main window.
    pub(in crate::view) fn apply_preference_change(
        &mut self,
        change: &PreferenceChange,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let previous = std::mem::replace(&mut self.ui_persistence.receiving, true);
        match change.clone() {
            PreferenceChange::Terminal(next) => self.apply_terminal_preferences(next, cx),
            PreferenceChange::Toast(kind, message) => self.push_toast(kind, message, cx),
            PreferenceChange::ThemeMode(mode) => self.set_theme_mode(mode, window.appearance(), cx),
            PreferenceChange::Fonts => self.notify_font_preferences_changed(cx),
            PreferenceChange::DateTimeFormat(format) => {
                self.set_date_time_format_preference(format, cx)
            }
            PreferenceChange::Timezone(timezone) => self.set_timezone_preference(timezone, cx),
            PreferenceChange::ShowTimezone(enabled) => {
                self.set_show_timezone_preference(enabled, cx)
            }
            PreferenceChange::ShowRepoTabCloseButton(enabled) => {
                self.set_show_repo_tab_close_button_preference(enabled, cx)
            }
            PreferenceChange::GroupWorktreeTabs => {
                let enabled = cx
                    .try_read_global::<TabGrouping>()
                    .expect("TabGrouping global")
                    .0;
                self.update_ui_preferences(cx, move |preferences| {
                    preferences.appearance.group_worktree_tabs = enabled;
                });
                self.store.dispatch(set_tab_grouping(enabled));
            }
            PreferenceChange::ChangeTrackingView(next) => self.set_change_tracking_view(next, cx),
            PreferenceChange::FileListLayout(next) => self.set_file_list_layout(next, cx),
            PreferenceChange::FileListSort(next) => self.set_file_list_sort(next, cx),
            PreferenceChange::DiffScrollSync(next) => self.set_diff_scroll_sync(next, cx),
            PreferenceChange::DiffContentMode(next) => self.set_diff_content_mode(next, cx),
            PreferenceChange::DiffWhitespaceMode(next) => self.set_diff_whitespace_mode(next, cx),
            PreferenceChange::DiffCaseMode(next) => self.set_diff_case_mode(next, cx),
            PreferenceChange::DiffLayoutMode(next) => self.set_diff_layout_mode(next, cx),
            PreferenceChange::DiffViewMode(next) => self.set_diff_view_mode(next, cx),
            PreferenceChange::DiffEngine(next) => self.set_diff_engine(next, cx),
            PreferenceChange::DiffRevealWhitespaceChars(next) => {
                self.set_diff_reveal_whitespace_chars(next, cx)
            }
            PreferenceChange::DiffWordWrap(next) => self.set_diff_word_wrap(next, cx),
            PreferenceChange::DiffLens(next) => self.set_diff_lens(next, cx),
            PreferenceChange::DiffTabSize(next) => self.set_diff_tab_size(next, cx),
            PreferenceChange::DiffShowLineNumbers(next) => {
                self.set_diff_show_line_numbers(next, cx)
            }
            PreferenceChange::AutoSaveFileEdits(next) => self.set_auto_save_file_edits(next, cx),
            PreferenceChange::OpenNextFileAfterLastChange(next) => {
                self.set_open_next_file_after_last_change(next, cx)
            }
            PreferenceChange::CommitMessageAutoWrap(next) => {
                self.update_ui_preferences(cx, move |prefs| {
                    prefs.staging.commit_message_auto_wrap = next
                });
                self.sync_commit_message_settings(cx);
            }
            PreferenceChange::CommitMessageLimits(next) => {
                self.update_ui_preferences(cx, move |prefs| {
                    prefs.staging.commit_message_limits = next
                });
                self.sync_commit_message_settings(cx);
            }
            PreferenceChange::RemoteMarkdownImagePolicy(next) => {
                self.set_remote_markdown_image_policy(next, cx)
            }
            PreferenceChange::RemoteUrlPolicy(next) => self.set_remote_url_policy(next, cx),
            PreferenceChange::CheckForUpdatesOnStartup(next) => {
                self.set_check_for_updates_on_startup(next, cx)
            }
            PreferenceChange::HistoryBranchNames(next) => self.set_history_branch_names(next, cx),
            PreferenceChange::HistoryColumns {
                graph,
                author,
                date,
                sha,
            } => self.set_history_column_preferences(graph, author, date, sha, cx),
            PreferenceChange::HistoryHighlightCommitChain(enabled) => {
                self.set_history_highlight_commit_chain(enabled, cx)
            }
            PreferenceChange::HistoryShowGraphGradient(enabled) => {
                self.set_history_show_graph_gradient(enabled, cx)
            }
            PreferenceChange::FilesFollowSelectedCommit(enabled) => {
                self.set_files_follow_selected_commit_preference(enabled, cx)
            }
            PreferenceChange::HistoryRelativeDates(enabled) => {
                self.set_history_relative_dates(enabled, cx)
            }
            PreferenceChange::HistoryTags { show, fetch_mode } => {
                self.set_history_tag_preferences(show, fetch_mode, cx)
            }
            PreferenceChange::VerifyCommitSignatures(enabled) => {
                self.set_verify_commit_signatures_preference(enabled, cx)
            }
            PreferenceChange::DefaultHistoryMode(mode) => {
                self.set_default_history_mode_preference(mode, cx)
            }
            PreferenceChange::DefaultTagType(tag_type) => {
                self.set_default_tag_type_preference(tag_type, cx)
            }
            PreferenceChange::GitActivityAutoOpen(mode) => {
                self.update_ui_preferences(cx, move |preferences| {
                    preferences.activity.auto_open = mode;
                })
            }
            PreferenceChange::LargeFileSettings(settings) => {
                self.set_large_file_settings_preference(settings, cx)
            }
            PreferenceChange::HiddenRefSettings(settings) => {
                self.set_hidden_ref_settings_preference(settings, cx)
            }
            PreferenceChange::RemotePrune(enabled) => self.set_remote_prune_preference(enabled, cx),
            PreferenceChange::PullFetchScope(scope) => {
                self.set_pull_fetch_scope_preference(scope, cx)
            }
            PreferenceChange::AutoFetch(settings) => self.set_auto_fetch_preference(settings, cx),
            PreferenceChange::MaintenanceRecommendations(enabled) => {
                self.set_maintenance_recommendation_preference(enabled, cx)
            }
            PreferenceChange::SubmoduleSettings(settings) => {
                self.set_submodule_settings_preference(settings, cx)
            }
            PreferenceChange::SidebarSections => {
                if let Some(sidebar) = panes::section_preferences::current_sidebar_preferences(cx) {
                    self.set_sidebar_sections_preference(sidebar, cx);
                }
            }
            PreferenceChange::ResetHistoryColumnWidths => self.reset_history_column_widths(cx),
            PreferenceChange::GitRuntime(runtime) => {
                self.cancel_large_file_tools_probe();
                self.cancel_signing_tools_probe();
                self.store.dispatch(Msg::SetGitRuntimeState(runtime));
            }
            PreferenceChange::LargeFileTools(publication) => {
                self.accept_large_file_tools_publication(publication, cx);
            }
        }
        self.ui_persistence.receiving = previous;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn published_appearance_persists_every_appearance_field() {
        for italic_comments in [false, true] {
            let appearance = crate::appearance::Appearance {
                density: crate::appearance::UiDensity::Spacious,
                ui_font_size_px: 15,
                editor_font_size_px: 17,
                markdown_preview_font_size_px: 19,
                italic_comments,
            };
            assert_eq!(
                appearance_ui_settings(
                    crate::appearance::Appearance {
                        density: crate::appearance::UiDensity::Compact,
                        ui_font_size_px: 12,
                        editor_font_size_px: 13,
                        markdown_preview_font_size_px: 14,
                        italic_comments: !italic_comments,
                    },
                    appearance
                ),
                session::UiSettings {
                    ui_density: Some("spacious".to_string()),
                    ui_font_size_px: Some(15),
                    editor_font_size_px: Some(17),
                    markdown_preview_font_size_px: Some(19),
                    italic_comments: Some(italic_comments),
                    ..session::UiSettings::default()
                }
            );
        }
    }

    #[test]
    fn changing_italic_comments_leaves_font_sizes_and_density_alone() {
        let old = crate::appearance::Appearance::default();
        let new = crate::appearance::Appearance {
            italic_comments: !old.italic_comments,
            ..old
        };
        assert_eq!(
            appearance_ui_settings(old, new),
            session::UiSettings {
                italic_comments: Some(new.italic_comments),
                ..Default::default()
            }
        );
        assert_eq!(
            appearance_ui_settings(new, new),
            session::UiSettings::default()
        );
    }

    struct Blank;

    impl gpui::Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div()
        }
    }

    fn measure(window: &Window, cx: &mut App) -> components::PanelHeaderMeasure {
        components::PanelHeader::new("header", cx)
            .tab("tab", "History", None, true, "History")
            .measure(
                AppTheme::gitcomet_dark(),
                ui_scale::UiScale::from_percent(100),
                window,
            )
    }

    /// A header is measured again only when its measure changes, as it does
    /// in a new UI font. Test glyphs measure alike in every font, so a stale
    /// width stands in for one measured in the old font.
    #[gpui::test]
    fn a_header_minimum_is_measured_again_only_when_its_measure_changes(
        cx: &mut gpui::TestAppContext,
    ) {
        let (_view, cx) = cx.add_window_view(|_, _| Blank);
        cx.update(|window, app| {
            let mut minimum = HeaderMinimum::default();
            assert!(minimum.update(Some(measure(window, app)), window));
            let measured = minimum.width;
            assert!(measured > px(0.0));
            minimum.width = px(1.0);
            assert!(!minimum.update(Some(measure(window, app)), window));
            assert_eq!(minimum.width, px(1.0), "the same measure keeps the width");

            let fonts = crate::font_preferences::current(app);
            crate::font_preferences::set_current(
                app,
                fonts.ui_font_family,
                fonts.editor_font_family,
                !fonts.use_font_ligatures,
            );
            assert!(minimum.update(Some(measure(window, app)), window));
            assert_eq!(minimum.width, measured);
            assert!(minimum.update(None, window), "a pane without a header");
            assert_eq!(minimum.width, px(0.0));
        });
    }
}
