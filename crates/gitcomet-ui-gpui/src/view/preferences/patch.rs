//! Encode the preference the user changed. An omitted setting belongs to
//! another action or window. Nested options also distinguish explicit clears.
use crate::view::panes::diff::merge::{Borders, MergeLayout};
use crate::view::preference_change::PreferenceChange;
use gitcomet_state::session::UiSettings;
use gpui::App;

pub(in crate::view) fn enqueue(settings: UiSettings, cx: &mut App) {
    if settings == UiSettings::default() {
        return;
    }
    #[cfg(test)]
    gitcomet_ui_kit::globals::update_default::<QueuedPatches, _>(cx, |patches| {
        patches.0.push(settings.clone())
    });
    gitcomet_ui_kit::globals::update_default::<crate::session_writes::WindowSettings, _>(
        cx,
        |writes| writes.enqueue(settings),
    );
}

#[cfg(test)]
#[derive(Default)]
struct QueuedPatches(Vec<UiSettings>);
#[cfg(test)]
gitcomet_ui_kit::global_state!(QueuedPatches);

#[cfg(test)]
pub(in crate::view) fn take_queued(cx: &mut App) -> Vec<UiSettings> {
    gitcomet_ui_kit::globals::update_default::<QueuedPatches, _>(cx, |patches| {
        std::mem::take(&mut patches.0)
    })
}

#[cfg(test)]
pub(in crate::view) fn last_queued(cx: &App) -> &UiSettings {
    cx.try_read_global::<QueuedPatches>()
        .expect("QueuedPatches global")
        .0
        .last()
        .expect("a preference patch")
}

impl PreferenceChange {
    pub(in crate::view) fn settings_patch(&self) -> UiSettings {
        let mut patch = UiSettings::default();
        match self {
            Self::DiffScrollSync(v) => patch.diff_scroll_sync = Some(v.key().to_owned()),
            Self::DiffContentMode(v) => patch.diff_content_mode = Some(v.key().to_owned()),
            Self::DiffWhitespaceMode(v) => patch.diff_whitespace_mode = Some(v.key().to_owned()),
            Self::DiffCaseMode(v) => patch.diff_case_mode = Some(v.key().to_owned()),
            Self::DiffViewMode(v) => patch.diff_view_mode = Some(v.key().to_owned()),
            Self::DiffEngine(v) => patch.diff_engine = Some(v.key().to_owned()),
            Self::DiffRevealWhitespaceChars(v) => patch.diff_reveal_whitespace_chars = Some(*v),
            Self::DiffWordWrap(v) => patch.diff_word_wrap = Some(*v),
            Self::DiffTabSize(v) => patch.diff_tab_size = Some(*v),
            Self::DiffShowLineNumbers(v) => patch.diff_show_line_numbers = Some(*v),
            Self::ThemeMode(v) => patch.theme_mode = Some(v.key().to_owned()),
            Self::DateTimeFormat(v) => patch.date_time_format = Some(v.key().to_owned()),
            Self::Timezone(v) => patch.timezone = Some(v.key()),
            Self::ShowTimezone(v) => patch.show_timezone = Some(*v),
            Self::ShowRepoTabCloseButton(v) => patch.show_repo_tab_close_button = Some(*v),
            Self::ChangeTrackingView(v) => patch.change_tracking_view = Some(v.key().to_owned()),
            Self::FileListLayout(v) => patch.file_list_layout = Some(v.key().to_owned()),
            Self::FileListSort(v) => patch.file_list_sort = Some(v.key().to_owned()),
            Self::AutoSaveFileEdits(v) => patch.auto_save_file_edits = Some(*v),
            Self::OpenNextFileAfterLastChange(v) => {
                patch.open_next_file_after_last_change = Some(*v)
            }
            Self::CommitMessageAutoWrap(v) => patch.commit_message_auto_wrap = Some(*v),
            Self::CommitMessageLimits(limits) => {
                patch.commit_summary_warning = Some(limits.summary_warning);
                patch.commit_line_limit = Some(limits.line_limit);
            }
            Self::RemoteMarkdownImagePolicy(v) => {
                patch.remote_markdown_image_policy = Some(v.key().to_owned())
            }
            Self::RemoteUrlPolicy(v) => {
                patch.allowed_remote_protocols =
                    Some(v.allowed_protocols().map(|p| p.key().to_owned()).collect())
            }
            Self::CheckForUpdatesOnStartup(v) => patch.check_for_updates_on_startup = Some(*v),
            Self::HistoryBranchNames(v) => patch.history_branch_names = Some(v.key().to_owned()),
            Self::HistoryColumns {
                graph,
                author,
                date,
                sha,
            } => {
                patch.history_show_graph = Some(*graph);
                patch.history_show_author = Some(*author);
                patch.history_show_date = Some(*date);
                patch.history_show_sha = Some(*sha);
            }
            Self::HistoryHighlightCommitChain(v) => patch.history_highlight_commit_chain = Some(*v),
            Self::HistoryShowGraphGradient(v) => patch.history_show_graph_gradient = Some(*v),
            Self::FilesFollowSelectedCommit(v) => {
                patch.file_browser_follow_selected_commit = Some(*v)
            }
            Self::HistoryRelativeDates(v) => patch.history_relative_dates = Some(*v),
            Self::HistoryTags { show, fetch_mode } => {
                patch.history_show_tags = Some(*show);
                patch.history_tag_fetch_mode = Some(*fetch_mode);
            }
            Self::VerifyCommitSignatures(v) => patch.history_verify_commit_signatures = Some(*v),
            Self::DefaultHistoryMode(v) => patch.default_history_mode = Some(*v),
            Self::DefaultTagType(v) => patch.default_tag_type = Some(*v),
            Self::LargeFileSettings(v) => {
                patch.annex_hide_bookkeeping_refs = Some(v.hide_annex_refs);
                patch.annex_pull_push_on_adjusted = Some(v.annex_pull_push);
                patch.annex_sync_content = Some(v.annex_sync_content);
            }
            Self::HiddenRefSettings(v) => patch.set_hidden_ref_settings(v),
            Self::RemotePrune(v) => patch.fetch_prune_deleted_remote_branches = Some(*v),
            Self::PullFetchScope(v) => {
                patch.pull_fetch_all_branches =
                    Some(*v == gitcomet_core::services::PullFetchScope::AllBranches)
            }
            Self::AutoFetch(v) => {
                patch.auto_fetch_enabled = Some(v.enabled);
                patch.auto_fetch_interval_minutes = Some(v.interval);
            }
            Self::MaintenanceRecommendations(v) => patch.recommend_repo_maintenance = Some(*v),
            Self::SubmoduleSettings(v) => patch.follow_submodule_pointers = Some(v.follow_pointers),
            Self::GitActivityAutoOpen(v) => patch.git_activity_auto_open = Some(*v),
            Self::Terminal(v) => v.apply_to_ui_settings(&mut patch),
            Self::GitRuntime(runtime) => {
                patch.git_executable_path = Some(
                    crate::view::settings_window::applied_git_executable_path(runtime),
                )
            }
            // Refresh events have no settings of their own. The controls save
            // fonts, tab grouping and sidebar sections when they change.
            Self::Fonts
            | Self::GroupWorktreeTabs
            | Self::SidebarSections
            | Self::Toast(..)
            | Self::ResetHistoryColumnWidths
            | Self::LargeFileTools(_) => {}
        }
        patch
    }
}

/// The resolver has its own controls, including when a focused merge
/// has no settings window. A hosted diff cannot change these defaults.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum MergeSetting {
    AutoAdvance(bool),
    ShowLineNumbers(bool),
    ShowBase(bool),
    /// `None` arranges the texts as the window allows.
    Layout(Option<MergeLayout>),
    CollapseUnchanged(bool),
    Borders(Borders),
}

impl MergeSetting {
    pub(in crate::view) fn settings_patch(self) -> UiSettings {
        let mut patch = UiSettings::default();
        match self {
            Self::AutoAdvance(v) => patch.mergetool_auto_advance = Some(v),
            Self::ShowLineNumbers(v) => patch.mergetool_show_line_numbers = Some(v),
            Self::ShowBase(v) => patch.mergetool_show_base = Some(v),
            Self::Layout(v) => {
                let key = v.map_or("fit", MergeLayout::key);
                patch.mergetool_layout = Some(key.to_string());
            }
            Self::CollapseUnchanged(v) => patch.mergetool_collapse_unchanged = Some(v),
            Self::Borders(v) => patch.mergetool_borders = Some(v.chosen()),
        }
        patch
    }
}

#[cfg(test)]
mod tests {
    use super::{MergeSetting, PreferenceChange, UiSettings};
    use gitcomet_core::process::{GitExecutablePreference, GitRuntimeState};

    #[test]
    fn only_a_git_runtime_change_can_clear_the_executable_path() {
        let custom = std::path::PathBuf::from("my-git");
        for (preference, expected) in [
            (
                GitExecutablePreference::Custom(custom.clone()),
                Some(custom),
            ),
            (GitExecutablePreference::SystemPath, None),
        ] {
            let runtime = GitRuntimeState {
                preference,
                ..Default::default()
            };
            assert_eq!(
                PreferenceChange::GitRuntime(runtime).settings_patch(),
                UiSettings {
                    git_executable_path: Some(expected),
                    ..Default::default()
                }
            );
        }
        assert_eq!(
            PreferenceChange::DiffWordWrap(false).settings_patch(),
            UiSettings {
                diff_word_wrap: Some(false),
                ..Default::default()
            }
        );
        assert_eq!(
            MergeSetting::ShowLineNumbers(false).settings_patch(),
            UiSettings {
                mergetool_show_line_numbers: Some(false),
                ..Default::default()
            }
        );
    }
}
