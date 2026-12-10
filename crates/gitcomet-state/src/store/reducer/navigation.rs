use super::{effects, finalize_reduced_state, repo_management};
use crate::model::{
    AppState, NavigationOutcome, NavigationPublication, NavigationResult, NavigationTarget, RepoId,
};
use crate::msg::{Effect, NavigationMsg};
use crate::store::reducer::prepared::ReducerInputs;

/// Check the same destination during query capture and again under the write lock.
pub(super) fn destination(
    state: &AppState,
    message: &NavigationMsg,
) -> Option<(RepoId, NavigationTarget)> {
    let (repo_id, lifetime, target) = match message {
        NavigationMsg::Restore {
            repo_id,
            lifetime,
            target,
            cancellation,
            ..
        } => {
            if cancellation.is_cancelled() {
                return None;
            }
            (*repo_id, *lifetime, *target)
        }
        NavigationMsg::Cancel { request, origin } => {
            if !state.nav_result.is_some_and(|result| {
                result.request == *request
                    && result.outcome == NavigationOutcome::Applied
                    && result.through_visit >= state.nav_last_store_visit
            }) {
                return None;
            }
            (*origin)?
        }
        NavigationMsg::WindowVisit {
            repo_id, lifetime, ..
        } => (*repo_id, *lifetime, NavigationTarget::KeepHistory),
        NavigationMsg::Acknowledge { .. } | NavigationMsg::WindowInput { .. } => return None,
    };
    state.navigation_repo(repo_id, lifetime, target)?;
    Some((repo_id, target))
}

fn apply(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    target: NavigationTarget,
    enter: impl FnOnce(Option<RepoId>, RepoId) -> bool,
) -> Vec<Effect> {
    let unchanged = state.active_repo != Some(repo_id) && enter(state.active_repo, repo_id);
    let mut effects =
        repo_management::restore_navigation(inputs, state, repo_id, target, unchanged);
    effects::follow_history_selection(state, &mut effects);
    if let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) {
        repo.navigation.restored_selection_rev = Some(repo.history_state.selected_commit_rev);
        // The restored preview names its own revision independently of the selected row.
        repo.file_browser.pending_reopen = None;
        if target != NavigationTarget::KeepHistory {
            repo.set_reveal_target(None);
        }
    }
    finalize_reduced_state(state);
    effects
}

pub(in crate::store) fn reduce(
    inputs: &ReducerInputs,
    state: &mut AppState,
    message: NavigationMsg,
    enter: impl FnOnce(Option<RepoId>, RepoId) -> bool,
) -> Vec<Effect> {
    let destination = destination(state, &message);
    let (request, outcome) = match message {
        NavigationMsg::WindowInput {
            input,
            repo_id,
            lifetime,
        }
        | NavigationMsg::WindowVisit {
            input,
            repo_id,
            lifetime,
        } => {
            let effects = destination
                .filter(|_| state.active_repo != Some(repo_id))
                .map_or_else(Vec::new, |(_, target)| {
                    apply(inputs, state, repo_id, target, enter)
                });
            state.record_window_input(input, repo_id, lifetime);
            if destination.is_some() {
                state.mark_deliberate_visit();
            }
            return effects;
        }
        NavigationMsg::Acknowledge { request } => {
            state.nav_ack = Some(request);
            state.nav_ack_through = state.nav_visit_seq;
            return Vec::new();
        }
        NavigationMsg::Restore {
            request,
            cancellation,
            ..
        } => {
            state.nav_publication = destination.map(|_| NavigationPublication(cancellation));
            let outcome = if destination.is_some() {
                NavigationOutcome::Applied
            } else {
                NavigationOutcome::Declined
            };
            (request, outcome)
        }
        NavigationMsg::Cancel { request, .. } => {
            if state
                .nav_result
                .is_some_and(|result| result.request == request)
            {
                state.nav_publication = None;
            }
            if destination.is_none() {
                return Vec::new();
            }
            (request, NavigationOutcome::Declined)
        }
    };
    let effects = destination.map_or_else(Vec::new, |(repo_id, target)| {
        apply(inputs, state, repo_id, target, enter)
    });
    state.nav_result = Some(NavigationResult {
        request,
        outcome,
        through_visit: state.nav_visit_seq,
    });
    effects
}
