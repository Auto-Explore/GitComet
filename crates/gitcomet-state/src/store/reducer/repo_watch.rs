//! File watching: leases that keep an open repository watched, its coverage,
//! and the warning shown when watching is degraded.

use super::util;
use crate::model::{AppState, RepoId};
use crate::msg::{Effect, RepoWatchDegradedReason, WatchReport, WatchWarning};
use crate::store::reducer::prepared::ReducerInputs;
use std::sync::Arc;

pub(super) fn acquire_lease(state: &mut AppState, repo_id: RepoId, lifetime: u64) -> Vec<Effect> {
    // Only an open repository can be watched; a lease on a closed
    // one is a no-op, and so is its release.
    let mut effects = Vec::new();
    if state
        .repos
        .iter()
        .any(|repo| repo.id == repo_id && repo.lifetime() == lifetime)
    {
        *Arc::make_mut(&mut state.watch_leases)
            .entry(repo_id)
            .or_default() += 1;
        if let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) {
            super::repo_management::append_open_repo_effect_if_not_loaded(repo, &mut effects);
        }
    }
    effects
}

pub(super) fn release_lease(state: &mut AppState, repo_id: RepoId, lifetime: u64) -> Vec<Effect> {
    if !state
        .repos
        .iter()
        .any(|repo| repo.id == repo_id && repo.lifetime() == lifetime)
    {
        return Vec::new();
    }
    if let Some(count) = state.watch_leases.get(&repo_id).copied() {
        let leases = Arc::make_mut(&mut state.watch_leases);
        if count <= 1 {
            leases.remove(&repo_id);
        } else {
            leases.insert(repo_id, count - 1);
        }
    }
    Vec::new()
}

pub(super) fn watch_reported(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    report: WatchReport,
) -> Vec<Effect> {
    let warning = match report {
        WatchReport::Degraded(warning) => warning,
        WatchReport::Coverage(coverage) => {
            let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
                return Vec::new();
            };
            let previous = std::mem::replace(&mut repo.watch_coverage, coverage);
            let Some(warning) = coverage.warning_since(previous, false) else {
                return Vec::new();
            };
            warning
        }
    };
    watch_degraded(inputs, state, warning)
}

fn watch_degraded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    warning: WatchWarning,
) -> Vec<Effect> {
    let message = match warning {
        WatchWarning::LinkedUnavailable =>
            "Live file watching could not start for a linked worktree. Its changes refresh when the window regains focus. Watching will retry automatically.".into(),
        WatchWarning::Partial(RepoWatchDegradedReason::DiscoveryIncomplete) =>
            "Some locations could not be checked for live file watching. Changes refresh when the window regains focus. Watching will retry automatically.".into(),
        WatchWarning::Partial(RepoWatchDegradedReason::IgnorePolicyFailed) =>
            "Live file watching is limited because repository ignore rules could not be read. Changes refresh when the window regains focus; watching will retry automatically.".into(),
        WatchWarning::Partial(RepoWatchDegradedReason::TooManyFolders { dir_count }) => format!(
            "This repository has at least {dir_count} folders outside its ignore rules. \
             Live watching of subfolders is limited. Add generated folders to .gitignore \
             to reduce coverage. Changes also refresh when the window regains focus."
        ),
        WatchWarning::Partial(RepoWatchDegradedReason::WatchLimitReached { unwatched_dirs }) => {
            format!(
                "Live file watching is partial: {unwatched_dirs} locations could not be watched \
             because a native watch could not be registered. Changes in them refresh when the window \
             regains focus. Watching will retry automatically."
            )
        }
    };
    util::push_notification(
        inputs,
        state,
        crate::model::AppNotificationKind::Warning,
        message,
    );
    Vec::new()
}

pub(super) fn watch_worktree(
    state: &mut AppState,
    repo_id: RepoId,
    lifetime: u64,
    path: std::path::PathBuf,
    watch: bool,
) -> Vec<Effect> {
    if !state
        .repos
        .iter()
        .any(|repo| repo.id == repo_id && repo.lifetime() == lifetime)
    {
        return Vec::new();
    }
    let leases = Arc::make_mut(&mut state.worktree_watch_leases);
    let key = (repo_id, lifetime, path);
    if watch {
        *leases.entry(key).or_default() += 1;
    } else if let Some(count) = leases.get_mut(&key) {
        *count -= 1;
        if *count == 0 {
            leases.remove(&key);
        }
    }
    let mut effects = Vec::new();
    if watch && let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) {
        super::repo_management::append_open_repo_effect_if_not_loaded(repo, &mut effects);
    }
    effects
}

pub(super) fn worktree_changed(
    state: &mut AppState,
    repo_id: RepoId,
    lifetime: u64,
    path: std::path::PathBuf,
    change: crate::msg::RepoExternalChange,
) -> Vec<Effect> {
    let Some(repo) = state
        .repos
        .iter_mut()
        .find(|repo| repo.id == repo_id && repo.lifetime() == lifetime)
    else {
        return Vec::new();
    };
    let refresh_diff = repo
        .diff_state
        .inline_submodule_diff
        .as_ref()
        .is_some_and(|inline| {
            inline.submodule_repo_path == path
                && super::external_and_history::external_change_reloads_diff(
                    &inline.target,
                    &change,
                )
        });
    let mut effects: Vec<_> =
        super::effects::request_worktree_dirty_path_effect(repo, path.clone())
            .into_iter()
            .collect();
    if refresh_diff {
        effects
            .extend(super::diff_selection::refresh_inline_submodule_selected_diff(state, repo_id));
    }
    effects.extend(reload_linked_worktree_sessions(
        state, repo_id, lifetime, &path, &change,
    ));
    effects
}

/// Reloads the hosted sessions and lists reading a changed linked checkout.
pub(in crate::store) fn reload_linked_worktree_sessions(
    state: &mut AppState,
    repo_id: RepoId,
    lifetime: u64,
    path: &std::path::Path,
    change: &crate::msg::RepoExternalChange,
) -> Vec<Effect> {
    let linked = gitcomet_core::domain::normalize_worktree_path(path);
    match state
        .repos
        .iter_mut()
        .find(|repo| repo.id == repo_id && repo.lifetime() == lifetime)
    {
        Some(repo)
            if change.worktree || change.index || change.git_state || change.text_attributes =>
        {
            super::diff_session::reload_worktree_sessions(repo, change, Some(&linked))
        }
        _ => Vec::new(),
    }
}
