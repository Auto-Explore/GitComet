//! Scans for repositories inside a repository's working folder.

use crate::model::{AppState, Loadable, RepoId, RepoState};
use crate::msg::Effect;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::nested_repos::NestedScan;

/// Starts a scan for `repo_id`. A manual scan always runs; an automatic one
/// runs once per tab, and never when the user asked not to be offered nested
/// repositories or the folder is on a WSL share, where walking it is slow.
pub(super) fn request_scan(state: &mut AppState, repo_id: RepoId, manual: bool) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    scan_effect(repo_state, manual).into_iter().collect()
}

/// The automatic scan to run now that `repo_state` has opened, if any.
pub(super) fn automatic_scan_effect(repo_state: &mut RepoState) -> Option<Effect> {
    if repo_state.nested_scan_auto_started
        || repo_state.nested_scan_dismissed()
        || crate::model::WatchDisabledReason::for_path(&repo_state.spec.workdir).is_some()
    {
        return None;
    }
    scan_effect(repo_state, false)
}

fn scan_effect(repo_state: &mut RepoState, manual: bool) -> Option<Effect> {
    if !matches!(repo_state.open, Loadable::Ready(())) || repo_state.is_bare() {
        return None;
    }
    if !manual {
        repo_state.nested_scan_auto_started = true;
    }
    repo_state.nested_repos_manual = manual;
    repo_state.set_nested_repos(Loadable::Loading);
    Some(Effect::ScanNestedRepositories {
        repo_id: repo_state.id,
        workdir: repo_state.spec.workdir.clone(),
    })
}

pub(super) fn scanned(
    state: &mut AppState,
    repo_id: RepoId,
    result: Result<NestedScan, Error>,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    let scan = match result {
        Ok(scan) => Loadable::Ready(scan),
        Err(error) if matches!(error.kind(), ErrorKind::Cancelled) => Loadable::NotLoaded,
        Err(error) => Loadable::Error(error.to_string()),
    };
    repo_state.set_nested_repos(scan);
    Vec::new()
}
