use super::prepared::ReducerInputs;
use super::util::{error_loadable, push_diagnostic};
use crate::model::{AppState, DiagnosticKind, Loadable, RepoId};
use crate::msg::{Effect, FileHistoryAction};
use gitcomet_core::domain::{HistorySubject, LogCursor, LogPage};
use gitcomet_core::error::Error;
use std::sync::Arc;

pub(super) fn file_history_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    request: crate::model::FileHistoryRequestId,
    subject: HistorySubject,
    cursor: Option<LogCursor>,
    result: std::result::Result<Arc<LogPage>, Error>,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    if !repo_state
        .history_state
        .accepts_file_history(request, &subject, cursor.as_ref())
    {
        return Vec::new();
    }

    let page = match cursor {
        None => match result {
            Ok(page) => page,
            Err(e) => {
                repo_state.history_state.file_history = error_loadable(inputs, repo_state, &e);
                return Vec::new();
            }
        },
        Some(_) => {
            let Loadable::Ready(current) = &repo_state.history_state.file_history else {
                return Vec::new();
            };
            let mut commits = current.commits.clone();
            let next_cursor = match result {
                Ok(rest) => {
                    let rest = Arc::unwrap_or_clone(rest);
                    commits.extend(rest.commits);
                    rest.next_cursor
                }
                Err(e) => {
                    // Keep what is loaded; clearing the cursor stops the
                    // picker from reporting that older commits are coming.
                    push_diagnostic(inputs, repo_state, DiagnosticKind::Error, e.to_string());
                    None
                }
            };
            Arc::new(LogPage {
                commits,
                next_cursor,
            })
        }
    };

    let cursor = page.next_cursor.clone();
    repo_state.history_state.file_history = Loadable::Ready(page);
    let limit = repo_state.history_state.file_history_room();
    cursor
        .filter(|_| limit > 0)
        .map(|cursor| {
            Effect::LoadFileHistory(crate::msg::FileHistoryPageRequest {
                request,
                cancellation: repo_state.history_state.file_history_cancellation.clone(),
                repo_id,
                subject,
                limit,
                cursor: Some(cursor),
            })
        })
        .into_iter()
        .collect()
}

pub(super) fn reduce(
    state: &mut AppState,
    repo_id: RepoId,
    action: FileHistoryAction,
) -> Vec<Effect> {
    let Some(repo) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    match action {
        FileHistoryAction::Open {
            subject,
            limit,
            opening,
        } => {
            if opening.is_cancelled() {
                return Vec::new();
            }
            vec![begin_read(repo, subject, limit, opening)]
        }
        FileHistoryAction::Close { opening } => {
            // A late close must not cancel a newer opening of the same subject.
            if repo
                .history_state
                .file_history_cancellation
                .same_request(&opening)
            {
                repo.history_state.clear_file_history();
            }
            Vec::new()
        }
    }
}

pub(super) fn begin_read(
    repo: &mut crate::model::RepoState,
    subject: HistorySubject,
    limit: usize,
    cancellation: gitcomet_core::services::CancellationToken,
) -> Effect {
    let request = repo
        .history_state
        .begin_file_history(subject.clone(), cancellation.clone());
    Effect::LoadFileHistory(crate::msg::FileHistoryPageRequest {
        request,
        cancellation,
        repo_id: repo.id,
        subject,
        limit,
        cursor: None,
    })
}
