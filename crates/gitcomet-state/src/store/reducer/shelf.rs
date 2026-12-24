//! Reducer for the shelf: loads, the read-only patch preview, and the
//! commands, which run as repo actions.

use super::{ReducerInputs, begin_local_action, util};
use crate::model::{AppNotificationKind, AppState, Loadable, RepoId};
use crate::msg::Effect;
use crate::shelf::{ShelfEffect, ShelfMsg, ShelfPreview};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::shelf::ShelfEntry;
use std::sync::Arc;

pub(super) fn reduce(inputs: &ReducerInputs, state: &mut AppState, msg: ShelfMsg) -> Vec<Effect> {
    match msg {
        ShelfMsg::Load { repo_id } => load(state, repo_id),
        ShelfMsg::Shelve { repo_id, request } => {
            if let Err(error) = request.validate() {
                warn(inputs, state, error.to_string());
                return Vec::new();
            }
            command(inputs, state, ShelfEffect::Shelve { repo_id, request })
        }
        ShelfMsg::Unshelve {
            repo_id,
            id,
            paths,
            keep,
        } => {
            if paths.as_ref().is_some_and(Vec::is_empty) {
                warn(
                    inputs,
                    state,
                    "Select at least one file to unshelve.".into(),
                );
                return Vec::new();
            }
            command(
                inputs,
                state,
                ShelfEffect::Unshelve {
                    repo_id,
                    id,
                    paths,
                    keep,
                },
            )
        }
        ShelfMsg::Delete { repo_id, id } => {
            command(inputs, state, ShelfEffect::Delete { repo_id, id })
        }
        ShelfMsg::Preview { repo_id, id, path } => {
            let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
                return Vec::new();
            };
            if repo
                .shelf
                .entry(&id)
                .and_then(|entry| entry.file(&path))
                .is_none()
            {
                return Vec::new();
            }
            repo.shelf.rev = repo.shelf.rev.wrapping_add(1);
            let request = repo.shelf.rev;
            repo.shelf.preview = Some(ShelfPreview {
                id: id.clone(),
                path: path.clone(),
                patch: Loadable::Loading,
                request,
            });
            vec![Effect::Shelf(ShelfEffect::Patch {
                repo_id,
                request,
                id,
                path,
            })]
        }
        ShelfMsg::ClosePreview { repo_id } => {
            if let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id)
                && repo.shelf.preview.take().is_some()
            {
                repo.shelf.rev = repo.shelf.rev.wrapping_add(1);
            }
            Vec::new()
        }
    }
}

fn warn(inputs: &ReducerInputs, state: &mut AppState, message: String) {
    util::push_notification(inputs, state, AppNotificationKind::Warning, message);
}

pub(super) fn load(state: &mut AppState, repo_id: RepoId) -> Vec<Effect> {
    let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    let request = repo.shelf.begin_load();
    vec![Effect::Shelf(ShelfEffect::Load { repo_id, request })]
}

/// Starts a shelf command, or refuses it while the repository is busy: the
/// command writes the working folder that another operation may be using.
fn command(inputs: &ReducerInputs, state: &mut AppState, effect: ShelfEffect) -> Vec<Effect> {
    let repo_id = effect.repo_id();
    let Some(repo) = state.repos.iter().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    if repo.local_actions_in_flight > 0 || repo.git_operation_in_flight() {
        warn(
            inputs,
            state,
            "Wait for the running Git operation to finish, then try the shelf again.".into(),
        );
        return Vec::new();
    }
    begin_local_action(state, repo_id);
    vec![Effect::Shelf(effect)]
}

/// Stores a list reply unless a newer request, a reset or a closed tab made
/// it stale.
pub(super) fn loaded(
    state: &mut AppState,
    repo_id: RepoId,
    request: u64,
    result: Result<Vec<ShelfEntry>, Error>,
) -> Vec<Effect> {
    let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    let shelf = &mut repo.shelf;
    if shelf.request != request {
        return Vec::new();
    }
    shelf.entries = match result {
        Ok(entries) => Loadable::Ready(Arc::new(entries)),
        // A backend without a shelf has nothing on it.
        Err(error) if matches!(error.kind(), ErrorKind::Unsupported(_)) => {
            Loadable::Ready(Arc::new(Vec::new()))
        }
        Err(error) => Loadable::Error(error.to_string()),
    };
    if let Some(preview) = &shelf.preview
        && shelf
            .entry(&preview.id)
            .and_then(|entry| entry.file(&preview.path))
            .is_none()
    {
        shelf.preview = None;
    }
    shelf.rev = shelf.rev.wrapping_add(1);
    repo.branch_sidebar_rev = repo.branch_sidebar_rev.wrapping_add(1);
    Vec::new()
}

pub(super) fn patch_loaded(
    state: &mut AppState,
    repo_id: RepoId,
    request: u64,
    result: Result<String, Error>,
) -> Vec<Effect> {
    let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    let Some(preview) = repo
        .shelf
        .preview
        .as_mut()
        .filter(|preview| preview.request == request)
    else {
        return Vec::new();
    };
    preview.patch = match result {
        Ok(text) => Loadable::Ready(text.into()),
        Err(error) => Loadable::Error(error.to_string()),
    };
    repo.shelf.rev = repo.shelf.rev.wrapping_add(1);
    Vec::new()
}
