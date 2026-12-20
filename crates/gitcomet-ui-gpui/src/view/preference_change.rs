//! What the settings window asks every main window to apply. The settings
//! window sends these values instead of calling into the root view.

use super::{
    ChangeTrackingView, DefaultTagType, DiffCaseMode, DiffContentMode, DiffScrollSync,
    DiffViewMode, DiffWhitespaceMode, FileListLayout, HistoryBranchNamesMode,
    RemoteMarkdownImagePolicy, RemoteUrlPolicy, TerminalPreferences, ThemeMode, components,
};
use crate::view::date_time::{DateTimeFormat, Timezone};

/// A preference change, or a settings-driven refresh, for one main window.
#[derive(Clone, Debug)]
pub(in crate::view) enum PreferenceChange {
    Terminal(TerminalPreferences),
    Toast(components::ToastKind, String),
    ThemeMode(ThemeMode),
    /// Font roles or sizes changed in the shared appearance.
    Fonts,
    DateTimeFormat(DateTimeFormat),
    Timezone(Timezone),
    ShowTimezone(bool),
    ShowRepoTabCloseButton(bool),
    GroupWorktreeTabs,
    ChangeTrackingView(ChangeTrackingView),
    FileListLayout(FileListLayout),
    FileListSort(crate::view::rows::CommitFileSort),
    DiffScrollSync(DiffScrollSync),
    DiffContentMode(DiffContentMode),
    DiffWhitespaceMode(DiffWhitespaceMode),
    DiffCaseMode(DiffCaseMode),
    DiffViewMode(DiffViewMode),
    DiffEngine(gitcomet_core::diff_engine::DiffEngine),
    DiffRevealWhitespaceChars(bool),
    DiffWordWrap(bool),
    DiffTabSize(u8),
    DiffShowLineNumbers(bool),
    AutoSaveFileEdits(bool),
    OpenNextFileAfterLastChange(bool),
    CommitMessageAutoWrap(bool),
    CommitMessageLimits(super::preferences::CommitMessageLimits),
    RemoteMarkdownImagePolicy(RemoteMarkdownImagePolicy),
    RemoteUrlPolicy(RemoteUrlPolicy),
    CheckForUpdatesOnStartup(bool),
    HistoryBranchNames(HistoryBranchNamesMode),
    HistoryColumns {
        graph: bool,
        author: bool,
        date: bool,
        sha: bool,
    },
    HistoryHighlightCommitChain(bool),
    HistoryShowGraphGradient(bool),
    FilesFollowSelectedCommit(bool),
    HistoryRelativeDates(bool),
    HistoryTags {
        show: bool,
        fetch_mode: gitcomet_state::model::GitLogTagFetchMode,
    },
    VerifyCommitSignatures(bool),
    DefaultHistoryMode(gitcomet_core::domain::HistoryMode),
    DefaultTagType(DefaultTagType),
    LargeFileSettings(gitcomet_state::model::LargeFileSettings),
    HiddenRefSettings(gitcomet_state::model::HiddenRefSettings),
    RemotePrune(bool),
    PullFetchScope(gitcomet_core::services::PullFetchScope),
    AutoFetch(gitcomet_state::model::AutoFetchSettings),
    MaintenanceRecommendations(bool),
    SubmoduleSettings(gitcomet_state::model::SubmoduleSettings),
    /// The sidebar's hidden sections and section order, in every repository.
    SidebarSections,
    GitActivityAutoOpen(gitcomet_state::model::GitActivityAutoOpen),
    ResetHistoryColumnWidths,
    /// A new Git executable was probed; the window's signing probe restarts.
    GitRuntime(gitcomet_core::process::GitRuntimeState),
    LargeFileTools(super::large_file_tools_probe::LargeFileToolsPublication),
}
