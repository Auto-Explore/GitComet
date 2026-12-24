//! Cross-repository commit search: starting, merging per-repository replies,
//! retrying failures and loading the preview.

use crate::model::{AppState, RepoId};
use crate::msg::Effect;
use crate::repo_search::{
    RepoSearchEffect, RepoSearchMsg, RepoSearchOutcome, RepoSearchPreview, RepoSearchPreviewData,
    RepoSearchState, RepoSearchStatus, RepoSearchTarget,
};
use gitcomet_base::Loadable;
use gitcomet_core::commit_search::CommitSearchQuery;
use gitcomet_core::domain::CommitId;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::CancellationToken;
use rustc_hash::FxHashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(super) fn reduce(state: &mut AppState, msg: RepoSearchMsg) -> Vec<Effect> {
    match msg {
        RepoSearchMsg::Start { query, targets } => start(state, query, targets),
        RepoSearchMsg::Cancel => {
            cancel(&mut state.repo_search);
            Vec::new()
        }
        RepoSearchMsg::Retry => retry(state),
        RepoSearchMsg::Clear => {
            let search = &mut state.repo_search;
            search.cancellation.cancel();
            search.preview.cancellation.cancel();
            *search = RepoSearchState {
                request: search.request.wrapping_add(1),
                rev: search.rev.wrapping_add(1),
                ..RepoSearchState::default()
            };
            Vec::new()
        }
        RepoSearchMsg::Preview { repo, commit, path } => preview(state, repo, commit, path),
    }
}

/// The open, loaded tab on `path`, and its Git directory.
fn open_tab(state: &AppState, path: &Path) -> Option<(RepoId, Option<PathBuf>)> {
    state
        .repos
        .iter()
        .find(|repo| matches!(repo.open, Loadable::Ready(())) && repo.spec.workdir == path)
        .map(|repo| (repo.id, repo.tab_common_dir().map(Path::to_path_buf)))
}

fn search_effect(
    state: &AppState,
    request: u64,
    target: PathBuf,
    query: &CommitSearchQuery,
    cancellation: &CancellationToken,
) -> Effect {
    Effect::RepoSearch(RepoSearchEffect::Search {
        request,
        open_repo: open_tab(state, &target).map(|(id, _)| id),
        target,
        query: query.clone(),
        cancellation: cancellation.clone(),
    })
}

fn start(state: &mut AppState, query: CommitSearchQuery, targets: Vec<PathBuf>) -> Vec<Effect> {
    if query.validate().is_err() {
        return Vec::new();
    }
    // Open tabs that share a Git directory, such as linked worktrees, hold
    // the same branches: search one of them. Closed repositories are
    // checked when their replies name their Git directories.
    let mut paths = FxHashSet::default();
    let mut common_dirs = FxHashSet::default();
    let targets: Vec<PathBuf> = targets
        .into_iter()
        .filter(|path| paths.insert(path.clone()))
        .filter(|path| match open_tab(state, path) {
            Some((_, Some(common_dir))) => common_dirs.insert(common_dir),
            _ => true,
        })
        .collect();

    let search = &mut state.repo_search;
    search.cancellation.cancel();
    search.preview.cancellation.cancel();
    let request = search.request.wrapping_add(1);
    let cancellation = CancellationToken::new();
    *search = RepoSearchState {
        query: Some(query.clone()),
        targets: targets
            .iter()
            .cloned()
            .map(RepoSearchTarget::searching)
            .collect(),
        request,
        rev: search.rev.wrapping_add(1),
        cancellation: cancellation.clone(),
        preview: RepoSearchPreview {
            request: search.preview.request.wrapping_add(1),
            ..RepoSearchPreview::default()
        },
        ..RepoSearchState::default()
    };
    targets
        .into_iter()
        .map(|target| search_effect(state, request, target, &query, &cancellation))
        .collect()
}

fn cancel(search: &mut RepoSearchState) {
    search.cancellation.cancel();
    let mut changed = false;
    for target in &mut search.targets {
        if target.status == RepoSearchStatus::Searching {
            target.status = RepoSearchStatus::Cancelled;
            changed = true;
        }
    }
    if changed {
        search.bump();
    }
}

fn retry(state: &mut AppState) -> Vec<Effect> {
    let Some(query) = state.repo_search.query.clone() else {
        return Vec::new();
    };
    let search = &mut state.repo_search;
    if search.cancellation.is_cancelled() {
        search.cancellation = CancellationToken::new();
    }
    let mut retried = Vec::new();
    for target in &mut search.targets {
        if matches!(
            target.status,
            RepoSearchStatus::Failed(_) | RepoSearchStatus::Cancelled
        ) {
            *target = RepoSearchTarget::searching(target.path.clone());
            retried.push(target.path.clone());
        }
    }
    if retried.is_empty() {
        return Vec::new();
    }
    search.merge();
    search.bump();
    let request = search.request;
    let cancellation = search.cancellation.clone();
    retried
        .into_iter()
        .map(|target| search_effect(state, request, target, &query, &cancellation))
        .collect()
}

/// One repository's reply. Replies to an earlier search, or for a target no
/// longer searching, are dropped.
pub(super) fn finished(
    state: &mut AppState,
    request: u64,
    target: PathBuf,
    result: Result<RepoSearchOutcome, Error>,
) -> Vec<Effect> {
    let search = &mut state.repo_search;
    if request != search.request {
        return Vec::new();
    }
    let Some(index) = search
        .targets
        .iter()
        .position(|known| known.path == target && known.status == RepoSearchStatus::Searching)
    else {
        return Vec::new();
    };
    let status = match result {
        Ok(outcome) => {
            let duplicate = outcome.common_dir.as_ref().is_some_and(|common_dir| {
                search.targets.iter().enumerate().any(|(other, known)| {
                    other != index
                        && known.common_dir.as_ref() == Some(common_dir)
                        && matches!(known.status, RepoSearchStatus::Done { .. })
                })
            });
            let entry = &mut search.targets[index];
            entry.common_dir = outcome.common_dir;
            if duplicate {
                RepoSearchStatus::Duplicate
            } else {
                let more = outcome.page.more || outcome.page.truncated_output;
                entry.hits = Arc::new(outcome.page.hits);
                RepoSearchStatus::Done { more }
            }
        }
        Err(error) if matches!(error.kind(), ErrorKind::Cancelled) => RepoSearchStatus::Cancelled,
        Err(error) => RepoSearchStatus::Failed(error.to_string()),
    };
    search.targets[index].status = status;
    search.merge();
    search.bump();
    Vec::new()
}

fn preview(
    state: &mut AppState,
    repo: PathBuf,
    commit: CommitId,
    path: Option<String>,
) -> Vec<Effect> {
    let open_repo = open_tab(state, &repo).map(|(id, _)| id);
    let search = &mut state.repo_search;
    let mut effects = Vec::new();
    if !search.preview.is_for(&repo, &commit) {
        search.preview.cancellation.cancel();
        let request = search.preview.request.wrapping_add(1);
        search.preview = RepoSearchPreview {
            repo: Some(repo.clone()),
            commit: Some(commit.clone()),
            files: Loadable::Loading,
            request,
            cancellation: CancellationToken::new(),
            ..RepoSearchPreview::default()
        };
        effects.push(Effect::RepoSearch(RepoSearchEffect::Preview {
            request,
            repo: repo.clone(),
            open_repo,
            commit: commit.clone(),
            path: None,
            cancellation: search.preview.cancellation.clone(),
        }));
    }
    if let Some(path) = path
        && search.preview.path.as_ref() != Some(&path)
    {
        search.preview.path = Some(path.clone());
        search.preview.patch = Loadable::Loading;
        effects.push(Effect::RepoSearch(RepoSearchEffect::Preview {
            request: search.preview.request,
            repo,
            open_repo,
            commit,
            path: Some(path),
            cancellation: search.preview.cancellation.clone(),
        }));
    }
    if !effects.is_empty() {
        search.bump();
    }
    effects
}

/// A preview read's reply: the file list when `path` is `None`, else that
/// file's patch.
pub(super) fn preview_loaded(
    state: &mut AppState,
    request: u64,
    path: Option<String>,
    result: Result<RepoSearchPreviewData, Error>,
) -> Vec<Effect> {
    let search = &mut state.repo_search;
    let preview = &mut search.preview;
    if request != preview.request {
        return Vec::new();
    }
    match (path, result) {
        (None, Ok(RepoSearchPreviewData::Files(files))) => {
            preview.files = Loadable::Ready(Arc::new(files));
        }
        (None, Err(error)) => preview.files = Loadable::Error(error.to_string()),
        (Some(path), result) if preview.path.as_ref() == Some(&path) => match result {
            Ok(RepoSearchPreviewData::Patch { text, .. }) => {
                preview.patch = Loadable::Ready(Arc::from(text));
            }
            Ok(RepoSearchPreviewData::Files(_)) => return Vec::new(),
            Err(error) => preview.patch = Loadable::Error(error.to_string()),
        },
        _ => return Vec::new(),
    }
    search.bump();
    Vec::new()
}
