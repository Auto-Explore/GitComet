use super::*;
use crate::history_find::{FindCache, HistoryFindEffect, HistoryFindMsg};
use gitcomet_core::history_find::HistoryFindTarget;

pub(super) fn reduce(state: &mut AppState, event: HistoryFindMsg) -> Vec<Effect> {
    let repo_id = match &event {
        HistoryFindMsg::Find { repo_id, .. } | HistoryFindMsg::Found { repo_id, .. } => *repo_id,
        HistoryFindMsg::Close => {
            for repo in &mut state.repos {
                repo.history_state.find.close();
            }
            return Vec::new();
        }
    };
    let Some(ix) = state.repos.iter().position(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    // Keep decoded text for the active search only. Switching among large
    // repositories must not retain an unbounded cache per visited tab.
    if matches!(
        &event,
        HistoryFindMsg::Find {
            request: Some(_),
            ..
        }
    ) {
        for repo in &mut state.repos {
            if repo.id != repo_id {
                repo.history_state.find.release_text();
            }
        }
    }
    let find = &mut state.repos[ix].history_state.find;
    match event {
        HistoryFindMsg::Find { request, .. } => {
            if let Some(request) = &request
                && find.is_for(
                    &request.query,
                    &request.projection.index,
                    request.stashes_rev,
                )
                && find.error.is_none()
            {
                return Vec::new();
            }
            // The view stops for passing states (a regex mid-typing, a scope
            // change, a tab switch), so what was read is kept.
            find.stop();
            let Some(request) = request else {
                return Vec::new();
            };
            let index = &request.projection.index;
            find.query = Some(request.query.clone());
            find.stashes_rev = request.stashes_rev;
            find.index = Some(Arc::downgrade(index));
            // An invalid regex matches nothing.
            if index.is_empty() || request.query.regex_error().is_some() {
                find.searched_to = request.projection.len();
                find.done = true;
                return Vec::new();
            }
            let cache = match request.query.target() {
                HistoryFindTarget::Commits => {
                    FindCache::Commits(find.cache.get_or_insert_default().clone())
                }
                HistoryFindTarget::ChangedLines => {
                    FindCache::ChangedLines(find.changed_lines.get_or_insert_default().clone())
                }
            };
            vec![Effect::HistoryFind(HistoryFindEffect {
                repo_id,
                seq: find.seq,
                request,
                cancellation: find.cancellation.clone(),
                cache,
            })]
        }
        HistoryFindMsg::Found { seq, result, .. } => {
            if seq != find.seq || find.done || find.error.is_some() {
                return Vec::new();
            }
            match result {
                Ok(chunk) => {
                    if !chunk.matches.is_empty() {
                        Arc::make_mut(&mut find.matches).push(chunk.matches);
                        if !chunk.visible.is_empty() {
                            Arc::make_mut(&mut find.visible).append(chunk.visible);
                        }
                    }
                    find.searched_to = find.searched_to.max(chunk.searched_to);
                    find.done = chunk.done;
                }
                Err(error) => {
                    find.error = Some(error);
                }
            }
            find.rev = find.rev.wrapping_add(1);
            Vec::new()
        }
        // Handled for every repo above.
        HistoryFindMsg::Close => Vec::new(),
    }
}

#[cfg(test)]
mod tests;
