use crate::deep_search::{
    DeepSearchEffect, DeepSearchMsg, DeepSearchScope, DeepSearchStatus, DeepSearchTarget,
};
use crate::model::{AppState, Loadable, RepoState};
use crate::msg::Effect;
use gitcomet_core::deep_search::DeepSearchRequest;
use std::path::Path;
use std::sync::Arc;

pub(super) fn reduce(state: &mut AppState, event: DeepSearchMsg) -> Vec<Effect> {
    let scope = match &event {
        DeepSearchMsg::Remember { repo_id, text } => {
            let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == *repo_id) else {
                return Vec::new();
            };
            return remember(repo, text);
        }
        DeepSearchMsg::Start { scope, .. }
        | DeepSearchMsg::Cancel { scope }
        | DeepSearchMsg::Clear { scope }
        | DeepSearchMsg::Update { scope, .. }
        | DeepSearchMsg::Finished { scope, .. } => *scope,
    };
    let targets = match &event {
        DeepSearchMsg::Start { .. } => targets(state, scope),
        _ => Vec::new(),
    };
    let search = match scope {
        DeepSearchScope::Workspace => &mut state.workspace_search,
        DeepSearchScope::Repository(repo_id) => {
            match state.repos.iter_mut().find(|repo| repo.id == repo_id) {
                Some(repo) => &mut repo.deep_search,
                None => return Vec::new(),
            }
        }
    };
    match event {
        DeepSearchMsg::Remember { .. } => Vec::new(),
        DeepSearchMsg::Start { query, .. } => {
            if query.text.is_empty() || !query.sources.any() {
                search.clear();
                return Vec::new();
            }
            if search.query.as_ref() == Some(&query)
                && matches!(
                    search.status,
                    DeepSearchStatus::Running | DeepSearchStatus::Done
                )
            {
                return Vec::new();
            }
            // Only a finished search proves where the matches can be.
            let previous = (search.status == DeepSearchStatus::Done
                && search
                    .query
                    .as_ref()
                    .is_some_and(|previous| query.refines(previous)))
            .then(|| search.results.clone());
            search.clear();
            if targets.is_empty() {
                return Vec::new();
            }
            search.query = Some(query.clone());
            search.status = DeepSearchStatus::Running;
            search.refined = previous.is_some();
            search.targets = targets.len();
            vec![Effect::DeepSearch(DeepSearchEffect {
                scope,
                seq: search.seq,
                request: DeepSearchRequest {
                    query,
                    within: None,
                },
                targets,
                previous,
                cancellation: search.cancellation.clone(),
            })]
        }
        DeepSearchMsg::Cancel { .. } => {
            search.cancel();
            Vec::new()
        }
        DeepSearchMsg::Clear { .. } => {
            search.clear();
            Vec::new()
        }
        DeepSearchMsg::Update { seq, update, .. } => {
            if seq != search.seq || !search.is_running() {
                return Vec::new();
            }
            if let Some(started) = update.started {
                search.targets_done = started.index;
                search.current_target = Some(started.workdir);
                search.current_sources = Some(started.sources);
                search.progress = Default::default();
                search.sources_done = [false; 4];
            }
            if !update.chunks.is_empty() {
                let results = Arc::make_mut(&mut search.results);
                for chunk in update.chunks {
                    results.push(chunk);
                }
            }
            for progress in update.progress {
                search.progress[progress.source.index()] = Some(progress);
            }
            for source in update.done {
                search.sources_done[source.index()] = true;
            }
            if !update.warnings.is_empty() {
                Arc::make_mut(&mut search.warnings).extend(update.warnings);
            }
            search.rev = search.rev.wrapping_add(1);
            Vec::new()
        }
        DeepSearchMsg::Finished { seq, result, .. } => {
            if seq != search.seq || !search.is_running() {
                return Vec::new();
            }
            search.status = match result {
                Ok(()) => {
                    search.targets_done = search.targets;
                    DeepSearchStatus::Done
                }
                Err(error)
                    if matches!(error.kind(), gitcomet_core::error::ErrorKind::Cancelled) =>
                {
                    DeepSearchStatus::Cancelled
                }
                Err(error) => DeepSearchStatus::Failed(error.to_string()),
            };
            search.rev = search.rev.wrapping_add(1);
            Vec::new()
        }
    }
}

fn remember(repo: &mut RepoState, text: &str) -> Vec<Effect> {
    let text = text.trim();
    if text.is_empty() || repo.deep_search_history().first().map(String::as_str) == Some(text) {
        return Vec::new();
    }
    super::repository_preferences::update_effect(
        repo,
        crate::model::RepositoryPreferenceUpdate::DeepSearchQuery(text.to_owned()),
    )
    .into_iter()
    .collect()
}

/// The repositories a search in `scope` reads. A tab's search reads its
/// tab. The workspace search reads every open repository, the active one
/// first and the rest in tab order. Tabs of one repository share their
/// history, so only the first of them reads it.
fn targets(state: &AppState, scope: DeepSearchScope) -> Vec<DeepSearchTarget> {
    let target = |repo: &RepoState, history: bool| DeepSearchTarget {
        repo_id: repo.id,
        workdir: Arc::from(repo.spec.workdir.as_path()),
        history,
    };
    if let DeepSearchScope::Repository(repo_id) = scope {
        return state
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .map(|repo| vec![target(repo, true)])
            .unwrap_or_default();
    }
    let active = state.active_repo;
    let mut repos: Vec<&RepoState> = state
        .repos
        .iter()
        .filter(|repo| matches!(repo.open, Loadable::Ready(())))
        .collect();
    repos.sort_by_key(|repo| Some(repo.id) != active);
    let mut histories: Vec<&Path> = Vec::new();
    repos
        .into_iter()
        .map(|repo| {
            let history = repo.common_dir.as_deref().unwrap_or(&repo.spec.workdir);
            let first = !histories.contains(&history);
            if first {
                histories.push(history);
            }
            target(repo, first)
        })
        .collect()
}

#[cfg(test)]
mod tests;
