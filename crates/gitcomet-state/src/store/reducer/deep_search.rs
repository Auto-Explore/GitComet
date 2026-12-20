use crate::deep_search::{DeepSearchEffect, DeepSearchMsg, DeepSearchStatus};
use crate::model::AppState;
use crate::msg::Effect;
use gitcomet_core::deep_search::DeepSearchRequest;
use std::sync::Arc;

pub(super) fn reduce(state: &mut AppState, event: DeepSearchMsg) -> Vec<Effect> {
    let repo_id = match &event {
        DeepSearchMsg::Start { repo_id, .. }
        | DeepSearchMsg::Cancel { repo_id }
        | DeepSearchMsg::Clear { repo_id }
        | DeepSearchMsg::Remember { repo_id, .. }
        | DeepSearchMsg::Update { repo_id, .. }
        | DeepSearchMsg::Finished { repo_id, .. } => *repo_id,
    };
    let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    if let DeepSearchMsg::Remember { text, .. } = event {
        let text = text.trim();
        if text.is_empty() || repo.deep_search_history().first().map(String::as_str) == Some(text) {
            return Vec::new();
        }
        return super::repository_preferences::update_effect(
            repo,
            crate::model::RepositoryPreferenceUpdate::DeepSearchQuery(text.to_owned()),
        )
        .into_iter()
        .collect();
    }
    let search = &mut repo.deep_search;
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
            search.query = Some(query.clone());
            search.status = DeepSearchStatus::Running;
            search.refined = previous.is_some();
            vec![Effect::DeepSearch(DeepSearchEffect {
                repo_id,
                seq: search.seq,
                request: DeepSearchRequest {
                    query,
                    within: None,
                },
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
                Ok(()) => DeepSearchStatus::Done,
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

#[cfg(test)]
mod tests;
