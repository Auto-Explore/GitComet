use super::*;
use crate::appearance::{Appearance, FontRole, UiDensity};
use crate::session_writes::SettingsDraft;
use crate::ui_scale;
use crate::view::external_tools::ExternalTool;
use crate::view::preference_change::PreferenceChange;
use crate::view::preferences::CommitMessageLimits;
use gitcomet_core::domain::HistoryMode;
use gitcomet_core::process::{
    GitExecutablePreference, GitRuntimeState, current_git_runtime, select_git_executable_path,
};
use gitcomet_core::signing_tools::{
    DEFAULT_GPG_PROGRAM, DEFAULT_SSH_KEYGEN_PROGRAM, SigningTool, SigningToolAvailability,
    SigningToolsState,
};
use gitcomet_state::model::{
    AutoFetchInterval, AutoFetchSettings, DefaultTagType, GitLogTagFetchMode,
};
use gitcomet_state::session::ExternalCodeEditorSetting;
use gpui::{Stateful, WindowBounds, WindowOptions};
use std::path::PathBuf;
use std::sync::Arc;

const SETTINGS_WINDOW_MIN_WIDTH_PX: f32 = 620.0;
const SETTINGS_WINDOW_MIN_HEIGHT_PX: f32 = 460.0;
const SETTINGS_WINDOW_DEFAULT_WIDTH_PX: f32 = 1120.0;
const SETTINGS_WINDOW_DEFAULT_HEIGHT_PX: f32 = 860.0;
const NUMBER_INPUT_WIDTH_PX: f32 = 80.0;

fn settings_window_title() -> String {
    format!(
        "{} {}",
        crate::view::product_name(),
        crate::menu_labels::GLOBAL_SETTINGS
    )
}

fn repository_url() -> Option<&'static str> {
    gitcomet_core::identity::current()
        .links()
        .repository
        .as_deref()
}

fn themes_guide_url() -> Option<String> {
    gitcomet_core::identity::current()
        .links()
        .documentation_page("themes")
}

fn signature_guide_url() -> Option<String> {
    gitcomet_core::identity::current()
        .links()
        .documentation_page("commit-signatures")
}

fn license_link() -> Option<&'static gitcomet_core::identity::NamedLink> {
    gitcomet_core::identity::current().links().license.as_ref()
}

/// A link's address without its scheme, e.g. `github.com/owner/repo`.
fn url_label(url: &str) -> SharedString {
    let without_scheme = url.split_once("://").map_or(url, |(_, rest)| rest);
    without_scheme
        .strip_prefix("github.com/")
        .unwrap_or(without_scheme)
        .trim_end_matches('/')
        .to_string()
        .into()
}

fn external_editor_preference_settings(
    setting: Option<ExternalCodeEditorSetting>,
) -> session::UiSettings {
    session::UiSettings {
        external_code_editor: Some(setting),
        ..session::UiSettings::default()
    }
}

fn custom_external_editor_path_prompt_options(
    directory: Option<std::path::PathBuf>,
) -> gpui::PathPromptOptions {
    gpui::PathPromptOptions {
        files: true,
        directories: true,
        multiple: false,
        prompt: Some("Select external code editor".into()),
        directory,
    }
}

const CHANGE_TRACKING_OPTIONS: &[(&str, ChangeTrackingView, &str)] = &[
    (
        "settings_window_change_tracking_combined",
        ChangeTrackingView::Combined,
        "Keep untracked files inside the Unstaged section",
    ),
    (
        "settings_window_change_tracking_split_untracked",
        ChangeTrackingView::SplitUntracked,
        "Show an Untracked block above Unstaged",
    ),
];

const FILE_LIST_LAYOUT_OPTIONS: &[(&str, FileListLayout, &str)] = &[
    (
        "settings_window_file_list_layout_flat",
        FileListLayout::Flat,
        "Show every changed file as a full path",
    ),
    (
        "settings_window_file_list_layout_tree",
        FileListLayout::Tree,
        "Group changed files under their folders",
    ),
    (
        "settings_window_file_list_layout_groups",
        FileListLayout::Groups,
        "Group changed files by kind, or by the groups a view defines",
    ),
];

const FILE_LIST_SORT_OPTIONS: &[(&str, crate::view::rows::CommitFileSort, &str)] = &[
    (
        "settings_window_file_list_sort_path_ascending",
        crate::view::rows::CommitFileSort::PathAscending,
        "A to Z by path",
    ),
    (
        "settings_window_file_list_sort_path_descending",
        crate::view::rows::CommitFileSort::PathDescending,
        "Z to A by path",
    ),
    (
        "settings_window_file_list_sort_file_type_ascending",
        crate::view::rows::CommitFileSort::FileTypeAscending,
        "Together by extension, A to Z",
    ),
    (
        "settings_window_file_list_sort_file_type_descending",
        crate::view::rows::CommitFileSort::FileTypeDescending,
        "Together by extension, Z to A",
    ),
    (
        "settings_window_file_list_sort_edit_size_smallest",
        crate::view::rows::CommitFileSort::EditSizeAscending,
        "Fewest changed lines first",
    ),
    (
        "settings_window_file_list_sort_edit_size_largest",
        crate::view::rows::CommitFileSort::EditSizeDescending,
        "Most changed lines first",
    ),
    (
        "settings_window_file_list_sort_edits",
        crate::view::rows::CommitFileSort::Edits,
        "Files changed the same way together, the most repeated first",
    ),
];

const DIFF_TAB_SIZE_OPTIONS: &[(&str, u8)] = &[
    ("settings_window_diff_tab_size_2", 2),
    ("settings_window_diff_tab_size_3", 3),
    ("settings_window_diff_tab_size_4", 4),
    ("settings_window_diff_tab_size_6", 6),
    ("settings_window_diff_tab_size_8", 8),
];

const DIFF_SCROLL_SYNC_OPTIONS: &[(&str, DiffScrollSync)] = &[
    (
        "settings_window_diff_scroll_sync_vertical",
        DiffScrollSync::Vertical,
    ),
    (
        "settings_window_diff_scroll_sync_horizontal",
        DiffScrollSync::Horizontal,
    ),
    (
        "settings_window_diff_scroll_sync_none",
        DiffScrollSync::None,
    ),
    (
        "settings_window_diff_scroll_sync_both",
        DiffScrollSync::Both,
    ),
];

const DIFF_CONTENT_MODE_OPTIONS: &[(&str, DiffContentMode)] = &[
    (
        "settings_window_diff_content_mode_collapsed",
        DiffContentMode::Collapsed,
    ),
    (
        "settings_window_diff_content_mode_full",
        DiffContentMode::Full,
    ),
];

const DIFF_VIEW_MODE_OPTIONS: &[(&str, DiffViewMode)] = &[
    (
        "settings_window_diff_view_mode_inline",
        DiffViewMode::Inline,
    ),
    ("settings_window_diff_view_mode_split", DiffViewMode::Split),
];

const REMOTE_MARKDOWN_IMAGE_OPTIONS: &[(&str, RemoteMarkdownImagePolicy, &str)] = &[
    (
        "settings_window_remote_markdown_images_always",
        RemoteMarkdownImagePolicy::AlwaysLoad,
        "Load HTTP and HTTPS images automatically.",
    ),
    (
        "settings_window_remote_markdown_images_ask",
        RemoteMarkdownImagePolicy::AskBeforeLoading,
        "Prompt before loading; approve one image or all images in the current preview.",
    ),
    (
        "settings_window_remote_markdown_images_never",
        RemoteMarkdownImagePolicy::NeverLoad,
        "Never request or display HTTP and HTTPS images.",
    ),
];

const REMOTE_PROTOCOL_OPTIONS: &[(&str, RemoteProtocol, &str, &str)] = &[
    (
        "settings_window_remote_protocol_https",
        RemoteProtocol::Https,
        "HTTPS",
        "Allowed by default.",
    ),
    (
        "settings_window_remote_protocol_ssh",
        RemoteProtocol::Ssh,
        "SSH",
        "Allowed by default.",
    ),
    (
        "settings_window_remote_protocol_git",
        RemoteProtocol::Git,
        "Git",
        "Unencrypted. Allowed by default.",
    ),
    (
        "settings_window_remote_protocol_file",
        RemoteProtocol::File,
        "File",
        "Allowed by default.",
    ),
    (
        "settings_window_remote_protocol_http",
        RemoteProtocol::Http,
        "HTTP",
        "Unencrypted.",
    ),
    (
        "settings_window_remote_protocol_ftp",
        RemoteProtocol::Ftp,
        "FTP",
        "Unencrypted.",
    ),
    (
        "settings_window_remote_protocol_ftps",
        RemoteProtocol::Ftps,
        "FTPS",
        "FTP over TLS.",
    ),
    (
        "settings_window_remote_protocol_git_ssh",
        RemoteProtocol::GitSsh,
        "git+ssh",
        "Deprecated alias for SSH.",
    ),
    (
        "settings_window_remote_protocol_ssh_git",
        RemoteProtocol::SshGit,
        "ssh+git",
        "Deprecated alias for SSH.",
    ),
];

fn remote_url_policy_settings_label(policy: RemoteUrlPolicy) -> String {
    let labels = REMOTE_PROTOCOL_OPTIONS
        .iter()
        .filter(|(_, protocol, _, _)| policy.allows(*protocol))
        .map(|(_, _, label, _)| *label)
        .collect::<Vec<_>>();
    if labels.is_empty() {
        "No URL protocols".to_string()
    } else {
        labels.join(", ")
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SettingsSection {
    #[cfg(target_os = "windows")]
    GraphicsRenderer,
    UiScale,
    WindowControls,
    BrowserOpenTarget,
    UiFont,
    EditorFont,
    FallbackFonts,
    ExternalCodeEditor,
    DateFormat,
    Timezone,
    TerminalExternal,
    TerminalButton,
    ChangeTracking,
    FileListLayout,
    FileListSort,
    DiffContentMode,
    DiffEngine,
    Diff,
    DiffViewMode,
    DiffTabSize,
    GitLogDefaultMode,
    GitLogColumns,
    GitLogBranchNames,
    GitLogHiddenRefs,
    AllowedRemoteProtocols,
    RemoteMarkdownImages,
    WorkspaceTheme,
}

impl SettingsSection {
    /// The left-nav category that owns this expandable section. Expanding a
    /// section always happens from within its owning category's page, so this
    /// mapping keeps the visible page and the expanded row in sync.
    fn category(self) -> SettingsCategory {
        match self {
            #[cfg(target_os = "windows")]
            Self::GraphicsRenderer => SettingsCategory::General,
            Self::UiScale
            | Self::WindowControls
            | Self::UiFont
            | Self::EditorFont
            | Self::FallbackFonts => SettingsCategory::Appearance,
            Self::BrowserOpenTarget
            | Self::ExternalCodeEditor
            | Self::DateFormat
            | Self::Timezone => SettingsCategory::General,
            Self::TerminalExternal | Self::TerminalButton => SettingsCategory::Terminal,
            Self::ChangeTracking => SettingsCategory::ChangeTracking,
            Self::FileListLayout | Self::FileListSort => SettingsCategory::ChangeTracking,
            Self::DiffEngine
            | Self::DiffContentMode
            | Self::Diff
            | Self::DiffViewMode
            | Self::DiffTabSize => SettingsCategory::Diff,
            Self::GitLogDefaultMode
            | Self::GitLogColumns
            | Self::GitLogBranchNames
            | Self::GitLogHiddenRefs => SettingsCategory::GitLog,
            Self::AllowedRemoteProtocols | Self::RemoteMarkdownImages => {
                SettingsCategory::SecurityPrivacy
            }
            Self::WorkspaceTheme => SettingsCategory::Workspaces,
        }
    }
}

/// A top-level settings grouping, shown as a row in the left-hand navigation.
/// Each category maps to one of the existing settings cards.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SettingsCategory {
    General,
    Appearance,
    Workspaces,
    SecurityPrivacy,
    Terminal,
    Sidebar,
    ChangeTracking,
    Diff,
    FileEditing,
    GitLog,
    Remotes,
    LargeFiles,
    Tags,
    Maintenance,
    GitActivity,
    GitExecutable,
    Environment,
    Links,
}

impl SettingsCategory {
    const ALL: &'static [SettingsCategory] = &[
        SettingsCategory::General,
        SettingsCategory::Appearance,
        SettingsCategory::Workspaces,
        SettingsCategory::SecurityPrivacy,
        SettingsCategory::Terminal,
        // First of the pages about one pane each.
        SettingsCategory::Sidebar,
        SettingsCategory::ChangeTracking,
        SettingsCategory::Diff,
        SettingsCategory::FileEditing,
        SettingsCategory::GitLog,
        SettingsCategory::Remotes,
        SettingsCategory::LargeFiles,
        SettingsCategory::Tags,
        SettingsCategory::Maintenance,
        SettingsCategory::GitActivity,
        SettingsCategory::GitExecutable,
        SettingsCategory::Environment,
        SettingsCategory::Links,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Workspaces => "Workspaces",
            Self::SecurityPrivacy => "Security / Privacy",
            Self::Terminal => "Terminal",
            Self::Sidebar => "Sidebar",
            Self::ChangeTracking => "Change tracking",
            Self::Diff => "Diff",
            Self::FileEditing => "File editing",
            Self::GitLog => "Git log",
            Self::Remotes => "Remotes",
            Self::LargeFiles => "Large files",
            Self::Tags => "Tags",
            Self::Maintenance => "Maintenance",
            Self::GitActivity => "Git activity",
            Self::GitExecutable => "Executables",
            Self::Environment => "Environment",
            Self::Links => "Links",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::General => "icons/cog.svg",
            Self::Appearance => "icons/palette.svg",
            Self::Workspaces => "icons/folder.svg",
            Self::SecurityPrivacy => "icons/file_icons/lock.svg",
            Self::Terminal => "icons/terminal.svg",
            Self::Sidebar => "icons/side_panel_left.svg",
            Self::ChangeTracking => "icons/file.svg",
            Self::Diff => "icons/swap.svg",
            Self::FileEditing => "icons/pencil.svg",
            Self::GitLog => "icons/history.svg",
            Self::Remotes => "icons/cloud.svg",
            Self::LargeFiles => "icons/disk.svg",
            Self::Tags => "icons/tag.svg",
            Self::Maintenance => "icons/broom.svg",
            Self::GitActivity => "icons/lightning.svg",
            Self::GitExecutable => "icons/git_branch.svg",
            Self::Environment => "icons/computer.svg",
            Self::Links => "icons/link.svg",
        }
    }

    fn nav_id(self) -> &'static str {
        match self {
            Self::General => "settings_window_nav_general",
            Self::Appearance => "settings_window_nav_appearance",
            Self::Workspaces => "settings_window_nav_workspaces",
            Self::SecurityPrivacy => "settings_window_nav_security_privacy",
            Self::Terminal => "settings_window_nav_terminal",
            Self::Sidebar => "settings_window_nav_sidebar",
            Self::ChangeTracking => "settings_window_nav_change_tracking",
            Self::Diff => "settings_window_nav_diff",
            Self::FileEditing => "settings_window_nav_file_editing",
            Self::GitLog => "settings_window_nav_git_log",
            Self::Remotes => "settings_window_nav_remotes",
            Self::LargeFiles => "settings_window_nav_large_files",
            Self::Tags => "settings_window_nav_tags",
            Self::Maintenance => "settings_window_nav_maintenance",
            Self::GitActivity => "settings_window_nav_git_activity",
            Self::GitExecutable => "settings_window_nav_git_executable",
            Self::Environment => "settings_window_nav_environment",
            Self::Links => "settings_window_nav_links",
        }
    }

    /// Lowercase text (title plus the labels of the settings on the page) used
    /// to decide whether a category matches the nav search query.
    fn search_haystack(self) -> &'static str {
        match self {
            Self::General => {
                "general date format external code editor date timezone \
                 command line cli gitcomet open repository window integrations"
            }
            Self::Appearance => {
                "appearance theme themes color colour scheme dark light automatic custom \
                 interface default ui scale zoom density compact comfortable spacious window controls \
                 title bar minimize maximize tiling typography ui font editor font fallback fonts ligatures \
                 font size markdown preview repository tabs close button group worktree tabs"
            }
            Self::Workspaces => {
                "workspaces workspace window group rename name title bar color colour theme \
                 rename tab group name rename group worktree tab groups worktree tabs \
                 override delete open repositories repository settings custom display name repository name custom name"
            }
            Self::SecurityPrivacy => {
                "security privacy allowed remote protocols https http ssh git file ftp ftps \
                 git+ssh ssh+git remote markdown images load image tracking pixels updates \
                 automatically check updates startup"
            }
            Self::Terminal => "terminal external terminal button opens status bar",
            Self::Sidebar => {
                "sidebar side panel sections visible show hide hidden order reorder move up down \
                 reset order worktrees local branches remote branches submodules git-annex \
                 stashes tags"
            }
            Self::ChangeTracking => {
                "change tracking untracked files open next file automatically stage unstage discard last change \
                 submodules submodule pointer checkout follow move \
                 commit summary warning commit message line limit columns auto wrap commit descriptions"
            }
            Self::Diff => {
                "diff engine difftastic structural line by line mode scroll sync show whitespace changes ignore case reveal whitespace characters \
                 word wrap show line numbers unified split render comments as italic font style \
                 external diff tool command difftool meld diffuse beyond compare use git default reset diff.guitool diff.tool \
                 external merge tool external merge command mergetool merge.guitool merge.tool kdiff3"
            }
            Self::FileEditing => {
                "file editing edit file auto save autosave save automatically editor"
            }
            Self::GitLog => {
                "git log default history mode history columns relative dates show tags graph gradient fade glow \
                 author sha files tab follows selected commit browse repository file browsing start exit \
                 verify commit signatures verification signing key trust hidden refs namespaces \
                 checkpoints pull requests notes agent tools"
            }
            Self::Remotes => {
                "remotes remote fetch pull prune deleted branches automatically automatic fetch auto fetch background interval minutes ghost \
                 automatically fetch tags remote tags every branch all branches proxy http https socks direct bypass \
                 test connection network"
            }
            Self::LargeFiles => {
                "large files git lfs git-annex annex synced branches adjusted branch pull push \
                 sync content"
            }
            Self::Tags => "tags default tag type lightweight annotated",
            Self::Maintenance => {
                "maintenance recommend repository gc garbage collection repack pack packs \
                 loose objects optimize optimise housekeeping"
            }
            Self::GitActivity => {
                "git activity window output hooks hook lfs annex transfer progress open \
                 automatically starts fails failure never notice"
            }
            Self::GitExecutable => {
                "executables git executable custom path system path version gpg gnupg \
                 openpgp x.509 ssh-keygen openssh commit signature verification verified trust key guide"
            }
            Self::Environment => {
                "environment build operating system app version cpu memory gpu graphics driver renderer hardware software kernel wayland x11"
            }
            Self::Links => {
                "links theme guide github license open source licenses professional edition \
                 upgrade waitlist"
            }
        }
    }

    fn matches_query(self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        #[cfg(target_os = "windows")]
        if self == Self::General
            && "graphics renderer directx 11 directx 12 dx11 dx12 compatibility".contains(&query)
        {
            return true;
        }
        self.search_haystack().contains(query.as_str())
            || (matches!(self, Self::Appearance) && theme_names_match(&query))
    }
}

/// Theme names come from the theme list, so custom and newly bundled themes
/// are found too. Keys match as well, for names with accents ("frappe").
fn theme_names_match(query: &str) -> bool {
    crate::theme::available_themes().iter().any(|option| {
        option.label.to_lowercase().contains(query) || option.key.replace('_', " ").contains(query)
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SettingsView {
    Root,
    OpenSourceLicenses,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum GitExecutableMode {
    SystemPath,
    Custom,
}

impl GitExecutableMode {
    fn from_preference(preference: &GitExecutablePreference) -> Self {
        match preference {
            GitExecutablePreference::SystemPath => Self::SystemPath,
            GitExecutablePreference::Custom(_) => Self::Custom,
        }
    }
}

/// Where the External code editor dropdown's option list stands.
///
/// Detecting installed editors probes every PATH directory and walks IDE
/// install roots (on Windows `Program Files\JetBrains`), which measured 2.6 s
/// on the main thread when it ran in the constructor. The summary row only
/// needs the saved setting, so the scan is deferred until the row is expanded
/// and runs on a background thread; the dropdown shows a spinner until then.
enum ExternalEditorOptionsState {
    NotLoaded,
    /// Keeps the result-delivery future alive while this view exists. The
    /// blocking detector itself may finish after the view is dropped because
    /// `smol::unblock` jobs are not cancellable once running.
    Loading {
        _task: gpui::Task<()>,
    },
    Loaded,
}

struct ExternalToolInput {
    input: Entity<components::TextInput>,
    _subscription: gpui::Subscription,
    save_error: Option<String>,
    draft: SettingsDraft,
}

pub(crate) struct SettingsWindowView {
    toast_host: Entity<ToastHost>,
    extension_window: Option<extension_host::SettingsExtensions>,
    window_gates: Option<super::window_gates::WindowGates>,
    extension_dialog: Option<extension_host::SettingsDialog>,
    extension_notice: Option<(
        gitcomet_extension_api::NotificationKind,
        SharedString,
        Vec<gitcomet_extension_api::HostedAction>,
    )>,
    theme_mode: ThemeMode,
    theme: AppTheme,
    /// This window's own render scale.
    ui_scale_percent: u32,
    /// The "Default UI scale" setting.
    default_ui_scale_percent: u32,
    pub(super) window_controls_mode: crate::kit::window_chrome::controls::WindowControlsMode,
    pub(super) browser_open_target: crate::app::BrowserOpenTarget,
    appearance_metrics: Appearance,
    font_size_inputs: [Entity<components::TextInput>; 3],
    _font_size_subscriptions: Vec<gpui::Subscription>,
    ui_font_family: String,
    editor_font_family: String,
    use_font_ligatures: bool,
    font_pickers: fallback_fonts::FontPickers,
    external_editor_options: Arc<[crate::external_editor::ExternalEditorOption]>,
    external_editor_options_state: ExternalEditorOptionsState,
    settings_window_scroll: ScrollHandle,
    ui_font_scroll: UniformListScrollHandle,
    editor_font_scroll: UniformListScrollHandle,
    external_editor_scroll: UniformListScrollHandle,
    date_format_scroll: UniformListScrollHandle,
    timezone_scroll: UniformListScrollHandle,
    change_tracking_scroll: UniformListScrollHandle,
    file_list_layout_scroll: UniformListScrollHandle,
    file_list_sort_scroll: UniformListScrollHandle,
    diff_content_mode_scroll: UniformListScrollHandle,
    diff_scroll_sync_scroll: UniformListScrollHandle,
    diff_tab_size_scroll: UniformListScrollHandle,
    diff_view_mode_scroll: UniformListScrollHandle,
    remote_protocols_scroll: UniformListScrollHandle,
    remote_markdown_images_scroll: UniformListScrollHandle,
    date_time_format: DateTimeFormat,
    timezone: Timezone,
    show_timezone: bool,
    show_repo_tab_close_button: bool,
    group_worktree_tabs: bool,
    change_tracking_view: ChangeTrackingView,
    file_list_layout: FileListLayout,
    file_list_sort: crate::view::rows::CommitFileSort,
    terminal_preferences: TerminalPreferences,
    terminal_external_program_input: Entity<components::TextInput>,
    terminal_external_args_input: Entity<components::TextInput>,
    terminal_status: Option<TerminalSettingsStatus>,
    diff_content_mode: DiffContentMode,
    diff_whitespace_mode: DiffWhitespaceMode,
    diff_case_mode: DiffCaseMode,
    diff_engine: DiffEngine,
    diff_view_mode: DiffViewMode,
    diff_reveal_whitespace_chars: bool,
    diff_word_wrap: bool,
    diff_tab_size: u8,
    diff_show_line_numbers: bool,
    auto_save_file_edits: bool,
    open_next_file_after_last_change: bool,
    commit_message_auto_wrap: bool,
    commit_message_limits: CommitMessageLimits,
    commit_summary_warning_input: Entity<components::TextInput>,
    commit_line_limit_input: Entity<components::TextInput>,
    commit_limit_error: Option<&'static str>,
    _commit_limit_subscriptions: Vec<gpui::Subscription>,
    remote_url_policy: RemoteUrlPolicy,
    remote_markdown_image_policy: RemoteMarkdownImagePolicy,
    check_for_updates_on_startup: bool,
    diff_scroll_sync: DiffScrollSync,
    history_branch_names: HistoryBranchNamesMode,
    history_show_graph: bool,
    history_show_graph_gradient: bool,
    history_show_author: bool,
    history_show_date: bool,
    history_show_sha: bool,
    history_relative_dates: bool,
    history_highlight_commit_chain: bool,
    files_follow_selected_commit: bool,
    history_show_tags: bool,
    history_verify_commit_signatures: bool,
    history_tag_fetch_mode: GitLogTagFetchMode,
    default_history_mode: HistoryMode,
    default_tag_type: DefaultTagType,
    git_activity_auto_open: gitcomet_state::model::GitActivityAutoOpen,
    prune_deleted_remote_branches_on_fetch: bool,
    pull_fetch_scope: gitcomet_core::services::PullFetchScope,
    proxy: proxy_editor::ProxyEditor,
    auto_fetch: AutoFetchSettings,
    auto_fetch_interval_input: Entity<components::TextInput>,
    auto_fetch_interval_error: Option<&'static str>,
    _auto_fetch_interval_subscriptions: Vec<gpui::Subscription>,
    large_file_settings: gitcomet_state::model::LargeFileSettings,
    hidden_ref_settings: gitcomet_state::model::HiddenRefSettings,
    /// The product's always-hidden floor, as repositories open with it.
    fixed_hidden_refs: gitcomet_core::services::HistoryRefFilter,
    hidden_ref_prefix_input: Entity<components::TextInput>,
    hidden_ref_prefix_error: Option<gitcomet_state::model::HiddenRefPrefixError>,
    _hidden_ref_prefix_subscriptions: Vec<gpui::Subscription>,
    recommend_repo_maintenance: bool,
    follow_submodule_pointers: bool,
    /// Hidden sidebar sections and the built-in sections' order.
    sidebar_sections: crate::view::preferences::SidebarPreferences,
    current_view: SettingsView,
    selected_category: SettingsCategory,
    /// Extension pages, fixed when the window opens; empty without extensions.
    extension_pages: extension_pages::ExtensionPages,
    /// The selected extension page and its view, replacing the category page.
    extension_page: Option<(usize, gpui::AnyView)>,
    search_query: String,
    search_input: Entity<components::TextInput>,
    nav_scroll: ScrollHandle,
    open_source_licenses_scroll: UniformListScrollHandle,
    runtime_info: SettingsRuntimeInfo,
    /// Read-only fields behind the Environment values, keyed by row id.
    environment_value_inputs: FxHashMap<SharedString, Entity<components::TextInput>>,
    signing_tools_probe: Option<gpui::Task<()>>,
    signing_tools_cancellation: gitcomet_core::services::CancellationToken,
    large_file_tools_probe: Option<gpui::Task<()>>,
    large_file_tools_closed: bool,
    _large_file_tools_window_closed: gpui::Subscription,
    large_file_tools_cancellation: gitcomet_core::services::CancellationToken,
    git_executable_mode: GitExecutableMode,
    git_custom_path_draft: String,
    git_executable_input: Entity<components::TextInput>,
    external_diff: ExternalToolInput,
    external_merge: ExternalToolInput,
    external_editor_setting: Option<ExternalCodeEditorSetting>,
    external_editor_draft: SettingsDraft,
    external_editor_custom_path_draft: String,
    external_editor_custom_arguments_draft: String,
    external_editor_custom_path_input: Entity<components::TextInput>,
    external_editor_custom_arguments_input: Entity<components::TextInput>,
    expanded_section: Option<SettingsSection>,
    selected_workspace: Option<gitcomet_state::session::WorkspaceId>,
    workspace_name_draft: String,
    workspace_name_input: Entity<components::TextInput>,
    tab_group_editor: Option<tab_groups::Editor>,
    workspace_delete_confirm: Option<gitcomet_state::session::WorkspaceId>,
    title_bar: crate::kit::window_chrome::TitleBarState,
    _git_executable_input_subscription: gpui::Subscription,
    _external_editor_custom_path_input_subscription: gpui::Subscription,
    _external_editor_custom_arguments_input_subscription: gpui::Subscription,
    _appearance_subscription: gpui::Subscription,
    _activation_subscription: gpui::Subscription,
    _search_input_subscription: gpui::Subscription,
    _workspace_name_input_subscription: gpui::Subscription,
    // Safe only because workspace reads never emit (an emitting read would
    // reach this subscriber from every title-bar render).
    _workspaces_observer: gpui::Subscription,
    #[cfg(test)]
    overflow_probe: bool,
    #[cfg(test)]
    external_editor_browse_notify_count: usize,
}

pub(crate) fn open_settings_window(cx: &mut App) {
    if let Some(window) = cx
        .windows()
        .into_iter()
        .find_map(|window| window.downcast::<SettingsWindowView>())
    {
        let _ = window.update(cx, |_view, window, _cx| {
            window.activate();
        });
        cx.activate(true);
        return;
    }

    let ui_session = crate::session_writes::load_for_window(cx);
    let ui_scale_percent = crate::session_ui::ui_scale(&ui_session, cx).percent;
    // The platform can refuse a window, and the windows already open hold the
    // user's work: report it and leave them running.
    if let Err(err) = cx.open_window(
        settings_window_options(settings_window_title(), ui_scale_percent, cx),
        move |window, cx| {
            ui_scale::apply_to_window(window, ui_scale_percent);
            window.on_window_should_close(cx, |window, cx| {
                close_guards::request_native_close(window, cx);
                false
            });
            cx.new(|cx| SettingsWindowView::new(window, cx))
        },
    ) {
        eprintln!("Failed to open the settings window: {err:#}");
        return;
    }

    cx.activate(true);
}

#[derive(Clone, PartialEq)]
pub(in crate::view) enum SettingsDestination {
    Workspace(session::WorkspaceId),
    TabGroup {
        workspace: session::WorkspaceId,
        key: Arc<std::path::Path>,
        name: SharedString,
    },
    Repository(PathBuf),
    GitFlow(PathBuf),
    Proxy(PathBuf),
}

impl SettingsDestination {
    pub(in crate::view) fn open(self, origin: gpui::AnyWindowHandle, cx: &mut App) {
        match self {
            Self::Workspace(id) => open_settings_window_to_workspace(cx, id),
            Self::TabGroup {
                workspace,
                key,
                name,
            } => open_workspace_settings(cx, workspace, Some((key, name))),
            Self::Repository(path) => repository::open(path, origin, cx),
            Self::GitFlow(path) => {
                repository::open_section(path, repository::RepositorySection::GitFlow, origin, cx)
            }
            Self::Proxy(path) => {
                repository::open_section(path, repository::RepositorySection::Proxy, origin, cx)
            }
        }
    }
}

/// Open (or raise) Settings on the Workspaces page with `workspace_id` selected.
pub(crate) fn open_settings_window_to_workspace(
    cx: &mut App,
    workspace_id: gitcomet_state::session::WorkspaceId,
) {
    open_workspace_settings(cx, workspace_id, None);
}

fn open_workspace_settings(
    cx: &mut App,
    workspace_id: session::WorkspaceId,
    group: Option<(Arc<std::path::Path>, SharedString)>,
) {
    if crate::workspaces::with_workspace(cx, workspace_id, |_| ()).is_none() {
        return;
    }
    open_settings_window(cx);
    let Some(window) = cx
        .windows()
        .into_iter()
        .find_map(|window| window.downcast::<SettingsWindowView>())
    else {
        return;
    };
    let _ = window.update(cx, |view, window, cx| {
        view.current_view = SettingsView::Root;
        if !SettingsCategory::Workspaces.matches_query(&view.search_query) {
            view.search_input
                .update(cx, |input, cx| input.set_text("", cx));
        }
        view.nav_scroll.set_offset(gpui::Point::default());
        view.select_category(SettingsCategory::Workspaces, cx);
        view.select_workspace(workspace_id, cx);
        if let Some((key, name)) = group {
            view.edit_group_name(workspace_id, key.to_path_buf(), name, window, cx);
        }
        cx.notify();
    });
}

/// Opens Settings on the Sidebar page, where hidden sections come back.
pub(in crate::view) fn open_settings_window_to_sidebar(cx: &mut App) {
    open_settings_window(cx);
    let Some(window) = cx
        .windows()
        .into_iter()
        .find_map(|window| window.downcast::<SettingsWindowView>())
    else {
        return;
    };
    let _ = window.update(cx, |view, _window, cx| {
        view.current_view = SettingsView::Root;
        view.select_category(SettingsCategory::Sidebar, cx);
        cx.notify();
    });
}

pub(in crate::view) fn open_settings_at(
    target: gitcomet_extension_api::SettingsTarget,
    cx: &mut App,
) {
    open_settings_window(cx);
    let Some(handle) = cx
        .windows()
        .into_iter()
        .find_map(|window| window.downcast::<SettingsWindowView>())
    else {
        return;
    };
    let _ = handle.update(cx, |view, window, cx| {
        view.current_view = SettingsView::Root;
        match target {
            gitcomet_extension_api::SettingsTarget::Extension(id) => {
                if let Some(index) = view
                    .extension_pages
                    .iter()
                    .position(|(candidate, _)| *candidate == id)
                {
                    view.select_extension_page(index, window, cx);
                }
            }
            gitcomet_extension_api::SettingsTarget::Builtin(name) => {
                let page = match name.as_ref() {
                    "general" => SettingsCategory::General,
                    "workspaces" => SettingsCategory::Workspaces,
                    "security-privacy" => SettingsCategory::SecurityPrivacy,
                    "terminal" => SettingsCategory::Terminal,
                    "change-tracking" => SettingsCategory::ChangeTracking,
                    "diff" => SettingsCategory::Diff,
                    "file-editing" => SettingsCategory::FileEditing,
                    "git-log" => SettingsCategory::GitLog,
                    "remotes" => SettingsCategory::Remotes,
                    "tags" => SettingsCategory::Tags,
                    "executables" => SettingsCategory::GitExecutable,
                    "environment" => SettingsCategory::Environment,
                    "links" => SettingsCategory::Links,
                    _ => return,
                };
                view.select_category(page, cx);
            }
            _ => return,
        }
        cx.notify();
    });
}

/// The product's always-hidden refs, as repositories open with them.
fn fixed_hidden_refs() -> gitcomet_core::services::HistoryRefFilter {
    gitcomet_core::services::RepositoryOptions::for_identity(gitcomet_core::identity::current())
        .history_ref_filter
}

impl proxy_editor::ProxyHost for SettingsWindowView {
    fn proxy_editor(&mut self) -> &mut proxy_editor::ProxyEditor {
        &mut self.proxy
    }
}

fn settings_window_min_size_for_percent(percent: u32) -> gpui::Size<Pixels> {
    ui_scale::design_size_from_percent(
        SETTINGS_WINDOW_MIN_WIDTH_PX,
        SETTINGS_WINDOW_MIN_HEIGHT_PX,
        percent,
    )
}

fn settings_window_default_size_for_percent(percent: u32) -> gpui::Size<Pixels> {
    ui_scale::design_size_from_percent(
        SETTINGS_WINDOW_DEFAULT_WIDTH_PX,
        SETTINGS_WINDOW_DEFAULT_HEIGHT_PX,
        percent,
    )
}

pub(crate) fn apply_settings_window_scale(window: &mut Window, percent: u32) {
    ui_scale::apply_to_window(window, percent);
    crate::app::ensure_window_respects_min_size(
        window,
        settings_window_min_size_for_percent(percent),
    );
}

fn settings_window_options(
    title: impl Into<SharedString>,
    ui_scale_percent: u32,
    cx: &App,
) -> WindowOptions {
    let minimum = settings_window_min_size_for_percent(ui_scale_percent);
    let preferred = settings_window_default_size_for_percent(ui_scale_percent);
    let size = crate::app::fit_default_window_size(preferred, minimum, cx);
    let bounds = Bounds::centered(None, size, cx);
    crate::app::with_window_appearance(WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(minimum),
        titlebar: Some(crate::kit::window_chrome::titlebar_options(title)),
        app_id: Some(
            gitcomet_core::identity::current()
                .window_app_id(gitcomet_core::identity::WindowKind::Settings),
        ),
        icon: crate::assets::window_icon(),
        is_movable: true,
        app_owns_titlebar_drag: true,
        is_resizable: true,
        ..Default::default()
    })
}

#[cfg(test)]
fn settings_window_client_inset() -> Pixels {
    settings_window_client_inset_for_scale(ui_scale::DEFAULT_UI_SCALE_PERCENT)
}

fn settings_window_client_inset_for_scale(ui_scale_percent: u32) -> Pixels {
    if cfg!(target_os = "windows") {
        px(0.0)
    } else {
        crate::kit::window_chrome::client_side_decoration_inset(ui_scale_percent)
    }
}

fn settings_window_frame(
    theme: AppTheme,
    decorations: Decorations,
    content: AnyElement,
    ui_scale_percent: u32,
) -> AnyElement {
    if cfg!(target_os = "windows") {
        content
    } else {
        crate::kit::window_chrome::window_frame(theme, decorations, content, None, ui_scale_percent)
    }
}

/// The width [`settings_window_frame`] leaves the window's content.
fn settings_window_content_width(window: &Window, ui_scale_percent: u32) -> Pixels {
    if cfg!(target_os = "windows") {
        window.viewport_size().width
    } else {
        crate::kit::window_chrome::window_frame_content_width(window, ui_scale_percent)
    }
}

fn normalize_scroll_offset(raw_offset: Pixels, max_offset: Pixels) -> Pixels {
    if max_offset <= px(0.0) {
        return px(0.0);
    }

    if raw_offset < px(0.0) {
        (-raw_offset).max(px(0.0)).min(max_offset)
    } else {
        raw_offset.max(px(0.0)).min(max_offset)
    }
}

fn uniform_list_vertical_scroll_metrics(
    handle: &UniformListScrollHandle,
) -> (Pixels, Pixels, Pixels) {
    let state = handle.0.borrow();
    let max_offset = state
        .last_item_size
        .map(|size| (size.contents.height - size.item.height).max(px(0.0)))
        .unwrap_or_else(|| state.base_handle.max_offset().y.max(px(0.0)));
    let raw_offset = state.base_handle.offset().y;
    let scroll_offset = normalize_scroll_offset(raw_offset, max_offset);
    (raw_offset, scroll_offset, max_offset)
}

fn uniform_list_should_stop_scroll_propagation(
    handle: &UniformListScrollHandle,
    delta_y: Pixels,
) -> bool {
    if delta_y.is_zero() {
        return false;
    }

    let (raw_offset_after, _scroll_offset_after, max_offset) =
        uniform_list_vertical_scroll_metrics(handle);
    if max_offset <= px(0.0) {
        return false;
    }

    // This runs after the list's built-in wheel scroll listener, so reconstruct the pre-scroll
    // position before deciding whether to keep the event inside the dropdown.
    let raw_offset_before = raw_offset_after - delta_y;
    let scroll_offset_before = normalize_scroll_offset(raw_offset_before, max_offset);
    if delta_y < px(0.0) {
        scroll_offset_before < max_offset
    } else {
        scroll_offset_before > px(0.0)
    }
}

#[cfg(test)]
use crate::view::components::settings_dropdown_background;
use crate::view::components::{SettingsOptionLayout, settings_row_separator_color};

fn history_columns_settings_label(
    show_graph: bool,
    show_author: bool,
    show_date: bool,
    show_sha: bool,
) -> SharedString {
    let mut columns = Vec::new();
    if show_graph {
        columns.push("Graph");
    }
    if show_author {
        columns.push("Author");
    }
    if show_date {
        columns.push("Commit date");
    }
    if show_sha {
        columns.push("SHA");
    }

    if columns.is_empty() {
        "None".into()
    } else {
        columns.join(", ").into()
    }
}

fn hidden_refs_summary(
    settings: &gitcomet_state::model::HiddenRefSettings,
    presets: &[gitcomet_core::identity::HistoryRefPreset],
    fixed: &gitcomet_core::services::HistoryRefFilter,
) -> SharedString {
    match settings.hidden_count(presets, fixed) {
        0 if !settings.enabled => "Off".into(),
        0 => "None".into(),
        1 => "1 namespace".into(),
        count => format!("{count} namespaces").into(),
    }
}

pub(in crate::view) fn applied_git_executable_path(runtime: &GitRuntimeState) -> Option<PathBuf> {
    match &runtime.preference {
        GitExecutablePreference::SystemPath => None,
        GitExecutablePreference::Custom(path) => Some(path.clone()),
    }
}

fn git_executable_scope_note() -> String {
    format!(
        "Applies to the main {} browser window. Git-invoked command modes keep using git from System PATH. Helper tools such as gpg are resolved by Git from the app environment unless configured in Git.",
        crate::view::product_name()
    )
}

fn initial_external_editor_setting(
    ui_session: &session::UiSession,
) -> Option<ExternalCodeEditorSetting> {
    crate::external_editor::configured_setting_preference_override()
        .unwrap_or_else(|| ui_session.external_code_editor.clone())
}

impl SettingsWindowView {
    /// Re-resolves an automatic theme when the OS switches light and dark.
    fn follow_window_appearance(
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Subscription {
        let view = cx.weak_entity();
        let mut first = true;
        window.observe_window_appearance(move |window, app| {
            if first {
                first = false;
                return;
            }

            let _ = view.update(app, |this, cx| {
                if !this.theme_mode.is_automatic() {
                    return;
                }
                this.theme = this
                    .theme_mode
                    .resolve_theme(window.appearance())
                    .with_appearance(this.appearance_metrics);
                cx.notify();
            });
        })
    }

    fn observe_environment(window: &mut Window, cx: &mut gpui::Context<Self>) {
        crate::environment::track_window(window, cx);
        gitcomet_ui_kit::globals::subscribe::<crate::environment::Environment, _>(
            cx,
            |this, cx| {
                this.runtime_info.environment = crate::environment::published(cx).clone();
                cx.notify();
            },
        )
        .detach();
    }

    pub(in crate::view) fn new(window: &mut Window, cx: &mut gpui::Context<Self>) -> Self {
        Self::observe_environment(window, cx);
        window.set_window_title(&settings_window_title());

        let ui_session = crate::session_writes::load_for_window(cx);
        let ui_preferences = UiPreferences::for_window(&ui_session, cx);
        crate::session_ui::initialize_view_preferences(&ui_session, cx);
        let ui_scale = crate::session_ui::ui_scale(&ui_session, cx);
        let window_controls = crate::session_ui::window_controls(&ui_session, cx);
        let browser_open_target = ui_session
            .browser_open_target
            .as_deref()
            .and_then(crate::app::BrowserOpenTarget::from_key)
            .unwrap_or_default();
        let font_preferences = crate::session_ui::font_preferences(window, &ui_session, cx);
        let theme_mode = ui_preferences.appearance.theme_mode.clone();
        let date_time_format = ui_preferences.appearance.date_time_format;
        let timezone = ui_preferences.appearance.timezone;
        let show_timezone = ui_preferences.appearance.show_timezone;
        let change_tracking_view = ui_preferences.change_tracking.view;
        let file_list_layout = ui_preferences.file_lists.layout;
        let file_list_sort = ui_preferences.file_lists.sort;
        let terminal_preferences = ui_preferences.terminal.clone();
        let diff_scroll_sync = ui_preferences.diff.scroll_sync;
        let diff_content_mode = ui_preferences.diff.content_mode;
        let diff_whitespace_mode = ui_preferences.diff.whitespace_mode;
        let diff_case_mode = ui_preferences.diff.case_mode;
        let diff_engine = ui_preferences.diff.engine;
        let diff_view_mode = ui_preferences.diff.view_mode;
        let diff_reveal_whitespace_chars = ui_preferences.diff.reveal_whitespace_chars;
        let diff_word_wrap = ui_preferences.diff.word_wrap;
        let diff_tab_size = ui_preferences.diff.tab_size;
        let diff_show_line_numbers = ui_preferences.diff.show_line_numbers;
        let auto_save_file_edits = ui_preferences.file_editing.auto_save;
        let open_next_file_after_last_change =
            ui_preferences.staging.open_next_file_after_last_change;
        let commit_message_auto_wrap = ui_preferences.staging.commit_message_auto_wrap;
        let commit_message_limits = ui_preferences.staging.commit_message_limits;
        let remote_url_policy = ui_preferences.security.remote_url_policy;
        let remote_markdown_image_policy = ui_preferences.security.remote_markdown_images;
        let check_for_updates_on_startup = ui_preferences.security.check_for_updates_on_startup;
        let history_branch_names = ui_preferences.history.branch_names;
        let history_show_graph = ui_preferences.history.show_graph;
        let history_show_graph_gradient = ui_preferences.history.show_graph_gradient;
        let history_show_author = ui_preferences.history.show_author;
        let history_show_date = ui_preferences.history.show_date;
        let history_show_sha = ui_preferences.history.show_sha;
        let history_relative_dates = ui_preferences.history.relative_dates;
        let history_highlight_commit_chain = ui_preferences.history.highlight_commit_chain;
        let files_follow_selected_commit = ui_preferences.history.files_follow_selected_commit;
        let history_show_tags = ui_preferences.history.show_tags;
        let history_verify_commit_signatures = ui_preferences.history.verify_commit_signatures;
        let history_tag_fetch_mode = ui_preferences.history.tag_fetch_mode;
        let default_history_mode = ui_preferences.history.default_mode;
        let default_tag_type = ui_preferences.repository.default_tag_type;
        let git_activity_auto_open = ui_preferences.activity.auto_open;
        let prune_deleted_remote_branches_on_fetch = ui_preferences
            .remotes
            .prune_deleted_remote_branches_on_fetch;
        let auto_fetch = ui_preferences.remotes.auto_fetch;
        let large_file_settings = ui_preferences.large_files;
        let hidden_ref_settings = ui_preferences.history.hidden_ref_settings.clone();
        let sidebar_sections = ui_preferences.sidebar.clone();
        let external_editor_setting = initial_external_editor_setting(&ui_session);
        // Only the saved editor's entry is needed to render the summary row;
        // installed editors are detected once the row is expanded, see
        // `ensure_external_editor_options_loaded`.
        let external_editor_options: Arc<[crate::external_editor::ExternalEditorOption]> =
            crate::external_editor::external_editor_options_from_detected(
                external_editor_setting.as_ref(),
                Vec::new(),
            )
            .into();
        let (external_editor_custom_path_draft, external_editor_custom_arguments_draft) =
            match &external_editor_setting {
                Some(ExternalCodeEditorSetting::Custom {
                    executable,
                    arguments,
                }) => (
                    executable.display().to_string(),
                    arguments.clone().unwrap_or_default(),
                ),
                _ => (String::new(), String::new()),
            };
        let theme = theme_mode.resolve_theme(window.appearance());
        let mut runtime_info = SettingsRuntimeInfo::detect();
        runtime_info.environment = crate::environment::published(cx).clone();
        let git_executable_mode =
            GitExecutableMode::from_preference(&runtime_info.git.runtime.preference);
        let git_custom_path_draft = match &runtime_info.git.runtime.preference {
            GitExecutablePreference::Custom(path) if !path.as_os_str().is_empty() => {
                path.display().to_string()
            }
            _ => String::new(),
        };

        let activation_subscription = cx.observe_window_activation(window, |this, window, cx| {
            crate::window_focus::reset_on_deactivation(window, cx);
            if window.is_window_active() {
                this.load_workspace_repositories(cx);
            }
        });
        let appearance_subscription = Self::follow_window_appearance(window, cx);

        let terminal_external_program_input = cx.new(|cx| {
            let mut input = components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "wezterm".into(),
                    ..Default::default()
                },
                cx,
            );
            input.set_text(terminal_preferences.external_terminal_program.clone(), cx);
            input
        });

        let terminal_external_args_input = cx.new(|cx| {
            let mut input = components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "One argument per line".into(),
                    multiline: true,
                    ..Default::default()
                },
                cx,
            );
            input.set_line_height(Some(px(20.0)), cx);
            input.set_text(terminal_preferences.external_args_multiline(), cx);
            input
        });

        let git_executable_input = components::TextInput::single_line("/path/to/git", cx);
        git_executable_input.update(cx, |input, cx| {
            input.set_text(git_custom_path_draft.clone(), cx);
        });
        let git_executable_input_subscription =
            cx.observe(&git_executable_input, |this, input, cx| {
                let enter_pressed = input.update(cx, |input, _| input.take_enter_pressed());
                let next = input.read(cx).text().to_string();
                if this.git_custom_path_draft != next {
                    this.git_custom_path_draft = next;
                    cx.notify();
                }
                if enter_pressed && this.git_executable_mode == GitExecutableMode::Custom {
                    this.apply_git_executable_settings(cx);
                }
            });

        let workspace_name_input = components::TextInput::single_line("Automatic name", cx);
        let workspace_name_input_subscription =
            cx.observe(&workspace_name_input, |this, input, cx| {
                let enter_pressed = input.update(cx, |input, _| input.take_enter_pressed());
                let next = input.read(cx).text().to_string();
                if this.workspace_name_draft != next {
                    this.workspace_name_draft = next;
                    cx.notify();
                }
                if enter_pressed {
                    this.commit_workspace_name(cx);
                }
            });
        let workspaces_observer = Self::observe_workspaces(cx);

        ExternalTool::initialize(&ui_session, cx);
        let external_editor_custom_path_input = Self::tool_input(
            "/path/to/editor",
            external_editor_custom_path_draft.clone(),
            cx,
        );
        let external_editor_custom_arguments_input = Self::tool_input(
            "--reuse-window {path}",
            external_editor_custom_arguments_draft.clone(),
            cx,
        );
        let external_editor_custom_path_input_subscription =
            cx.observe(&external_editor_custom_path_input, |this, input, cx| {
                let next = input.read(cx).text().to_string();
                if this.external_editor_custom_path_draft == next {
                    return;
                }
                this.external_editor_custom_path_draft = next;
                if this.external_editor_is_custom() {
                    this.persist_external_editor_from_custom_drafts(cx);
                }
                cx.notify();
            });
        let search_input = layout::search_input(cx);
        let search_input_subscription = cx.observe(&search_input, |this, input, cx| {
            let next = input.read(cx).text().to_string();
            this.set_search_query(next, cx);
        });

        let external_editor_custom_arguments_input_subscription = cx.observe(
            &external_editor_custom_arguments_input,
            |this, input, cx| {
                let next = input.read(cx).text().to_string();
                if this.external_editor_custom_arguments_draft == next {
                    return;
                }
                this.external_editor_custom_arguments_draft = next;
                if this.external_editor_is_custom() {
                    this.persist_external_editor_from_custom_drafts(cx);
                }
                cx.notify();
            },
        );

        let appearance_metrics = crate::appearance::current(cx);
        let font_size_inputs = FontRole::ALL.map(|role| {
            cx.new(|cx| {
                let mut input =
                    components::TextInput::new(components::TextInputOptions::default(), cx);
                input.set_text(appearance_metrics.size(role).to_string(), cx);
                input
            })
        });
        let font_size_subscriptions = FontRole::ALL
            .into_iter()
            .map(|role| {
                cx.observe(&font_size_inputs[role.index()], move |this, input, cx| {
                    let text = input.read(cx).text().to_string();
                    if let Ok(value) = text.trim().parse::<u32>()
                        && role.range().contains(&value)
                    {
                        this.set_font_size(role, value, cx);
                    }
                })
            })
            .collect();

        let ([commit_summary_warning_input, commit_line_limit_input], commit_limit_subscriptions) =
            Self::commit_limit_inputs(commit_message_limits, window, cx);

        let auto_fetch_interval_input = cx.new(|cx| {
            let mut input = components::TextInput::new(components::TextInputOptions::default(), cx);
            input.set_submit_on_enter(true);
            input.set_text(auto_fetch.interval.minutes().to_string(), cx);
            input
        });
        let interval_focus = auto_fetch_interval_input.read(cx).focus_handle();
        let hidden_ref_prefix_input = cx.new(|cx| {
            let mut input = components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "refs/review".into(),
                    ..Default::default()
                },
                cx,
            );
            input.set_submit_on_enter(true);
            input
        });
        // Enter adds the rule and Escape drops the draft; typing never applies
        // anything, since each change restarts every all-branches walk.
        let hidden_ref_prefix_subscriptions =
            vec![cx.observe(&hidden_ref_prefix_input, |this, input, cx| {
                let (enter, escape) = input.update(cx, |input, _| {
                    (input.take_enter_pressed(), input.take_escape_pressed())
                });
                if enter {
                    this.add_hidden_ref_prefix(cx);
                } else if escape {
                    this.clear_hidden_ref_prefix_input(cx);
                }
            })];
        let auto_fetch_interval_subscriptions = vec![
            cx.observe(&auto_fetch_interval_input, |this, input, cx| {
                let (enter, escape) = input.update(cx, |input, _| {
                    (input.take_enter_pressed(), input.take_escape_pressed())
                });
                if enter {
                    this.commit_auto_fetch_interval(cx);
                } else if escape {
                    this.reset_auto_fetch_interval_input(cx);
                }
            }),
            cx.on_blur(&interval_focus, window, |_this, window, cx| {
                cx.defer_in(window, |this, _window, cx| {
                    this.commit_auto_fetch_interval(cx);
                });
            }),
        ];

        let selected_workspace = crate::workspaces::active_workspace_id(cx)
            .or_else(|| crate::workspaces::with_workspaces(cx, |all| all.first().map(|ws| ws.id)));
        let workspace_name_draft = selected_workspace
            .and_then(|id| crate::workspaces::with_workspace(cx, id, |ws| ws.custom_name.clone()))
            .flatten()
            .unwrap_or_default();
        workspace_name_input.update(cx, |input, cx| {
            input.set_text(workspace_name_draft.clone(), cx);
        });
        let closing_view = cx.weak_entity();
        let probe_window = window.window_handle().window_id();
        let large_file_tools_window_closed = cx.on_window_closed(move |cx, closed| {
            if closed == probe_window {
                let _ = closing_view.update(cx, |view, _| {
                    view.large_file_tools_closed = true;
                    view.large_file_tools_cancellation.cancel();
                    view.large_file_tools_probe = None;
                });
            }
        });
        Self {
            toast_host: cx.new(|cx| ToastHost::for_window(window, cx)),
            extension_window: extension_host::SettingsExtensions::new(window, theme, cx),
            window_gates: super::window_gates::WindowGates::new(cx),
            extension_dialog: None,
            extension_notice: None,
            theme_mode,
            appearance_metrics,
            font_size_inputs,
            _font_size_subscriptions: font_size_subscriptions,
            theme: theme.with_appearance(appearance_metrics),
            ui_scale_percent: ui_scale.percent,
            default_ui_scale_percent: ui_scale.percent,
            window_controls_mode: window_controls.mode,
            browser_open_target,
            ui_font_family: font_preferences.ui_font_family,
            editor_font_family: font_preferences.editor_font_family,
            use_font_ligatures: font_preferences.use_font_ligatures,
            font_pickers: fallback_fonts::FontPickers::new(window, cx),
            external_editor_options,
            external_editor_options_state: ExternalEditorOptionsState::NotLoaded,
            settings_window_scroll: ScrollHandle::default(),
            ui_font_scroll: UniformListScrollHandle::default(),
            editor_font_scroll: UniformListScrollHandle::default(),
            external_editor_scroll: UniformListScrollHandle::default(),
            date_format_scroll: UniformListScrollHandle::default(),
            timezone_scroll: UniformListScrollHandle::default(),
            change_tracking_scroll: UniformListScrollHandle::default(),
            file_list_layout_scroll: UniformListScrollHandle::default(),
            file_list_sort_scroll: UniformListScrollHandle::default(),
            diff_content_mode_scroll: UniformListScrollHandle::default(),
            diff_scroll_sync_scroll: UniformListScrollHandle::default(),
            diff_tab_size_scroll: UniformListScrollHandle::default(),
            diff_view_mode_scroll: UniformListScrollHandle::default(),
            remote_protocols_scroll: UniformListScrollHandle::default(),
            remote_markdown_images_scroll: UniformListScrollHandle::default(),
            date_time_format,
            timezone,
            show_timezone,
            show_repo_tab_close_button: ui_preferences.appearance.show_repo_tab_close_button,
            group_worktree_tabs: ui_preferences.appearance.group_worktree_tabs,
            change_tracking_view,
            file_list_layout,
            file_list_sort,
            terminal_preferences,
            terminal_external_program_input,
            terminal_external_args_input,
            terminal_status: None,
            diff_content_mode,
            diff_whitespace_mode,
            diff_case_mode,
            diff_engine,
            diff_view_mode,
            diff_reveal_whitespace_chars,
            diff_word_wrap,
            diff_tab_size,
            diff_show_line_numbers,
            auto_save_file_edits,
            open_next_file_after_last_change,
            commit_message_auto_wrap,
            commit_message_limits,
            commit_summary_warning_input,
            commit_line_limit_input,
            commit_limit_error: None,
            _commit_limit_subscriptions: commit_limit_subscriptions,
            remote_url_policy,
            remote_markdown_image_policy,
            check_for_updates_on_startup,
            diff_scroll_sync,
            history_branch_names,
            history_show_graph,
            history_show_graph_gradient,
            history_show_author,
            history_show_date,
            history_show_sha,
            history_relative_dates,
            history_highlight_commit_chain,
            files_follow_selected_commit,
            history_show_tags,
            history_verify_commit_signatures,
            history_tag_fetch_mode,
            default_history_mode,
            default_tag_type,
            git_activity_auto_open,
            prune_deleted_remote_branches_on_fetch,
            pull_fetch_scope: ui_preferences.remotes.pull_fetch_scope,
            proxy: proxy_editor::ProxyEditor::global(cx),
            auto_fetch,
            auto_fetch_interval_input,
            auto_fetch_interval_error: None,
            _auto_fetch_interval_subscriptions: auto_fetch_interval_subscriptions,
            large_file_settings,
            hidden_ref_settings,
            fixed_hidden_refs: fixed_hidden_refs(),
            hidden_ref_prefix_input,
            hidden_ref_prefix_error: None,
            _hidden_ref_prefix_subscriptions: hidden_ref_prefix_subscriptions,
            recommend_repo_maintenance: ui_preferences.maintenance.recommend,
            follow_submodule_pointers: ui_preferences.submodules.follow_pointers,
            sidebar_sections,
            current_view: SettingsView::Root,
            selected_category: SettingsCategory::General,
            extension_pages: extension_pages::extension_pages(cx),
            extension_page: None,
            search_query: String::new(),
            search_input,
            nav_scroll: ScrollHandle::default(),
            open_source_licenses_scroll: UniformListScrollHandle::default(),
            runtime_info,
            environment_value_inputs: FxHashMap::default(),
            signing_tools_probe: None,
            signing_tools_cancellation: Default::default(),
            large_file_tools_probe: None,
            large_file_tools_closed: false,
            _large_file_tools_window_closed: large_file_tools_window_closed,
            large_file_tools_cancellation: Default::default(),
            git_executable_mode,
            git_custom_path_draft,
            git_executable_input,
            external_editor_setting,
            external_editor_draft: Default::default(),
            external_diff: Self::external_tool_input(ExternalTool::Diff, cx),
            external_merge: Self::external_tool_input(ExternalTool::Merge, cx),
            external_editor_custom_path_draft,
            external_editor_custom_arguments_draft,
            external_editor_custom_path_input,
            external_editor_custom_arguments_input,
            expanded_section: None,
            title_bar: Default::default(),
            _git_executable_input_subscription: git_executable_input_subscription,
            _external_editor_custom_path_input_subscription:
                external_editor_custom_path_input_subscription,
            _external_editor_custom_arguments_input_subscription:
                external_editor_custom_arguments_input_subscription,
            _appearance_subscription: appearance_subscription,
            _activation_subscription: activation_subscription,
            _search_input_subscription: search_input_subscription,
            _workspace_name_input_subscription: workspace_name_input_subscription,
            _workspaces_observer: workspaces_observer,
            selected_workspace,
            workspace_name_draft,
            workspace_name_input,
            tab_group_editor: None,
            workspace_delete_confirm: None,
            #[cfg(test)]
            overflow_probe: false,
            #[cfg(test)]
            external_editor_browse_notify_count: 0,
        }
    }

    fn set_search_query(&mut self, next: String, cx: &mut gpui::Context<Self>) {
        if self.search_query == next {
            return;
        }
        self.search_query = next;
        if let Some((index, _)) = &self.extension_page
            && !extension_pages::page_matches_query(
                &self.extension_pages[*index].1,
                &self.search_query,
            )
        {
            self.extension_page = None;
        }
        // Keep the visible page in the filtered set: if the current
        // category no longer matches, jump to the first one that does.
        if self.extension_page.is_none()
            && !self.selected_category.matches_query(&self.search_query)
            && let Some(first) = SettingsCategory::ALL
                .iter()
                .copied()
                .find(|category| category.matches_query(&self.search_query))
        {
            self.selected_category = first;
            self.load_workspace_repositories(cx);
            self.expanded_section = None;
            if first == SettingsCategory::Environment {
                crate::environment::request_refresh(cx);
            }
        }
        cx.notify();
    }

    fn commit_limit_inputs(
        commit_message_limits: CommitMessageLimits,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> ([Entity<components::TextInput>; 2], Vec<gpui::Subscription>) {
        let inputs = [
            commit_message_limits.summary_warning,
            commit_message_limits.line_limit,
        ]
        .map(|value| {
            let input = components::TextInput::single_line("", cx);
            input.update(cx, |input, cx| input.set_text(value.to_string(), cx));
            input
        });
        let mut subscriptions = Vec::new();
        for input in &inputs {
            let focus = input.read(cx).focus_handle();
            subscriptions.push(cx.observe(input, |this, input, cx| {
                let (enter, escape) = input.update(cx, |input, _| {
                    (input.take_enter_pressed(), input.take_escape_pressed())
                });
                if enter {
                    this.apply_commit_limits(cx);
                } else if escape {
                    this.reset_commit_limit_inputs(cx);
                }
            }));
            subscriptions.push(cx.on_blur(&focus, window, |_, window, cx| {
                cx.defer_in(window, |this, _, cx| this.apply_commit_limits(cx));
            }));
        }
        (inputs, subscriptions)
    }

    fn observe_workspaces(cx: &mut gpui::Context<Self>) -> gpui::Subscription {
        gitcomet_ui_kit::globals::subscribe::<repository_names::RepositoryNames, _>(
            cx,
            |this, cx| {
                if this.selected_category == SettingsCategory::Workspaces {
                    cx.notify();
                }
            },
        )
        .detach();
        gitcomet_ui_kit::globals::subscribe::<crate::workspaces::WorkspaceManager, _>(
            cx,
            |this, cx| {
                this.reconcile_selected_workspace(cx);
                if this.selected_category == SettingsCategory::Workspaces
                    && let Some(workspace) = this
                        .selected_workspace
                        .and_then(|id| crate::workspaces::workspace(cx, id))
                {
                    repository_names::request_unseen(workspace.repositories.iter(), cx);
                }
                cx.notify();
            },
        )
    }

    fn select_category(&mut self, category: SettingsCategory, cx: &mut gpui::Context<Self>) {
        if category == SettingsCategory::Environment {
            crate::environment::request_refresh(cx);
        }
        if self.selected_category == category && self.extension_page.is_none() {
            return;
        }
        self.extension_page = None;
        self.selected_category = category;
        self.tab_group_editor = None;
        self.load_workspace_repositories(cx);
        if category == SettingsCategory::GitExecutable {
            super::runtime_probe::request(cx, true);
        }
        // Collapse any expanded row so the new page starts clean, and scroll
        // the content pane back to the top.
        self.set_expanded_section(None, cx);
        self.settings_window_scroll
            .set_offset(gpui::point(px(0.0), px(0.0)));
        cx.notify();
    }

    fn toggle_section(&mut self, section: SettingsSection, cx: &mut gpui::Context<Self>) {
        let next = if self.expanded_section == Some(section) {
            None
        } else {
            Some(section)
        };
        self.set_expanded_section(next, cx);
    }

    fn set_expanded_section(
        &mut self,
        section: Option<SettingsSection>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.expanded_section == section {
            return;
        }
        self.expanded_section = section;
        if section == Some(SettingsSection::ExternalCodeEditor) {
            self.ensure_external_editor_options_loaded(cx);
        }
        cx.notify();
    }

    /// Whether the External code editor dropdown is still waiting for the
    /// installed-editor scan; it shows a static placeholder meanwhile.
    pub(super) fn external_editor_options_loading(&self) -> bool {
        !matches!(
            self.external_editor_options_state,
            ExternalEditorOptionsState::Loaded
        )
    }

    /// Start the installed-editor scan the first time the dropdown needs it.
    /// The scan runs on a background thread, and the option list is rebuilt
    /// against the setting current at completion, so a change made in the
    /// meantime is not clobbered.
    fn ensure_external_editor_options_loaded(&mut self, cx: &mut gpui::Context<Self>) {
        if !matches!(
            self.external_editor_options_state,
            ExternalEditorOptionsState::NotLoaded
        ) {
            return;
        }
        // The deterministic runtime (tests) has no background thread to wait
        // for, so the list is complete by the time the expanded row draws.
        if !crate::ui_runtime::current().uses_background_compute() {
            let detected = crate::external_editor::detect_external_editors();
            self.apply_detected_external_editors(detected, cx);
            return;
        }
        let task = crate::ui_runtime::run_background_compute(
            cx,
            crate::external_editor::detect_external_editors,
            |this, cx, detected| this.apply_detected_external_editors(detected, cx),
        );
        self.external_editor_options_state = ExternalEditorOptionsState::Loading { _task: task };
    }

    fn apply_detected_external_editors(
        &mut self,
        detected: Vec<crate::external_editor::DetectedExternalEditor>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.external_editor_options =
            crate::external_editor::external_editor_options_from_detected(
                self.external_editor_setting.as_ref(),
                detected,
            )
            .into();
        self.external_editor_options_state = ExternalEditorOptionsState::Loaded;
        cx.notify();
    }
}

mod appearance;
mod cards;
pub(crate) mod close_guards;
mod extension_host;
mod extension_pages;
mod fallback_fonts;
#[cfg(target_os = "windows")]
mod graphics_renderer;
mod layout;
mod prefs;
pub(crate) mod proxy_editor;
mod render;
pub(crate) mod repository;
mod rows;
mod runtime;
mod tab_groups;
mod theme_grid;
mod workspaces;

use runtime::*;

#[cfg(test)]
mod tests;
