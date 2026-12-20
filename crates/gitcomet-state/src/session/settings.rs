use super::*;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct UiSettings {
    pub window_width: Option<u32>,
    pub window_height: Option<u32>,
    pub sidebar_width: Option<u32>,
    pub details_width: Option<u32>,
    pub sidebar_collapsed: Option<bool>,
    pub repo_sidebar_collapsed_items: Option<BTreeMap<PathBuf, BTreeSet<String>>>,
    pub repo_sidebar_pinned_branches: Option<BTreeMap<PathBuf, BTreeSet<String>>>,
    pub theme_mode: Option<String>,
    pub ui_scale_percent: Option<u32>,
    pub image_sampling_mode: Option<String>,
    pub image_smooth_filter: Option<String>,
    pub image_compare_mode: Option<String>,
    pub image_transparency_grid: Option<bool>,
    pub window_controls_mode: Option<String>,
    pub windows_renderer: Option<String>,
    pub browser_open_target: Option<String>,
    pub ui_density: Option<String>,
    pub ui_font_size_px: Option<u32>,
    pub editor_font_size_px: Option<u32>,
    pub markdown_preview_font_size_px: Option<u32>,
    pub ui_font_family: Option<String>,
    pub editor_font_family: Option<String>,
    pub use_font_ligatures: Option<bool>,
    pub italic_comments: Option<bool>,
    pub date_time_format: Option<String>,
    pub timezone: Option<String>,
    pub show_timezone: Option<bool>,
    pub show_repo_tab_close_button: Option<bool>,
    pub group_worktree_tabs: Option<bool>,
    pub change_tracking_view: Option<String>,
    pub file_list_layout: Option<String>,
    pub file_list_sort: Option<String>,
    pub repo_picker_sort: Option<String>,
    /// Whole replacement set — the repository picker owns it and always writes
    /// every collapsed section it knows about.
    pub repo_picker_collapsed_sections: Option<BTreeSet<String>>,
    /// Whole replacement set of the sidebar sections hidden in every repository.
    pub sidebar_hidden_sections: Option<BTreeSet<String>>,
    /// Whole replacement order of the sidebar's built-in sections, by their
    /// keys; empty follows the default order.
    pub sidebar_section_order: Option<Vec<String>>,
    pub diff_scroll_sync: Option<String>,
    pub diff_content_mode: Option<String>,
    pub diff_stream: Option<bool>,
    pub diff_whitespace_mode: Option<String>,
    pub diff_case_mode: Option<String>,
    pub diff_engine: Option<String>,
    pub diff_view_mode: Option<String>,
    pub annotate_enabled: Option<bool>,
    pub diff_reveal_whitespace_chars: Option<bool>,
    pub diff_word_wrap: Option<bool>,
    pub diff_tab_size: Option<u8>,
    pub diff_show_line_numbers: Option<bool>,
    pub show_marker_map: Option<bool>,
    pub remote_markdown_image_policy: Option<String>,
    pub allowed_remote_protocols: Option<BTreeSet<String>>,
    pub check_for_updates_on_startup: Option<bool>,
    pub auto_save_file_edits: Option<bool>,
    pub open_next_file_after_last_change: Option<bool>,
    pub commit_message_auto_wrap: Option<bool>,
    pub commit_summary_warning: Option<usize>,
    pub commit_line_limit: Option<usize>,
    pub mergetool_auto_advance: Option<bool>,
    pub mergetool_collapse_unchanged: Option<bool>,
    pub mergetool_output_scroll_sync: Option<bool>,
    pub mergetool_show_line_numbers: Option<bool>,
    pub mergetool_view_three_way: Option<bool>,
    pub change_tracking_height: Option<u32>,
    pub untracked_height: Option<u32>,
    pub history_branch_names: Option<String>,
    pub history_show_graph: Option<bool>,
    pub history_show_graph_gradient: Option<bool>,
    pub history_show_author: Option<bool>,
    pub history_show_date: Option<bool>,
    pub history_show_sha: Option<bool>,
    pub terminal_external_mode: Option<String>,
    pub terminal_external_program: Option<String>,
    pub terminal_external_args: Option<Vec<String>>,
    pub terminal_action_bar_target: Option<String>,
    pub history_show_tags: Option<bool>,
    pub history_verify_commit_signatures: Option<bool>,
    pub history_relative_dates: Option<bool>,
    pub history_highlight_commit_chain: Option<bool>,
    pub file_browser_follow_selected_commit: Option<bool>,
    pub annex_hide_bookkeeping_refs: Option<bool>,
    pub annex_pull_push_on_adjusted: Option<bool>,
    pub annex_sync_content: Option<bool>,
    pub history_tag_fetch_mode: Option<GitLogTagFetchMode>,
    pub history_hidden_refs_enabled: Option<bool>,
    pub history_hidden_ref_presets: Option<BTreeMap<String, bool>>,
    pub history_hidden_ref_prefixes: Option<Vec<String>>,
    pub default_history_mode: Option<HistoryMode>,
    pub default_tag_type: Option<DefaultTagType>,
    pub git_activity_auto_open: Option<GitActivityAutoOpen>,
    pub fetch_prune_deleted_remote_branches: Option<bool>,
    pub pull_fetch_all_branches: Option<bool>,
    pub auto_fetch_enabled: Option<bool>,
    pub auto_fetch_interval_minutes: Option<AutoFetchInterval>,
    pub recommend_repo_maintenance: Option<bool>,
    pub follow_submodule_pointers: Option<bool>,
    pub git_executable_path: Option<Option<PathBuf>>,
    pub external_code_editor: Option<Option<ExternalCodeEditorSetting>>,
    pub external_diff_command: Option<Option<String>>,
    pub external_merge_command: Option<Option<String>>,
}

impl UiSession {
    /// Saved prefixes that no longer parse, or repeat, are dropped.
    pub fn hidden_ref_settings(&self) -> HiddenRefSettings {
        let mut settings = HiddenRefSettings::default();
        if let Some(enabled) = self.history_hidden_refs_enabled {
            settings.enabled = enabled;
        }
        settings.preset_overrides = self.history_hidden_ref_presets.clone().unwrap_or_default();
        for prefix in self.history_hidden_ref_prefixes.iter().flatten() {
            if let Ok(prefix) = HiddenRefPrefix::parse(prefix) {
                settings.add_custom_prefix(prefix);
            }
        }
        settings
    }
}

impl UiSettings {
    pub fn set_hidden_ref_settings(&mut self, settings: &HiddenRefSettings) {
        self.history_hidden_refs_enabled = Some(settings.enabled);
        self.history_hidden_ref_presets = Some(settings.preset_overrides.clone());
        self.history_hidden_ref_prefixes = Some(
            settings
                .custom_prefixes()
                .iter()
                .map(|prefix| prefix.as_str().to_owned())
                .collect(),
        );
    }
}

pub fn persist_ui_settings(settings: UiSettings) -> io::Result<()> {
    let Some(path) = default_session_file_path() else {
        return Ok(());
    };
    persist_ui_settings_to_path(settings, &path)
}

pub fn persist_font_fallback_families(families: Vec<String>) -> io::Result<()> {
    let Some(path) = default_session_file_path() else {
        return Ok(());
    };
    persist_font_fallback_families_to_path(families, &path)
}

pub(super) fn persist_font_fallback_families_to_path(
    families: Vec<String>,
    path: &Path,
) -> io::Result<()> {
    let families = (!families.is_empty()).then_some(families);
    update_session_file(path, |file| {
        if file.font_fallback_families == families {
            return SessionUpdate::Unchanged;
        }
        file.font_fallback_families = families;
        SessionUpdate::Write
    })
}

impl SessionUpdate {
    fn set<T: PartialEq>(&mut self, field: &mut T, value: T) {
        if *field != value {
            *field = value;
            *self = Self::Write;
        }
    }
}

/// Compare the stored representation, including explicit clears and values
/// normalized while applying the patch. An empty patch never encodes a file.
pub fn persist_ui_settings_to_path(settings: UiSettings, path: &Path) -> io::Result<()> {
    update_session_file(path, |file| apply_ui_settings(file, settings))
}

pub(super) fn apply_ui_settings(
    file: &mut UiSessionFile,
    mut settings: UiSettings,
) -> SessionUpdate {
    let mut outcome = SessionUpdate::Unchanged;
    apply_converted_ui_settings(file, &mut settings, &mut outcome);
    macro_rules! apply_setting {
        ($field:ident) => {
            if let Some(value) = settings.$field {
                outcome.set(&mut file.$field, Some(value));
            }
        };
    }

    apply_setting!(sidebar_width);
    apply_setting!(details_width);
    apply_setting!(sidebar_collapsed);
    apply_setting!(theme_mode);
    apply_setting!(ui_scale_percent);
    apply_setting!(image_sampling_mode);
    apply_setting!(image_smooth_filter);
    apply_setting!(image_compare_mode);
    apply_setting!(image_transparency_grid);
    apply_setting!(window_controls_mode);
    apply_setting!(windows_renderer);
    apply_setting!(browser_open_target);
    apply_setting!(ui_density);
    apply_setting!(ui_font_size_px);
    apply_setting!(editor_font_size_px);
    apply_setting!(markdown_preview_font_size_px);
    apply_setting!(ui_font_family);
    apply_setting!(editor_font_family);
    apply_setting!(use_font_ligatures);
    apply_setting!(italic_comments);
    apply_setting!(date_time_format);
    apply_setting!(timezone);
    apply_setting!(show_timezone);
    apply_setting!(show_repo_tab_close_button);
    apply_setting!(group_worktree_tabs);
    apply_setting!(change_tracking_view);
    apply_setting!(file_list_layout);
    apply_setting!(file_list_sort);
    apply_setting!(repo_picker_sort);
    // Owned by the repository picker (`repo_picker::persist_collapsed_sections`).
    apply_setting!(repo_picker_collapsed_sections);
    apply_setting!(sidebar_hidden_sections);
    apply_setting!(sidebar_section_order);
    apply_setting!(diff_scroll_sync);
    apply_setting!(diff_content_mode);
    apply_setting!(diff_stream);
    apply_setting!(diff_whitespace_mode);
    apply_setting!(diff_case_mode);
    apply_setting!(diff_engine);
    apply_setting!(diff_view_mode);
    apply_setting!(annotate_enabled);
    apply_setting!(diff_reveal_whitespace_chars);
    apply_setting!(mergetool_auto_advance);
    apply_setting!(mergetool_collapse_unchanged);
    apply_setting!(mergetool_output_scroll_sync);
    apply_setting!(mergetool_show_line_numbers);
    apply_setting!(mergetool_view_three_way);
    apply_setting!(diff_word_wrap);
    apply_setting!(diff_tab_size);
    apply_setting!(remote_markdown_image_policy);
    apply_setting!(allowed_remote_protocols);
    apply_setting!(check_for_updates_on_startup);
    apply_setting!(auto_save_file_edits);
    apply_setting!(open_next_file_after_last_change);
    apply_setting!(commit_message_auto_wrap);
    apply_setting!(commit_summary_warning);
    apply_setting!(commit_line_limit);
    apply_setting!(diff_show_line_numbers);
    apply_setting!(show_marker_map);
    apply_setting!(change_tracking_height);
    apply_setting!(untracked_height);
    apply_setting!(history_branch_names);
    apply_setting!(history_show_graph);
    apply_setting!(history_show_graph_gradient);
    apply_setting!(history_show_author);
    apply_setting!(history_show_date);
    apply_setting!(history_show_sha);
    apply_setting!(terminal_external_mode);
    apply_setting!(terminal_external_program);
    apply_setting!(terminal_action_bar_target);
    apply_setting!(history_show_tags);
    apply_setting!(history_verify_commit_signatures);
    apply_setting!(history_highlight_commit_chain);
    apply_setting!(file_browser_follow_selected_commit);
    apply_setting!(annex_hide_bookkeeping_refs);
    apply_setting!(annex_pull_push_on_adjusted);
    apply_setting!(annex_sync_content);
    apply_setting!(history_relative_dates);
    apply_setting!(history_tag_fetch_mode);
    apply_setting!(history_hidden_refs_enabled);
    apply_setting!(history_hidden_ref_presets);
    apply_setting!(history_hidden_ref_prefixes);
    apply_setting!(default_tag_type);
    apply_setting!(git_activity_auto_open);
    apply_setting!(fetch_prune_deleted_remote_branches);
    apply_setting!(pull_fetch_all_branches);
    apply_setting!(auto_fetch_enabled);
    apply_setting!(auto_fetch_interval_minutes);
    apply_setting!(recommend_repo_maintenance);
    apply_setting!(follow_submodule_pointers);

    outcome
}

/// The settings stored in another shape than the patch carries them.
fn apply_converted_ui_settings(
    file: &mut UiSessionFile,
    settings: &mut UiSettings,
    outcome: &mut SessionUpdate,
) {
    if settings.window_width.is_some() && settings.window_height.is_some() {
        outcome.set(&mut file.window_width, settings.window_width);
        outcome.set(&mut file.window_height, settings.window_height);
    }
    if let Some(items) = settings.repo_sidebar_collapsed_items.take() {
        let items = path_keyed_string_sets_to_storage(items);
        outcome.set(
            &mut file.repo_sidebar_collapsed_items,
            (!items.is_empty()).then_some(items),
        );
    }
    if let Some(items) = settings.repo_sidebar_pinned_branches.take() {
        let items = path_keyed_string_sets_to_storage(items);
        outcome.set(
            &mut file.repo_sidebar_pinned_branches,
            (!items.is_empty()).then_some(items),
        );
    }
    if let Some(value) = settings.terminal_external_args.take() {
        let values = value
            .into_iter()
            .map(|arg| arg.trim().to_string())
            .filter(|arg| !arg.is_empty())
            .collect::<Vec<_>>();
        outcome.set(&mut file.terminal_external_args, Some(values));
    }
    if let Some(enabled) = settings.history_verify_commit_signatures {
        outcome.set(
            &mut file.history_verify_commit_signatures_opt_in,
            Some(enabled),
        );
    }
    if let Some(value) = settings.default_history_mode.take() {
        outcome.set(&mut file.default_history_mode, Some(value.into()));
    }
    if let Some(path) = settings.git_executable_path.take() {
        outcome.set(
            &mut file.git_executable_path,
            path.map(|path| path_storage_key(&path)),
        );
    }
    if let Some(editor) = settings.external_code_editor.take() {
        outcome.set(
            &mut file.external_code_editor,
            editor.map(external_code_editor_to_file),
        );
    }
    if let Some(command) = settings.external_diff_command.take() {
        outcome.set(&mut file.external_diff_command, command);
    }
    if let Some(command) = settings.external_merge_command.take() {
        outcome.set(&mut file.external_merge_command, command);
    }
}

/// The focused mergetool's window size, kept apart from the legacy
/// `window_width`/`window_height` that normal windows and workspaces rewrite.
pub fn persist_mergetool_window_size(width: u32, height: u32) -> io::Result<()> {
    let Some(path) = default_session_file_path() else {
        return Ok(());
    };
    persist_mergetool_window_size_to_path(width, height, &path)
}

pub fn persist_mergetool_window_size_to_path(
    width: u32,
    height: u32,
    path: &Path,
) -> io::Result<()> {
    update_session_file(path, |file| {
        file.mergetool_window_width = Some(width);
        file.mergetool_window_height = Some(height);
        SessionUpdate::Write
    })
}
