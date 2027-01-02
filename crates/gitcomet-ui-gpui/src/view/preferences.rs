pub(in crate::view) mod patch;

use super::branch_sidebar::worktree_sort::WorktreeSort;
use super::panes::diff::merge::{Borders, MergeLayout};
use super::*;
use gitcomet_core::domain::HistoryMode;
use gitcomet_state::model::GitLogTagFetchMode;

/// The changed-file lists' default layout and sort, for lists built where
/// the preferences are not passed in: a list an extension opens starts from
/// them. Set from the preferences and on every change to them.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct FileListDefaults {
    pub(in crate::view) layout: FileListLayout,
    pub(in crate::view) sort: crate::view::rows::CommitFileSort,
}
gitcomet_ui_kit::global_state!(FileListDefaults);

impl FileListDefaults {
    pub(in crate::view) fn current(cx: &App) -> Self {
        cx.try_read_global::<Self>().copied().unwrap_or_default()
    }
    pub(in crate::view) fn set(
        layout: FileListLayout,
        sort: crate::view::rows::CommitFileSort,
        cx: &mut App,
    ) {
        gitcomet_ui_kit::globals::set(cx, Self { layout, sort });
    }
}

/// Window geometry and pane state restored at startup.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct WindowPreferences {
    pub(super) width: Option<u32>,
    pub(super) height: Option<u32>,
    pub(super) sidebar_width: Option<u32>,
    pub(super) details_width: Option<u32>,
    pub(super) sidebar_collapsed: bool,
    pub(super) diff_placement: DiffPlacement,
    /// Design units.
    pub(super) history_split_height: Option<u32>,
    pub(super) external_diff_window: Option<session::PortableWindowPlacement>,
}

impl From<&session::UiSession> for WindowPreferences {
    fn from(session: &session::UiSession) -> Self {
        Self {
            width: session.window_width,
            height: session.window_height,
            sidebar_width: session.sidebar_width,
            details_width: session.details_width,
            sidebar_collapsed: session.sidebar_collapsed.unwrap_or(false),
            diff_placement: session
                .diff_placement
                .as_deref()
                .and_then(DiffPlacement::from_key)
                .unwrap_or_default(),
            history_split_height: session.history_split_height,
            external_diff_window: session.external_diff_window.clone(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct AppearancePreferences {
    pub(super) metrics: crate::appearance::Appearance,
    pub(super) theme_mode: ThemeMode,
    pub(super) ui_scale_percent: u32,
    pub(super) date_time_format: DateTimeFormat,
    pub(super) timezone: Timezone,
    pub(super) show_timezone: bool,
    /// Hovered repository tabs show a close button. Middle-click and the
    /// tab's context menu close a tab either way.
    pub(super) show_repo_tab_close_button: bool,
    pub(super) group_worktree_tabs: bool,
}

impl Default for AppearancePreferences {
    fn default() -> Self {
        Self {
            // What a fresh session resolves to, not the neutral baseline.
            metrics: crate::appearance::Appearance {
                density: crate::appearance::UiDensity::PREFERENCE_DEFAULT,
                ..crate::appearance::Appearance::default()
            },
            theme_mode: ThemeMode::default(),
            ui_scale_percent: 100,
            date_time_format: DateTimeFormat::YmdHm,
            timezone: Timezone::default(),
            show_timezone: true,
            show_repo_tab_close_button: true,
            group_worktree_tabs: true,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct ChangeTrackingPreferences {
    pub(super) view: ChangeTrackingView,
    pub(super) height: Option<u32>,
    pub(super) untracked_height: Option<u32>,
}

/// Defaults for every changed-file list. Kept out of
/// [`ChangeTrackingPreferences`], which is about untracked grouping alone.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct FileListPreferences {
    pub(super) layout: FileListLayout,
    pub(super) sort: crate::view::rows::CommitFileSort,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct DiffPreferences {
    pub(super) scroll_sync: DiffScrollSync,
    pub(super) content_mode: DiffContentMode,
    /// Every file of the list stacked in one stream, not one at a time.
    pub(super) stream: bool,
    pub(super) whitespace_mode: DiffWhitespaceMode,
    pub(super) case_mode: DiffCaseMode,
    pub(super) engine: DiffEngine,
    pub(super) view_mode: DiffViewMode,
    pub(super) annotate_enabled: bool,
    pub(super) reveal_whitespace_chars: bool,
    pub(super) word_wrap: bool,
    /// Columns a tab advances to, unless the file or its attributes say.
    pub(super) tab_size: u8,
    pub(super) show_line_numbers: bool,
}

impl Default for DiffPreferences {
    fn default() -> Self {
        Self {
            scroll_sync: DiffScrollSync::default(),
            content_mode: DiffContentMode::default(),
            stream: false,
            whitespace_mode: DiffWhitespaceMode::default(),
            case_mode: DiffCaseMode::default(),
            engine: DiffEngine::default(),
            view_mode: DiffViewMode::Split,
            annotate_enabled: false,
            reveal_whitespace_chars: false,
            word_wrap: false,
            tab_size: crate::view::tab_width::DEFAULT_TAB_WIDTH,
            show_line_numbers: true,
        }
    }
}

impl DiffPreferences {
    pub(super) fn from_ui_session(session: &session::UiSession) -> Self {
        Self {
            scroll_sync: session
                .diff_scroll_sync
                .as_deref()
                .and_then(DiffScrollSync::from_key)
                .unwrap_or_default(),
            content_mode: session
                .diff_content_mode
                .as_deref()
                .and_then(DiffContentMode::from_key)
                .unwrap_or_default(),
            stream: session.diff_stream.unwrap_or(false),
            whitespace_mode: session
                .diff_whitespace_mode
                .as_deref()
                .and_then(DiffWhitespaceMode::from_key)
                .unwrap_or_default(),
            case_mode: session
                .diff_case_mode
                .as_deref()
                .and_then(DiffCaseMode::from_key)
                .unwrap_or_default(),
            engine: session
                .diff_engine
                .as_deref()
                .and_then(DiffEngine::from_key)
                .unwrap_or_default(),
            view_mode: session
                .diff_view_mode
                .as_deref()
                .and_then(DiffViewMode::from_key)
                .unwrap_or(DiffViewMode::Split),
            annotate_enabled: session.annotate_enabled.unwrap_or(false),
            reveal_whitespace_chars: session.diff_reveal_whitespace_chars.unwrap_or(false),
            word_wrap: session.diff_word_wrap.unwrap_or(false),
            tab_size: session
                .diff_tab_size
                .filter(|size| (1..=crate::view::tab_width::MAX_TAB_WIDTH).contains(size))
                .unwrap_or(crate::view::tab_width::DEFAULT_TAB_WIDTH),
            show_line_numbers: session.diff_show_line_numbers.unwrap_or(true),
        }
    }

    /// What the diff viewer leaves out when it compares, as these settings say.
    pub(super) fn comparison(&self) -> DiffComparison {
        DiffComparison {
            whitespace: self.whitespace_mode,
            case: self.case_mode,
        }
    }
}

/// Whether rendered Markdown may turn repository-controlled HTTP(S) image
/// sources into network requests.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum RemoteMarkdownImagePolicy {
    /// Preserve the historical behavior: remote pictures load as soon as the
    /// rendered preview asks for them.
    #[default]
    AlwaysLoad,
    /// Keep remote pictures inert until the user approves their URL in the
    /// current preview target.
    AskBeforeLoading,
    /// Never make a request for a remote Markdown picture.
    NeverLoad,
}

impl RemoteMarkdownImagePolicy {
    pub(super) const fn key(self) -> &'static str {
        match self {
            Self::AlwaysLoad => "always",
            Self::AskBeforeLoading => "ask",
            Self::NeverLoad => "never",
        }
    }

    pub(super) fn from_key(raw: &str) -> Option<Self> {
        match raw {
            "always" => Some(Self::AlwaysLoad),
            "ask" => Some(Self::AskBeforeLoading),
            "never" => Some(Self::NeverLoad),
            _ => None,
        }
    }

    pub(super) const fn settings_label(self) -> &'static str {
        match self {
            Self::AlwaysLoad => "Always load",
            Self::AskBeforeLoading => "Ask before loading",
            Self::NeverLoad => "Never load",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct SecurityPreferences {
    pub(super) remote_markdown_images: RemoteMarkdownImagePolicy,
    pub(super) remote_url_policy: RemoteUrlPolicy,
    pub(super) check_for_updates_on_startup: bool,
}

impl Default for SecurityPreferences {
    fn default() -> Self {
        Self {
            remote_markdown_images: RemoteMarkdownImagePolicy::AlwaysLoad,
            remote_url_policy: RemoteUrlPolicy::default(),
            check_for_updates_on_startup: true,
        }
    }
}

/// What the merge tool remembers about how it is shown.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct MergeToolPreferences {
    /// Go on to the next open conflict once one is decided.
    pub(super) auto_advance: bool,
    /// Show line numbers beside every text.
    pub(super) show_line_numbers: bool,
    /// Show the base in a pane of its own.
    pub(super) show_base: bool,
    /// How to arrange the texts. `None` does what fits the window.
    pub(super) layout: Option<MergeLayout>,
    /// Hide the lines that no side changed.
    pub(super) collapse_unchanged: bool,
    /// Where the borders between the texts are.
    pub(super) borders: Borders,
}

impl Default for MergeToolPreferences {
    fn default() -> Self {
        Self {
            auto_advance: true,
            show_line_numbers: true,
            show_base: false,
            layout: None,
            collapse_unchanged: false,
            borders: Borders::default(),
        }
    }
}

impl MergeToolPreferences {
    fn from_ui_session(session: &session::UiSession) -> Self {
        let defaults = Self::default();
        let layout = session.mergetool_layout.as_deref();
        let borders = session.mergetool_borders.as_ref();
        Self {
            auto_advance: session
                .mergetool_auto_advance
                .unwrap_or(defaults.auto_advance),
            show_line_numbers: session
                .mergetool_show_line_numbers
                .unwrap_or(defaults.show_line_numbers),
            show_base: session.mergetool_show_base.unwrap_or(defaults.show_base),
            layout: layout.and_then(MergeLayout::from_key),
            collapse_unchanged: session
                .mergetool_collapse_unchanged
                .unwrap_or(defaults.collapse_unchanged),
            borders: borders.map(Borders::remembered).unwrap_or_default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum HistoryBranchNamesMode {
    #[default]
    SeparateColumn,
    Inline,
}

impl HistoryBranchNamesMode {
    pub(super) const fn key(self) -> &'static str {
        match self {
            Self::SeparateColumn => "separate_column",
            Self::Inline => "inline",
        }
    }

    pub(super) fn from_key(raw: &str) -> Option<Self> {
        match raw {
            "separate_column" => Some(Self::SeparateColumn),
            "inline" => Some(Self::Inline),
            _ => None,
        }
    }

    pub(super) const fn settings_label(self) -> &'static str {
        match self {
            Self::SeparateColumn => "Separate column",
            Self::Inline => "Inline with commit message",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct HistoryPreferences {
    pub(super) branch_names: HistoryBranchNamesMode,
    pub(super) show_graph: bool,
    pub(super) show_graph_gradient: bool,
    pub(super) show_author: bool,
    pub(super) show_date: bool,
    pub(super) show_sha: bool,
    pub(super) relative_dates: bool,
    pub(super) highlight_commit_chain: bool,
    /// The Files tab browses whichever history row is selected.
    pub(super) files_follow_selected_commit: bool,
    pub(super) show_tags: bool,
    pub(super) verify_commit_signatures: bool,
    pub(super) tag_fetch_mode: GitLogTagFetchMode,
    pub(super) default_mode: HistoryMode,
    pub(super) hidden_ref_settings: gitcomet_state::model::HiddenRefSettings,
}

impl Default for HistoryPreferences {
    fn default() -> Self {
        Self {
            branch_names: HistoryBranchNamesMode::default(),
            show_graph: true,
            show_graph_gradient: true,
            show_author: true,
            show_date: true,
            show_sha: false,
            relative_dates: true,
            highlight_commit_chain: true,
            files_follow_selected_commit: true,
            show_tags: true,
            verify_commit_signatures: false,
            tag_fetch_mode: GitLogTagFetchMode::default(),
            default_mode: HistoryMode::default(),
            hidden_ref_settings: Default::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct CommitMessageLimits {
    pub(super) summary_warning: usize,
    pub(super) line_limit: usize,
}

impl CommitMessageLimits {
    pub(super) fn new(summary_warning: usize, line_limit: usize) -> Option<Self> {
        (summary_warning > 0 && summary_warning <= line_limit).then_some(Self {
            summary_warning,
            line_limit,
        })
    }

    fn from_session(session: &session::UiSession) -> Self {
        let defaults = Self::default();
        Self::new(
            session
                .commit_summary_warning
                .unwrap_or(defaults.summary_warning),
            session.commit_line_limit.unwrap_or(defaults.line_limit),
        )
        .unwrap_or_default()
    }
}

impl Default for CommitMessageLimits {
    fn default() -> Self {
        Self {
            summary_warning: gitcomet_core::commit_message::SUMMARY_SOFT_LIMIT,
            line_limit: gitcomet_core::commit_message::LINE_LIMIT,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct StagingPreferences {
    /// Open the next file once the open one has no changes left in its list.
    pub(super) open_next_file_after_last_change: bool,
    pub(super) commit_message_limits: CommitMessageLimits,
    pub(super) commit_message_auto_wrap: bool,
}

impl Default for StagingPreferences {
    fn default() -> Self {
        Self {
            open_next_file_after_last_change: true,
            commit_message_limits: CommitMessageLimits::default(),
            commit_message_auto_wrap: true,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct FileEditingPreferences {
    pub(super) auto_save: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct RepositoryPreferences {
    pub(super) default_tag_type: DefaultTagType,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct RemotePreferences {
    pub(super) prune_deleted_remote_branches_on_fetch: bool,
    pub(super) auto_fetch: gitcomet_state::model::AutoFetchSettings,
    pub(super) pull_fetch_scope: gitcomet_core::services::PullFetchScope,
}

impl Default for RemotePreferences {
    fn default() -> Self {
        Self {
            prune_deleted_remote_branches_on_fetch: true,
            auto_fetch: Default::default(),
            pull_fetch_scope: gitcomet_core::services::PullFetchScope::UpstreamBranch,
        }
    }
}

impl RemotePreferences {
    pub(super) fn store_settings(&self) -> gitcomet_state::model::RemoteSettings {
        gitcomet_state::model::RemoteSettings {
            prune_deleted_remote_branches_on_fetch: self.prune_deleted_remote_branches_on_fetch,
            auto_fetch: self.auto_fetch,
            pull_fetch_scope: self.pull_fetch_scope,
        }
    }
}

pub(super) fn pull_fetch_scope_from_all_branches(
    all_branches: bool,
) -> gitcomet_core::services::PullFetchScope {
    if all_branches {
        gitcomet_core::services::PullFetchScope::AllBranches
    } else {
        gitcomet_core::services::PullFetchScope::UpstreamBranch
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct MaintenancePreferences {
    pub(super) recommend: bool,
}

impl Default for MaintenancePreferences {
    fn default() -> Self {
        Self { recommend: true }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct SidebarPreferences {
    /// Keys of the hidden sections; every other section shows.
    pub(super) hidden_sections: Arc<std::collections::BTreeSet<String>>,
    pub(super) section_order: super::branch_sidebar::section_order::SectionOrder,
    pub(super) worktree_sort: WorktreeSort,
}

impl SidebarPreferences {
    fn from_ui_session(session: &session::UiSession) -> Self {
        Self {
            hidden_sections: Arc::new(session.sidebar_hidden_sections.clone()),
            section_order: super::branch_sidebar::section_order::SectionOrder::from_keys(
                &session.sidebar_section_order,
            ),
            worktree_sort: session
                .sidebar_worktree_sort
                .as_deref()
                .and_then(WorktreeSort::from_key)
                .unwrap_or_default(),
        }
    }

    pub(super) fn same_sections(&self, other: &Self) -> bool {
        self.hidden_sections == other.hidden_sections && self.section_order == other.section_order
    }

    /// Preferences that hide `hidden`, with the sections in the default order.
    #[cfg(test)]
    pub(super) fn hiding(hidden: std::collections::BTreeSet<String>) -> Self {
        Self {
            hidden_sections: Arc::new(hidden),
            ..Self::default()
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct ActivityPreferences {
    pub(super) auto_open: gitcomet_state::model::GitActivityAutoOpen,
}

/// Parsed, defaulted preferences shared by the root view and its child views.
///
/// The on-disk session remains a backwards-compatible DTO of optional fields;
/// this is the typed runtime model, so parsing and default choices live in one
/// place instead of being repeated by every window.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct UiPreferences {
    pub(super) window: WindowPreferences,
    pub(super) appearance: AppearancePreferences,
    pub(super) change_tracking: ChangeTrackingPreferences,
    pub(super) file_lists: FileListPreferences,
    pub(super) staging: StagingPreferences,
    pub(super) diff: DiffPreferences,
    pub(super) security: SecurityPreferences,
    pub(super) merge_tool: MergeToolPreferences,
    pub(super) history: HistoryPreferences,
    pub(super) file_editing: FileEditingPreferences,
    pub(super) repository: RepositoryPreferences,
    pub(super) remotes: RemotePreferences,
    pub(super) maintenance: MaintenancePreferences,
    pub(super) submodules: gitcomet_state::model::SubmoduleSettings,
    pub(super) sidebar: SidebarPreferences,
    pub(super) activity: ActivityPreferences,
    pub(super) terminal: TerminalPreferences,
    pub(super) large_files: gitcomet_state::model::LargeFileSettings,
}

impl UiPreferences {
    pub(super) fn for_window(session: &session::UiSession, cx: &gpui::App) -> Self {
        let mut preferences = Self::from_session(session);
        if let Some(enabled) = super::preference_sync::current_tab_grouping(cx) {
            preferences.appearance.group_worktree_tabs = enabled;
        }
        if let Some(sidebar) = super::panes::section_preferences::current_sidebar_preferences(cx) {
            preferences.sidebar = sidebar;
        }
        preferences
    }

    fn from_session(session: &session::UiSession) -> Self {
        Self {
            window: WindowPreferences::from(session),
            appearance: AppearancePreferences {
                metrics: crate::session_ui::appearance(session),
                theme_mode: session
                    .theme_mode
                    .as_deref()
                    .and_then(ThemeMode::from_key)
                    .unwrap_or_default(),
                ui_scale_percent: ui_scale::sanitize_percent(session.ui_scale_percent),
                date_time_format: session
                    .date_time_format
                    .as_deref()
                    .and_then(DateTimeFormat::from_key)
                    .unwrap_or(DateTimeFormat::YmdHm),
                timezone: session
                    .timezone
                    .as_deref()
                    .and_then(Timezone::from_key)
                    .unwrap_or_default(),
                show_timezone: session.show_timezone.unwrap_or(true),
                show_repo_tab_close_button: session.show_repo_tab_close_button.unwrap_or(true),
                group_worktree_tabs: session.group_worktree_tabs.unwrap_or(true),
            },
            change_tracking: ChangeTrackingPreferences {
                view: session
                    .change_tracking_view
                    .as_deref()
                    .and_then(ChangeTrackingView::from_key)
                    .unwrap_or_default(),
                height: session.change_tracking_height,
                untracked_height: session.untracked_height,
            },
            staging: StagingPreferences {
                open_next_file_after_last_change: session
                    .open_next_file_after_last_change
                    .unwrap_or(true),
                commit_message_auto_wrap: session.commit_message_auto_wrap.unwrap_or(true),
                commit_message_limits: CommitMessageLimits::from_session(session),
            },
            file_lists: FileListPreferences {
                layout: session
                    .file_list_layout
                    .as_deref()
                    .and_then(FileListLayout::from_key)
                    .unwrap_or_default(),
                sort: session
                    .file_list_sort
                    .as_deref()
                    .and_then(crate::view::rows::CommitFileSort::from_key)
                    .unwrap_or_default(),
            },
            diff: DiffPreferences::from_ui_session(session),
            security: SecurityPreferences {
                remote_markdown_images: session
                    .remote_markdown_image_policy
                    .as_deref()
                    .and_then(RemoteMarkdownImagePolicy::from_key)
                    .unwrap_or_default(),
                remote_url_policy: session
                    .allowed_remote_protocols
                    .as_ref()
                    .map(|protocols| {
                        RemoteUrlPolicy::from_keys(protocols.iter().map(String::as_str))
                    })
                    .unwrap_or_default(),
                check_for_updates_on_startup: session.check_for_updates_on_startup.unwrap_or(true),
            },
            merge_tool: MergeToolPreferences::from_ui_session(session),
            history: HistoryPreferences {
                branch_names: session
                    .history_branch_names
                    .as_deref()
                    .and_then(HistoryBranchNamesMode::from_key)
                    .unwrap_or_default(),
                show_graph: session.history_show_graph.unwrap_or(true),
                show_graph_gradient: session.history_show_graph_gradient.unwrap_or(true),
                show_author: session.history_show_author.unwrap_or(true),
                show_date: session.history_show_date.unwrap_or(true),
                show_sha: session.history_show_sha.unwrap_or(false),
                relative_dates: session.history_relative_dates.unwrap_or(true),
                highlight_commit_chain: session.history_highlight_commit_chain.unwrap_or(true),
                files_follow_selected_commit: session
                    .file_browser_follow_selected_commit
                    .unwrap_or(true),
                show_tags: session.history_show_tags.unwrap_or(true),
                verify_commit_signatures: session.history_verify_commit_signatures.unwrap_or(false),
                tag_fetch_mode: session.history_tag_fetch_mode.unwrap_or_default(),
                default_mode: session.default_history_mode.unwrap_or_default(),
                hidden_ref_settings: session.hidden_ref_settings(),
            },
            file_editing: FileEditingPreferences {
                auto_save: session.auto_save_file_edits.unwrap_or(false),
            },
            repository: RepositoryPreferences {
                default_tag_type: session.default_tag_type.unwrap_or_default(),
            },
            remotes: RemotePreferences {
                prune_deleted_remote_branches_on_fetch: session
                    .fetch_prune_deleted_remote_branches
                    .unwrap_or(true),
                auto_fetch: gitcomet_state::model::AutoFetchSettings {
                    enabled: session.auto_fetch_enabled.unwrap_or(false),
                    interval: session.auto_fetch_interval_minutes.unwrap_or_default(),
                },
                pull_fetch_scope: pull_fetch_scope_from_all_branches(
                    session.pull_fetch_all_branches.unwrap_or(false),
                ),
            },
            maintenance: MaintenancePreferences {
                recommend: session.recommend_repo_maintenance.unwrap_or(true),
            },
            submodules: gitcomet_state::model::SubmoduleSettings {
                follow_pointers: session
                    .follow_submodule_pointers
                    .unwrap_or(gitcomet_state::model::SubmoduleSettings::default().follow_pointers),
            },
            sidebar: SidebarPreferences::from_ui_session(session),
            activity: ActivityPreferences {
                auto_open: session.git_activity_auto_open.unwrap_or_default(),
            },
            terminal: TerminalPreferences::from_ui_session(session),
            large_files: {
                let defaults = gitcomet_state::model::LargeFileSettings::default();
                gitcomet_state::model::LargeFileSettings {
                    hide_annex_refs: session
                        .annex_hide_bookkeeping_refs
                        .unwrap_or(defaults.hide_annex_refs),
                    annex_pull_push: session
                        .annex_pull_push_on_adjusted
                        .unwrap_or(defaults.annex_pull_push),
                    annex_sync_content: session
                        .annex_sync_content
                        .unwrap_or(defaults.annex_sync_content),
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worktree_sort_restores_saved_choices_and_defaults_to_git_order() {
        for (raw, expected) in [
            (None, WorktreeSort::GitOrder),
            (Some("future_mode"), WorktreeSort::GitOrder),
            (Some("git_order"), WorktreeSort::GitOrder),
            (Some("activity_newest"), WorktreeSort::ActivityNewest),
            (Some("activity_oldest"), WorktreeSort::ActivityOldest),
            (Some("branch_ascending"), WorktreeSort::BranchAscending),
            (Some("branch_descending"), WorktreeSort::BranchDescending),
            (Some("folder_ascending"), WorktreeSort::FolderAscending),
            (Some("folder_descending"), WorktreeSort::FolderDescending),
        ] {
            let preferences = UiPreferences::from_session(&session::UiSession {
                sidebar_worktree_sort: raw.map(str::to_owned),
                ..Default::default()
            });
            assert_eq!(preferences.sidebar.worktree_sort, expected);
        }
    }

    #[test]
    fn the_merge_tool_is_shown_as_people_left_it() {
        let of = |session| UiPreferences::from_session(&session).merge_tool;
        assert_eq!(of(Default::default()), MergeToolPreferences::default());

        let borders = std::collections::BTreeMap::from([("texts".into(), vec![3_000, 9_000])]);
        let left = MergeToolPreferences {
            auto_advance: false,
            show_line_numbers: false,
            show_base: true,
            layout: Some(MergeLayout::Stacked),
            collapse_unchanged: true,
            borders: Borders::remembered(&borders),
        };
        assert_ne!(left.borders, Borders::default());
        let session = session::UiSession {
            mergetool_auto_advance: Some(false),
            mergetool_show_line_numbers: Some(false),
            mergetool_show_base: Some(true),
            mergetool_layout: Some("stacked".into()),
            mergetool_collapse_unchanged: Some(true),
            mergetool_borders: Some(borders),
            ..Default::default()
        };
        assert_eq!(of(session), left);
    }

    #[test]
    fn history_branch_names_restores_modes_and_defaults_unknown_values() {
        for (raw, expected) in [
            (None, HistoryBranchNamesMode::SeparateColumn),
            (
                Some("separate_column"),
                HistoryBranchNamesMode::SeparateColumn,
            ),
            (Some("inline"), HistoryBranchNamesMode::Inline),
            (Some("future_mode"), HistoryBranchNamesMode::SeparateColumn),
        ] {
            let preferences = UiPreferences::from_session(&session::UiSession {
                history_branch_names: raw.map(str::to_owned),
                ..Default::default()
            });
            assert_eq!(preferences.history.branch_names, expected);
        }
    }

    #[test]
    fn an_unknown_layout_of_the_merge_tool_fits_the_window() {
        let layouts = MergeLayout::ALL.map(|layout| (Some(layout.key()), Some(layout)));
        let others = [None, Some("fit"), Some("future_layout")].map(|raw| (raw, None));
        for (raw, expected) in layouts.into_iter().chain(others) {
            let preferences = UiPreferences::from_session(&session::UiSession {
                mergetool_layout: raw.map(str::to_owned),
                ..Default::default()
            });
            assert_eq!(preferences.merge_tool.layout, expected);
        }
    }

    #[test]
    fn commit_limits_restore_together_and_ignore_invalid_pairs() {
        for (warning, limit, expected) in [
            (None, None, (50, 72)),
            (Some(60), Some(90), (60, 90)),
            (Some(0), Some(90), (50, 72)),
            (Some(90), Some(60), (50, 72)),
        ] {
            let session = session::UiSession {
                commit_summary_warning: warning,
                commit_line_limit: limit,
                ..Default::default()
            };
            let limits = UiPreferences::from_session(&session)
                .staging
                .commit_message_limits;
            assert_eq!((limits.summary_warning, limits.line_limit), expected);
        }
    }

    #[test]
    fn session_defaults_are_resolved_once() {
        let preferences = UiPreferences::from_session(&session::UiSession::default());
        assert_eq!(preferences, UiPreferences::default());
        assert_eq!(preferences.diff.view_mode, DiffViewMode::Split);
        assert_eq!(preferences.diff.engine, DiffEngine::LineByLine);
        assert!(preferences.diff.show_line_numbers);
        assert!(preferences.history.show_graph);
        assert!(preferences.history.show_graph_gradient);
        assert!(preferences.appearance.show_repo_tab_close_button);
        assert!(preferences.appearance.group_worktree_tabs);
        // The store carries its own default for the reducer; the two must agree
        // or the Files tab would follow the selection until the first sync.
        assert_eq!(
            preferences.history.files_follow_selected_commit,
            gitcomet_state::model::FileBrowserSettings::default().follow_selected_commit
        );
        assert!(preferences.merge_tool.auto_advance);
        assert!(preferences.remotes.prune_deleted_remote_branches_on_fetch);
        assert!(!preferences.remotes.auto_fetch.enabled);
        assert_eq!(preferences.remotes.auto_fetch.interval.minutes(), 30);
        assert_eq!(
            preferences.maintenance.recommend,
            gitcomet_state::model::MaintenanceSettings::default().recommend
        );
        assert_eq!(
            preferences.submodules,
            gitcomet_state::model::SubmoduleSettings::default()
        );
        assert_eq!(
            preferences.security.remote_markdown_images,
            RemoteMarkdownImagePolicy::AlwaysLoad
        );
        assert_eq!(
            preferences.security.remote_url_policy,
            RemoteUrlPolicy::default()
        );
        assert!(preferences.security.check_for_updates_on_startup);
    }

    #[test]
    fn graph_gradient_restores_explicit_preferences() {
        for enabled in [false, true] {
            let preferences = UiPreferences::from_session(&session::UiSession {
                history_show_graph_gradient: Some(enabled),
                ..Default::default()
            });
            assert_eq!(preferences.history.show_graph_gradient, enabled);
        }
    }

    #[test]
    fn security_preferences_are_parsed_from_session() {
        let preferences = UiPreferences::from_session(&session::UiSession {
            remote_markdown_image_policy: Some("ask".to_string()),
            allowed_remote_protocols: Some(
                ["https", "http"].into_iter().map(str::to_string).collect(),
            ),
            check_for_updates_on_startup: Some(false),
            ..Default::default()
        });
        assert_eq!(
            preferences.security.remote_markdown_images,
            RemoteMarkdownImagePolicy::AskBeforeLoading
        );
        assert!(
            preferences
                .security
                .remote_url_policy
                .allows(RemoteProtocol::Https)
        );
        assert!(
            preferences
                .security
                .remote_url_policy
                .allows(RemoteProtocol::Http)
        );
        assert!(
            !preferences
                .security
                .remote_url_policy
                .allows(RemoteProtocol::Ssh)
        );
        assert!(!preferences.security.check_for_updates_on_startup);
    }
}
