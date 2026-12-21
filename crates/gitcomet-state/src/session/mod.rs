use crate::model::{
    AppState, AutoFetchInterval, DefaultTagType, GitActivityAutoOpen, GitLogTagFetchMode,
    HiddenRefPrefix, HiddenRefSettings, RepoId,
};
use gitcomet_core::domain::{HistoryFocus, HistoryFocusSet, HistoryMode, LogScope};
use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::{fs, io};

/// Declares a settings struct: the fields written in the invocation, then the
/// ones a saved session and a settings update hold in the same form. A setting
/// stored as `Option<T>` in both is added here once.
macro_rules! settings_struct {
    (
        $(#[$meta:meta])*
        pub struct $name:ident {
            $($(#[$field_meta:meta])* pub $field:ident: $ty:ty,)*
        }
    ) => {
        $(#[$meta])*
        pub struct $name {
            $($(#[$field_meta])* pub $field: $ty,)*
            pub repo_picker_sort: Option<String>,
            pub sidebar_worktree_sort: Option<String>,
            pub window_width: Option<u32>,
            pub window_height: Option<u32>,
            pub sidebar_width: Option<u32>,
            pub details_width: Option<u32>,
            pub sidebar_collapsed: Option<bool>,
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
            pub diff_scroll_sync: Option<String>,
            pub diff_content_mode: Option<String>,
            /// Whether the diff shows every file of its list as one stream.
            pub diff_stream: Option<bool>,
            pub diff_whitespace_mode: Option<String>,
            pub diff_case_mode: Option<String>,
            pub diff_engine: Option<String>,
            pub diff_view_mode: Option<String>,
            pub annotate_enabled: Option<bool>,
            pub diff_reveal_whitespace_chars: Option<bool>,
            pub diff_word_wrap: Option<bool>,
            /// Columns a tab advances to in the text views.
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
        }
    };
}

settings_struct! {
    #[derive(Clone, Debug, Default, Eq, PartialEq)]
    pub struct UiSession {
        pub workspaces: Vec<Workspace>,
        pub open_repos: Vec<PathBuf>,
        pub active_repo: Option<PathBuf>,
        pub recent_repos: Vec<PathBuf>,
        pub recent_documents: Vec<PathBuf>,
        /// Repositories the user pinned in the repository picker, in the order they
        /// were pinned. Independent of `recent_repos`, so a pin outlives the
        /// recents cap.
        pub pinned_repos: Vec<PathBuf>,
        pub has_custom_repository_names: bool,
        /// Storage keys of the repository picker sections the user folded away.
        /// Every section defaults to expanded, so this only ever holds deviations.
        pub repo_picker_collapsed_sections: BTreeSet<String>,
        /// Keys of the sidebar sections hidden in every repository. A section is
        /// shown unless its key is here, so one added later starts visible.
        pub sidebar_hidden_sections: BTreeSet<String>,
        pub sidebar_section_order: Vec<String>,
        pub repo_sidebar_collapsed_items: BTreeMap<PathBuf, BTreeSet<String>>,
        pub repo_sidebar_pinned_branches: BTreeMap<PathBuf, BTreeSet<String>>,
        /// The focused mergetool's own size; normal windows use workspace frames.
        pub mergetool_window_width: Option<u32>,
        pub mergetool_window_height: Option<u32>,
        /// The restored workspace's diff placement and split height.
        pub diff_placement: Option<String>,
        pub history_split_height: Option<u32>,
        pub side_panels: SidePanelLayouts,
        pub external_diff_window: Option<PortableWindowPlacement>,
        pub font_fallback_families: Vec<String>,
        pub git_executable_path: Option<PathBuf>,
        pub external_code_editor: Option<ExternalCodeEditorSetting>,
        pub external_diff_command: Option<String>,
        pub external_merge_command: Option<String>,
        /// The Linux Git chosen for a repository inside a WSL distribution, by
        /// the repository's share path.
        pub wsl_git_programs: BTreeMap<String, String>,
        pub wsl_agent_distros: BTreeSet<String>,
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExternalCodeEditorSetting {
    Detected {
        id: String,
        path: PathBuf,
    },
    Custom {
        executable: PathBuf,
        arguments: Option<String>,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct UiSessionFileV1 {
    version: u32,
    open_repos: Vec<String>,
    active_repo: Option<String>,
}

/// An unknown or malformed value falls back to its default.
fn lenient<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

fn lenient_map<'de, D, T>(deserializer: D) -> Result<BTreeMap<String, T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let serde_json::Value::Object(entries) = serde_json::Value::deserialize(deserializer)? else {
        return Ok(BTreeMap::new());
    };
    Ok(entries
        .into_iter()
        .filter_map(|(key, value)| serde_json::from_value(value).ok().map(|item| (key, item)))
        .collect())
}

/// Every field but `version` loads leniently: a value this build cannot
/// parse (a newer setting's variant, say) resets only that value, never the
/// session.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(crate) struct UiSessionFile {
    version: u32,
    // V4 (branch-only) stored workspaces under their old "window groups" name.
    #[serde(
        alias = "window_groups",
        default,
        deserialize_with = "lenient_workspaces"
    )]
    workspaces: Option<Vec<WorkspaceFile>>,
    #[serde(default, deserialize_with = "lenient")]
    open_repos: Vec<String>,
    #[serde(default, deserialize_with = "lenient")]
    active_repo: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    recent_repos: Option<Vec<String>>,
    #[serde(default, deserialize_with = "lenient")]
    recent_documents: Option<Vec<String>>,
    #[serde(default, deserialize_with = "lenient")]
    pinned_repos: Option<Vec<String>>,
    #[serde(default, deserialize_with = "lenient")]
    repo_picker_sort: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    repo_picker_collapsed_sections: Option<BTreeSet<String>>,
    #[serde(default, deserialize_with = "lenient")]
    sidebar_hidden_sections: Option<BTreeSet<String>>,
    #[serde(default, deserialize_with = "lenient")]
    sidebar_section_order: Option<Vec<String>>,
    #[serde(default, deserialize_with = "lenient")]
    sidebar_worktree_sort: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    repo_sidebar_collapsed_items: Option<BTreeMap<String, BTreeSet<String>>>,
    #[serde(default, deserialize_with = "lenient")]
    repo_sidebar_pinned_branches: Option<BTreeMap<String, BTreeSet<String>>>,
    #[serde(default, deserialize_with = "lenient")]
    window_width: Option<u32>,
    #[serde(default, deserialize_with = "lenient")]
    window_height: Option<u32>,
    #[serde(default, deserialize_with = "lenient")]
    mergetool_window_width: Option<u32>,
    #[serde(default, deserialize_with = "lenient")]
    mergetool_window_height: Option<u32>,
    #[serde(default, deserialize_with = "lenient")]
    sidebar_width: Option<u32>,
    #[serde(default, deserialize_with = "lenient")]
    details_width: Option<u32>,
    #[serde(default, deserialize_with = "lenient")]
    sidebar_collapsed: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    theme_mode: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    ui_scale_percent: Option<u32>,
    #[serde(default, deserialize_with = "lenient")]
    image_sampling_mode: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    image_smooth_filter: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    image_compare_mode: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    image_transparency_grid: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    window_controls_mode: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    windows_renderer: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    browser_open_target: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    ui_density: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    ui_font_size_px: Option<u32>,
    #[serde(default, deserialize_with = "lenient")]
    editor_font_size_px: Option<u32>,
    #[serde(default, deserialize_with = "lenient")]
    markdown_preview_font_size_px: Option<u32>,
    #[serde(default, deserialize_with = "lenient")]
    ui_font_family: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    editor_font_family: Option<String>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    font_fallback_families: Option<Vec<String>>,
    #[serde(default, deserialize_with = "lenient")]
    use_font_ligatures: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    italic_comments: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    date_time_format: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    timezone: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    show_timezone: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    show_repo_tab_close_button: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    group_worktree_tabs: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    change_tracking_view: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    file_list_layout: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    file_list_sort: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    diff_scroll_sync: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    diff_content_mode: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    diff_stream: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    diff_whitespace_mode: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    diff_case_mode: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    diff_engine: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    diff_view_mode: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    annotate_enabled: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    diff_reveal_whitespace_chars: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    diff_word_wrap: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    diff_tab_size: Option<u8>,
    #[serde(default, deserialize_with = "lenient")]
    diff_show_line_numbers: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    show_marker_map: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    remote_markdown_image_policy: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    allowed_remote_protocols: Option<BTreeSet<String>>,
    #[serde(default, deserialize_with = "lenient")]
    check_for_updates_on_startup: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    auto_save_file_edits: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    open_next_file_after_last_change: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    commit_message_auto_wrap: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    commit_summary_warning: Option<usize>,
    #[serde(default, deserialize_with = "lenient")]
    commit_line_limit: Option<usize>,
    #[serde(default, deserialize_with = "lenient")]
    mergetool_auto_advance: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    mergetool_collapse_unchanged: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    mergetool_output_scroll_sync: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    mergetool_show_line_numbers: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    mergetool_view_three_way: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    change_tracking_height: Option<u32>,
    #[serde(default, deserialize_with = "lenient")]
    untracked_height: Option<u32>,
    #[serde(default, deserialize_with = "lenient")]
    history_branch_names: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    history_show_graph: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    history_show_graph_gradient: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    history_show_author: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    history_show_date: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    history_show_sha: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    terminal_external_mode: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    terminal_external_program: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    terminal_external_args: Option<Vec<String>>,
    #[serde(default, deserialize_with = "lenient")]
    terminal_action_bar_target: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    history_show_tags: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    history_verify_commit_signatures: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    history_verify_commit_signatures_opt_in: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    history_relative_dates: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    history_highlight_commit_chain: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    file_browser_follow_selected_commit: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    annex_hide_bookkeeping_refs: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    annex_pull_push_on_adjusted: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    annex_sync_content: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    history_tag_fetch_mode: Option<GitLogTagFetchMode>,
    #[serde(default, deserialize_with = "lenient")]
    history_hidden_refs_enabled: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    history_hidden_ref_presets: Option<BTreeMap<String, bool>>,
    #[serde(default, deserialize_with = "lenient")]
    history_hidden_ref_prefixes: Option<Vec<String>>,
    #[serde(default, deserialize_with = "lenient")]
    default_history_mode: Option<HistoryModeSetting>,
    #[serde(default, deserialize_with = "lenient")]
    default_tag_type: Option<DefaultTagType>,
    #[serde(default, deserialize_with = "lenient")]
    git_activity_auto_open: Option<GitActivityAutoOpen>,
    #[serde(default, deserialize_with = "lenient")]
    fetch_prune_deleted_remote_branches: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    pull_fetch_all_branches: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    auto_fetch_enabled: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    auto_fetch_interval_minutes: Option<AutoFetchInterval>,
    #[serde(default, deserialize_with = "lenient")]
    recommend_repo_maintenance: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    follow_submodule_pointers: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    git_executable_path: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    external_code_editor: Option<ExternalCodeEditorSettingFile>,
    #[serde(default, deserialize_with = "lenient")]
    external_diff_command: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    external_merge_command: Option<String>,
    #[serde(
        default,
        deserialize_with = "lenient_map",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    wsl_git_programs: BTreeMap<String, String>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "BTreeSet::is_empty"
    )]
    wsl_agent_distros: BTreeSet<String>,
    #[serde(default, deserialize_with = "lenient_map")]
    repository_preferences: BTreeMap<String, crate::model::SharedRepositoryPreferences>,
    #[serde(default, deserialize_with = "lenient")]
    repo_history_modes: Option<BTreeMap<String, HistoryModeSetting>>,
    #[serde(default, deserialize_with = "lenient")]
    repo_history_scopes: Option<BTreeMap<String, HistoryScopeSetting>>,
    #[serde(default, deserialize_with = "lenient")]
    repo_history_author_filters: Option<BTreeMap<String, Option<String>>>,
    // Focus was called "solo" while it was in development; the alias keeps
    // sessions written by those builds readable.
    #[serde(
        default,
        alias = "repo_history_solos",
        deserialize_with = "history_mode::deserialize_repo_history_focus"
    )]
    repo_history_focus: Option<BTreeMap<String, Vec<HistoryFocusSetting>>>,
    #[serde(skip_serializing, default, deserialize_with = "lenient")]
    repo_fetch_prune_deleted_remote_tracking_branches: Option<BTreeMap<String, bool>>,
    #[serde(default, deserialize_with = "lenient")]
    survey_prompt: Option<SurveyPromptSession>,
    #[serde(default, deserialize_with = "lenient_repo_maintenance")]
    repo_maintenance: Option<BTreeMap<String, RepoMaintenanceSession>>,
    /// Extension namespaces, kept verbatim: any JSON loads, so a malformed
    /// namespace never makes the rest of the session unreadable.
    #[serde(default, skip_serializing_if = "ExtensionNamespaces::is_absent")]
    extensions: ExtensionNamespaces,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ExternalCodeEditorSettingFile {
    Detected {
        id: String,
        path: String,
    },
    Custom {
        executable: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        arguments: Option<String>,
    },
}

const SESSION_FILE_VERSION_V1: u32 = 1;
const SESSION_FILE_VERSION_V2: u32 = 2;
const SESSION_FILE_VERSION_V3: u32 = 3;
const SESSION_FILE_VERSION_V4: u32 = 4;
const SESSION_FILE_VERSION_V5: u32 = 5;
const SESSION_FILE_VERSION_V6: u32 = 6;
const CURRENT_SESSION_FILE_VERSION: u32 = SESSION_FILE_VERSION_V6;
const LEGACY_WORKSPACE_ID: WorkspaceId =
    WorkspaceId::from_u128(0x4749_5443_4f4d_4554_0000_0000_0000_0001);
const MAX_RECENT_REPOS: usize = 150;
const DEFAULT_UI_SCALE_PERCENT: u32 = 100;
const MIN_UI_SCALE_PERCENT: u32 = 80;
const MAX_UI_SCALE_PERCENT: u32 = 200;
#[cfg(unix)]
const SESSION_PATH_BYTES_PREFIX: &str = "gitcomet-path-bytes:";
#[cfg(windows)]
const SESSION_PATH_WIDE_PREFIX: &str = "gitcomet-path-utf16le:";

pub fn load() -> UiSession {
    let Some(path) = default_session_file_path() else {
        return UiSession::default();
    };

    load_with_settings(&path, std::iter::empty())
}

/// The session file's size and modification time.
pub type SessionFileStamp = (u64, std::time::SystemTime);

/// The session, unless the file's stamp still equals `stamp`, which is then
/// updated. A `stat` instead of a parse for callers polling for external
/// writes (the macOS recent-repositories menu).
pub fn load_if_changed(stamp: &mut Option<SessionFileStamp>) -> Option<UiSession> {
    load_from_path_if_changed(&default_session_file_path()?, stamp)
}

fn load_from_path_if_changed(
    path: &Path,
    stamp: &mut Option<SessionFileStamp>,
) -> Option<UiSession> {
    let current = fs::metadata(path)
        .ok()
        .and_then(|metadata| Some((metadata.len(), metadata.modified().ok()?)));
    if current == *stamp {
        return None;
    }
    *stamp = current;
    Some(load_from_path(path))
}

impl UiSessionFile {
    fn has_custom_repository_names(&self) -> bool {
        self.repository_preferences
            .values()
            .any(|prefs| prefs.custom_name.is_some())
    }

    fn take_workspaces(&mut self) -> Vec<Workspace> {
        let stored = self
            .workspaces
            .take()
            .or_else(|| legacy_workspace_from_projection(self).map(|workspace| vec![workspace]));
        parse_workspaces(stored.unwrap_or_default())
    }

    fn mergetool_window_size(&self) -> Option<(u32, u32)> {
        // Until the mergetool saves its own size it keeps the shared legacy one.
        self.mergetool_window_width
            .zip(self.mergetool_window_height)
            .or(self.window_width.zip(self.window_height))
    }
}

pub fn load_from_path(path: &Path) -> UiSession {
    load_file(path)
        .map(ui_session_from_file)
        .unwrap_or_default()
}

pub(crate) fn load_with_settings(
    path: &Path,
    pending: impl Iterator<Item = UiSettings>,
) -> UiSession {
    let removals = repos::pending_recent_removals(path);
    let mut file = load_file(path);
    for patch in pending {
        settings::apply_ui_settings(file.get_or_insert_with(UiSessionFile::default), patch);
    }
    let mut session = file.map(ui_session_from_file).unwrap_or_default();
    if !removals.is_empty() {
        session.recent_repos.retain(|path| !removals.contains(path));
    }
    session
}

fn restored_repositories(
    file: &mut UiSessionFile,
    workspaces: &[Workspace],
    restored_workspace: Option<&Workspace>,
) -> (Vec<PathBuf>, Option<PathBuf>) {
    if let Some(workspace) = restored_workspace {
        (
            workspace.repositories.clone(),
            workspace.active_repository.clone(),
        )
    } else if workspaces.is_empty() {
        parse_repos(
            std::mem::take(&mut file.open_repos),
            file.active_repo.take(),
        )
    } else {
        (Vec::new(), None)
    }
}

fn ui_session_from_file(mut file: UiSessionFile) -> UiSession {
    let has_custom_repository_names = file.has_custom_repository_names();
    let mergetool_window_size = file.mergetool_window_size();
    let workspaces = file.take_workspaces();
    let restored_workspace = latest_restorable_workspace_preferring_repositories(&workspaces);
    let (open_repos, active_repo) =
        restored_repositories(&mut file, &workspaces, restored_workspace);
    let saved_layout = restored_workspace.map(|workspace| &workspace.layout);
    let sidebar_collapsed = saved_layout
        .map(|layout| layout.sidebar_collapsed)
        .or(file.sidebar_collapsed);
    let layout = saved_layout.cloned().unwrap_or_default();
    let restored_frame = restored_workspace.and_then(|workspace| workspace.placement.normal_frame);
    let sidebar_items = |sets: Option<_>| parse_path_keyed_string_sets(sets.unwrap_or_default());
    UiSession {
        workspaces,
        open_repos,
        active_repo,
        recent_repos: parse_path_list(file.recent_repos.unwrap_or_default()),
        recent_documents: parse_recent_documents(file.recent_documents.unwrap_or_default()),
        pinned_repos: parse_path_list(file.pinned_repos.unwrap_or_default()),
        has_custom_repository_names,
        repo_picker_sort: file.repo_picker_sort,
        repo_picker_collapsed_sections: file.repo_picker_collapsed_sections.unwrap_or_default(),
        sidebar_hidden_sections: file.sidebar_hidden_sections.unwrap_or_default(),
        sidebar_section_order: file.sidebar_section_order.unwrap_or_default(),
        sidebar_worktree_sort: file.sidebar_worktree_sort,
        repo_sidebar_collapsed_items: sidebar_items(file.repo_sidebar_collapsed_items),
        repo_sidebar_pinned_branches: sidebar_items(file.repo_sidebar_pinned_branches),
        window_width: restored_frame
            .map(|frame| frame.width)
            .or(file.window_width),
        window_height: restored_frame
            .map(|frame| frame.height)
            .or(file.window_height),
        mergetool_window_width: mergetool_window_size.map(|(width, _)| width),
        mergetool_window_height: mergetool_window_size.map(|(_, height)| height),
        sidebar_width: layout.sidebar_width.or(file.sidebar_width),
        details_width: layout.details_width.or(file.details_width),
        sidebar_collapsed,
        diff_placement: layout.diff_placement,
        history_split_height: layout.history_split_height,
        side_panels: layout.side_panels,
        external_diff_window: layout.external_diff_window,
        theme_mode: file.theme_mode,
        ui_scale_percent: file.ui_scale_percent,
        image_sampling_mode: file.image_sampling_mode,
        image_smooth_filter: file.image_smooth_filter,
        image_compare_mode: file.image_compare_mode,
        image_transparency_grid: file.image_transparency_grid,
        window_controls_mode: file.window_controls_mode,
        windows_renderer: file.windows_renderer,
        browser_open_target: file.browser_open_target,
        ui_density: file.ui_density,
        ui_font_size_px: file.ui_font_size_px,
        editor_font_size_px: file.editor_font_size_px,
        markdown_preview_font_size_px: file.markdown_preview_font_size_px,
        ui_font_family: file.ui_font_family,
        editor_font_family: file.editor_font_family,
        font_fallback_families: file.font_fallback_families.unwrap_or_default(),
        use_font_ligatures: file.use_font_ligatures,
        italic_comments: file.italic_comments,
        date_time_format: file.date_time_format,
        timezone: file.timezone,
        show_timezone: file.show_timezone,
        show_repo_tab_close_button: file.show_repo_tab_close_button,
        group_worktree_tabs: file.group_worktree_tabs,
        change_tracking_view: file.change_tracking_view,
        file_list_layout: file.file_list_layout,
        file_list_sort: file.file_list_sort,
        diff_scroll_sync: file.diff_scroll_sync,
        diff_content_mode: file.diff_content_mode,
        diff_stream: file.diff_stream,
        diff_whitespace_mode: file.diff_whitespace_mode,
        diff_case_mode: file.diff_case_mode,
        diff_engine: file.diff_engine,
        diff_view_mode: file.diff_view_mode,
        annotate_enabled: file.annotate_enabled,
        diff_reveal_whitespace_chars: file.diff_reveal_whitespace_chars,
        diff_word_wrap: file.diff_word_wrap,
        diff_tab_size: file.diff_tab_size,
        diff_show_line_numbers: file.diff_show_line_numbers,
        show_marker_map: file.show_marker_map,
        remote_markdown_image_policy: file.remote_markdown_image_policy,
        allowed_remote_protocols: file.allowed_remote_protocols,
        check_for_updates_on_startup: file.check_for_updates_on_startup,
        auto_save_file_edits: file.auto_save_file_edits,
        open_next_file_after_last_change: file.open_next_file_after_last_change,
        commit_message_auto_wrap: file.commit_message_auto_wrap,
        commit_summary_warning: file.commit_summary_warning,
        commit_line_limit: file.commit_line_limit,
        mergetool_auto_advance: file.mergetool_auto_advance,
        mergetool_collapse_unchanged: file.mergetool_collapse_unchanged,
        mergetool_output_scroll_sync: file.mergetool_output_scroll_sync,
        mergetool_show_line_numbers: file.mergetool_show_line_numbers,
        mergetool_view_three_way: file.mergetool_view_three_way,
        change_tracking_height: layout
            .change_tracking_height
            .or(file.change_tracking_height),
        untracked_height: layout.untracked_height.or(file.untracked_height),
        history_branch_names: file.history_branch_names,
        history_show_graph: file.history_show_graph,
        history_show_graph_gradient: file.history_show_graph_gradient,
        history_show_author: file.history_show_author,
        history_show_date: file.history_show_date,
        history_show_sha: file.history_show_sha,
        terminal_external_mode: file.terminal_external_mode,
        terminal_external_program: file.terminal_external_program,
        terminal_external_args: file.terminal_external_args,
        terminal_action_bar_target: file.terminal_action_bar_target,
        history_show_tags: file.history_show_tags,
        history_verify_commit_signatures: file.history_verify_commit_signatures,
        history_relative_dates: file.history_relative_dates,
        history_highlight_commit_chain: file.history_highlight_commit_chain,
        file_browser_follow_selected_commit: file.file_browser_follow_selected_commit,
        annex_hide_bookkeeping_refs: file.annex_hide_bookkeeping_refs,
        annex_pull_push_on_adjusted: file.annex_pull_push_on_adjusted,
        annex_sync_content: file.annex_sync_content,
        history_tag_fetch_mode: file.history_tag_fetch_mode,
        history_hidden_refs_enabled: file.history_hidden_refs_enabled,
        history_hidden_ref_presets: file.history_hidden_ref_presets,
        history_hidden_ref_prefixes: file.history_hidden_ref_prefixes,
        default_history_mode: file.default_history_mode.map(Into::into),
        default_tag_type: file.default_tag_type,
        git_activity_auto_open: file.git_activity_auto_open,
        fetch_prune_deleted_remote_branches: file.fetch_prune_deleted_remote_branches,
        pull_fetch_all_branches: file.pull_fetch_all_branches,
        auto_fetch_enabled: file.auto_fetch_enabled,
        auto_fetch_interval_minutes: file.auto_fetch_interval_minutes,
        recommend_repo_maintenance: file.recommend_repo_maintenance,
        follow_submodule_pointers: file.follow_submodule_pointers,
        git_executable_path: file
            .git_executable_path
            .map(|key| path_from_storage_key(&key)),
        external_code_editor: external_code_editor_from_file(file.external_code_editor),
        external_diff_command: file.external_diff_command,
        external_merge_command: file.external_merge_command,
        wsl_git_programs: file.wsl_git_programs,
        wsl_agent_distros: file.wsl_agent_distros,
    }
}

fn latest_restorable_workspace_preferring_repositories(
    workspaces: &[Workspace],
) -> Option<&Workspace> {
    workspaces
        .iter()
        .filter(|workspace| workspace.restore_on_launch)
        .max_by_key(|workspace| {
            (
                !workspace.repositories.is_empty(),
                workspace.last_activation_order,
            )
        })
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct RepoSessionPreferences {
    pub(crate) default_history_mode: Option<HistoryMode>,
    pub(crate) repo_history_modes: BTreeMap<String, HistoryMode>,
    pub(crate) repo_history_scopes: BTreeMap<String, LogScope>,
    pub(crate) repo_history_author_filters: BTreeMap<String, Option<String>>,
    pub(crate) repo_history_focus: BTreeMap<String, HistoryFocusSet>,
}

static SESSION_FILE_PERSIST_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn session_file_persist_lock() -> &'static Mutex<()> {
    SESSION_FILE_PERSIST_LOCK.get_or_init(|| Mutex::new(()))
}

fn with_session_file_persist_lock<T>(persist: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    let _guard = session_file_persist_lock()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    persist()
}

/// What a session update decided.
pub(crate) enum SessionUpdate {
    Write,
    Unchanged,
}

/// The session file's one read-modify-write transaction: under the persist
/// lock, load the current file (or an empty one), let `update` change it, stamp
/// the current version, and write it back unless `update` left it unchanged.
///
/// Every writer goes through here, so each one starts from what is on disk
/// now: fields it does not touch, such as extension namespaces, survive every
/// other writer's update, however their calls interleave.
pub(crate) fn update_session_file(
    path: &Path,
    update: impl FnOnce(&mut UiSessionFile) -> SessionUpdate,
) -> io::Result<()> {
    with_session_file_persist_lock(|| {
        let stored = load_stored(path)?;
        let backup = replaced_session_backup_suffix(&stored);
        let (mut file, previous) = match stored {
            StoredSession::Absent => (UiSessionFile::default(), Vec::new()),
            StoredSession::Read { file, bytes, .. } => (*file, bytes),
            StoredSession::Unreadable { bytes, .. } => (UiSessionFile::default(), bytes),
        };
        match update(&mut file) {
            SessionUpdate::Unchanged => Ok(()),
            SessionUpdate::Write => {
                if let Some(suffix) = backup {
                    back_up_replaced_session(path, &suffix, &previous)?;
                }
                file.version = CURRENT_SESSION_FILE_VERSION;
                persist_to_path(path, &file)
            }
        }
    })
}

/// What is at the session path before a write.
enum StoredSession {
    Absent,
    Read {
        version: u32,
        file: Box<UiSessionFile>,
        bytes: Vec<u8>,
    },
    /// Present but not loadable here: not JSON, or a newer version.
    Unreadable {
        version: Option<u32>,
        bytes: Vec<u8>,
    },
}

/// A file that exists but cannot be read is an error, not an absent file:
/// a write would replace it with nothing to carry over or back up.
fn load_stored(path: &Path) -> io::Result<StoredSession> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(StoredSession::Absent),
        Err(error) => return Err(error),
    };
    let value = serde_json::from_slice::<serde_json::Value>(&bytes).ok();
    let version = value.as_ref().map(session_value_version);
    Ok(match value.and_then(parse_session_value) {
        Some((version, file)) => StoredSession::Read {
            version,
            file: Box::new(file),
            bytes,
        },
        None => StoredSession::Unreadable { version, bytes },
    })
}

fn load_file(path: &Path) -> Option<UiSessionFile> {
    match load_stored(path) {
        Ok(StoredSession::Read { file, .. }) => Some(*file),
        Ok(StoredSession::Absent | StoredSession::Unreadable { .. }) | Err(_) => None,
    }
}

/// The backup a write keeps of the file it replaces without carrying it
/// over: an older format (so a downgrade can recover it), a newer build's
/// file, or one this build cannot read at all.
fn replaced_session_backup_suffix(stored: &StoredSession) -> Option<String> {
    match stored {
        StoredSession::Absent => None,
        StoredSession::Read { version, .. } => {
            (*version < CURRENT_SESSION_FILE_VERSION).then(|| format!(".v{version}.bak"))
        }
        StoredSession::Unreadable {
            version: Some(version),
            ..
        } if *version > CURRENT_SESSION_FILE_VERSION => Some(format!(".v{version}.bak")),
        StoredSession::Unreadable { .. } => Some(".unreadable.bak".to_string()),
    }
}

/// Keeps the first copy only: later writes of the same kind do not replace it.
fn back_up_replaced_session(path: &Path, suffix: &str, previous: &[u8]) -> io::Result<()> {
    let mut backup_name = path.as_os_str().to_os_string();
    backup_name.push(suffix);
    let backup_path = PathBuf::from(backup_name);
    if backup_path.exists() {
        return Ok(());
    }
    gitcomet_core::fs_utils::write_private_file(&backup_path, previous)?;
    eprintln!(
        "Kept the previous session file this version cannot carry over at {}",
        backup_path.display()
    );
    Ok(())
}

/// The on-disk version and the migrated file, or `None` when this build
/// cannot read it: an unknown (newer) version or a shape that fails to parse.
fn parse_session_value(value: serde_json::Value) -> Option<(u32, UiSessionFile)> {
    let version = session_value_version(&value);
    let mut file = match version {
        SESSION_FILE_VERSION_V1 => {
            let file: UiSessionFileV1 = serde_json::from_value(value).ok()?;
            Some(UiSessionFile {
                version: CURRENT_SESSION_FILE_VERSION,
                open_repos: file.open_repos,
                active_repo: file.active_repo,
                ..UiSessionFile::default()
            })
        }
        SESSION_FILE_VERSION_V2 => {
            let file = serde_json::from_value::<UiSessionFile>(value).ok()?;
            Some(migrate_v2_file(file))
        }
        SESSION_FILE_VERSION_V3
        | SESSION_FILE_VERSION_V4
        | SESSION_FILE_VERSION_V5
        | SESSION_FILE_VERSION_V6 => serde_json::from_value::<UiSessionFile>(value).ok(),
        _ => None,
    }?;
    file = migrate_legacy_repo_fetch_prune_setting(file);
    if version < SESSION_FILE_VERSION_V5 {
        file = migrate_pre_v5_default_density(file);
    }
    let enabled = file
        .history_verify_commit_signatures_opt_in
        .unwrap_or(false);
    file.history_verify_commit_signatures = Some(enabled);
    file.history_verify_commit_signatures_opt_in = Some(enabled);
    Some((version, file))
}

/// A version-1 file has no `version` field.
fn session_value_version(value: &serde_json::Value) -> u32 {
    value
        .get("version")
        .and_then(|v| v.as_u64())
        .unwrap_or(SESSION_FILE_VERSION_V1 as u64) as u32
}

#[cfg(test)]
thread_local! {
    static SESSION_ENCODED_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SESSION_WRITES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn session_writes_on_this_thread() -> usize {
    SESSION_WRITES.get()
}

fn persist_to_path(path: &Path, session: &impl Serialize) -> io::Result<()> {
    let contents = serde_json::to_vec(session).expect("serializing session file should succeed");
    #[cfg(test)]
    SESSION_ENCODED_BYTES.set(SESSION_ENCODED_BYTES.get() + contents.len());
    // Records every open repository path; keep it owner-only.
    gitcomet_core::fs_utils::write_private_file(path, &contents)?;
    #[cfg(test)]
    SESSION_WRITES.set(SESSION_WRITES.get() + 1);
    Ok(())
}

pub use extensions::{
    ExtensionNamespaceError, ExtensionNamespaces, MAX_EXTENSION_NAMESPACE_BYTES,
    check_extension_namespace_size, extension_namespace, extension_namespace_from_path,
    persist_extension_namespace, persist_extension_namespace_to_path,
};
use history_mode::{HistoryFocusSetting, HistoryModeSetting, HistoryScopeSetting};
use maintenance::{RepoMaintenanceSession, lenient_repo_maintenance};
use parse::*;
use survey::{SurveyPromptSession, current_unix_seconds};
use workspaces::*;

mod documents;
mod extensions;
mod history_mode;
mod locations;
mod maintenance;
mod parse;
mod paths;
mod repo_update;
mod repos;
mod settings;
mod survey;
#[cfg(test)]
mod test_support;
mod workspaces;

pub use documents::*;
pub use history_mode::*;
pub(crate) use locations::default_session_file_path;
pub use locations::{browser_instance_file_path, journal_storage_dir, user_themes_dir};
pub use maintenance::{
    MAINTENANCE_CHECK_INTERVAL_SECONDS, MAINTENANCE_SNOOZE_SECONDS, claim_repo_maintenance_check,
    claim_repo_maintenance_check_to_path, persist_repo_maintenance_snooze,
    persist_repo_maintenance_snooze_to_path,
};
pub use paths::*;
pub use repo_update::RecentRepoChange;
pub(crate) use repo_update::RepoUpdate;
pub use repos::*;
pub use settings::*;
pub use survey::*;
#[cfg(all(test, unix))]
pub(crate) use test_support::TestSessionFilePathGuard;
#[cfg(test)]
pub(crate) use test_support::push_test_session_file_path_override;
pub use workspaces::*;

pub(crate) use history_mode::persist_repo_history_modes_batch_to_path;
pub(crate) use repos::load_repo_session_preferences;
#[cfg(test)]
pub(crate) use repos::load_repo_session_preferences_from_path;

#[cfg(test)]
mod tests;

mod repository_preferences;
pub(crate) fn repository_names(path: &Path) -> BTreeMap<String, String> {
    load_file(path)
        .map(|file| {
            file.repository_preferences
                .into_iter()
                .filter_map(|(key, prefs)| prefs.custom_name.map(|name| (key, name)))
                .collect()
        })
        .unwrap_or_default()
}
pub(crate) use repository_preferences::{
    initialize_repository_preferences, persist_repository_preference_updates,
    rekey_repository_preferences,
};
