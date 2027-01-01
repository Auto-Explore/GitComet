use super::{effects, finalize_reduced_state, repo_management};
use crate::model::{
    AppState, NavigationOutcome, NavigationPublication, NavigationResult, NavigationTarget, RepoId,
};
use crate::msg::{Effect, NavigationMsg};
use crate::store::reducer::prepared::ReducerInputs;
use gitcomet_core::domain::DiffTarget;

#[derive(Clone, Copy)]
pub(super) struct Destination<'a> {
    pub(super) history: NavigationTarget,
    pub(super) stream_file: Option<&'a DiffTarget>,
}

impl Destination<'_> {
    pub(super) fn seek(
        self,
        repo: &mut crate::model::RepoState,
    ) -> Option<crate::model::MainViewSnapshot> {
        let history = &mut repo.navigation.main_history;
        match self.history {
            NavigationTarget::HistoryEntry(id) => {
                let mut snapshot = history.seek(id)?;
                if let Some(file) = self.stream_file {
                    snapshot.diff_target = Some(file.clone());
                }
                Some(snapshot)
            }
            NavigationTarget::HistoryRoot => Some(history.seek_root()),
            NavigationTarget::KeepHistory => None,
        }
    }
}

fn viewed_file<'a>(
    state: &AppState,
    repo_id: RepoId,
    target: NavigationTarget,
    message: &'a NavigationMsg,
) -> Option<&'a DiffTarget> {
    use crate::model::{DiffSelectionMode, StreamScope};
    let NavigationMsg::Restore {
        stream_file: Some(file),
        ..
    } = message
    else {
        return None;
    };
    let NavigationTarget::HistoryEntry(id) = target else {
        return None;
    };
    let repo = state.repos.iter().find(|repo| repo.id == repo_id)?;
    let snapshot = repo.navigation.main_history.get(id)?;
    if state.diff_selection_mode != DiffSelectionMode::Single || snapshot.content_preview {
        return None;
    }
    let scope = StreamScope::for_file(snapshot.diff_target.as_ref()?)?;
    if StreamScope::for_file(file).as_ref() != Some(&scope) {
        return None;
    }
    // A worktree may have changed since departure. Only immutable revisions
    // can safely reuse a saved path before their changed files have arrived.
    let immutable = matches!(
        scope,
        StreamScope::Commit { .. } | StreamScope::Range { to: Some(_), .. }
    );
    (repo.stream_scope(file).is_some()
        || (immutable && repo.history_state.listed_files(file).is_none()))
    .then_some(file)
}

/// Check the same destination during query capture and again under the write lock.
pub(super) fn destination<'a>(
    state: &AppState,
    message: &'a NavigationMsg,
) -> Option<(RepoId, Destination<'a>)> {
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
    let target = state.navigation_target(repo_id, lifetime, target)?;
    Some((
        repo_id,
        Destination {
            history: target,
            stream_file: viewed_file(state, repo_id, target, message),
        },
    ))
}

fn apply(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    target: Destination<'_>,
    enter: impl FnOnce(Option<RepoId>, RepoId) -> bool,
) -> Vec<Effect> {
    let unchanged = state.active_repo != Some(repo_id) && enter(state.active_repo, repo_id);
    let mut effects =
        repo_management::restore_navigation(inputs, state, repo_id, target, unchanged);
    effects::follow_history_selection(state, &mut effects);
    super::withhold_stream_owned_loads(state, &mut effects);
    if target.history != NavigationTarget::KeepHistory
        && let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id)
    {
        // The restored preview names its own revision independently of the selected row.
        repo.file_browser.pending_reopen = None;
        repo.set_reveal_target(None);
        effects::hold_restored_selection(repo);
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
            ref cancellation,
            ..
        } => {
            state.nav_publication =
                destination.map(|_| NavigationPublication(cancellation.clone()));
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
