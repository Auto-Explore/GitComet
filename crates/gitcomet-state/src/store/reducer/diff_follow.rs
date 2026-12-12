use super::diff_selection;
use super::prepared::ReducerInputs;
use crate::model::{
    AppState, DiffFollowRow, DiffFollowStage, Loadable, PendingDiffFollow, RepoId, RepoState,
};
use crate::msg::Effect;
use gitcomet_core::domain::{CommitDetails, CommitId, DiffTarget};

pub(super) fn arm(repo: &mut RepoState, commit_id: &CommitId) {
    repo.history_state.pending_diff_follow =
        shows_followable_diff_of_another_commit(repo, commit_id).then(|| PendingDiffFollow {
            commit_id: commit_id.clone(),
            diff_target_rev: repo.diff_state.diff_target_rev,
            stage: DiffFollowStage::AwaitingDetails,
        });
}

fn shows_followable_diff_of_another_commit(repo: &RepoState, commit_id: &CommitId) -> bool {
    let diff = &repo.diff_state;
    !diff.content_preview
        && !diff.edit_mode
        && diff.inline_submodule_diff.is_none()
        && matches!(
            &diff.diff_target,
            Some(DiffTarget::Commit { commit_id: shown, .. }) if shown != commit_id
        )
}

/// A replay of a navigation snapshot restores its own diff.
pub(super) fn cancel(repo: &mut RepoState) {
    repo.history_state.pending_diff_follow = None;
}

/// The selection the follow is for still stands, and so does the diff it
/// started from. The target's revision misses a change of view alone, such
/// as the same file opened as full content.
fn answers_selection_and_open_diff(repo: &RepoState, pending: &PendingDiffFollow) -> bool {
    repo.history_state.selected_commit.as_ref() == Some(&pending.commit_id)
        && repo.diff_state.diff_target_rev == pending.diff_target_rev
        && shows_followable_diff_of_another_commit(repo, &pending.commit_id)
}

pub(super) fn settle_loaded(repo: &mut RepoState) -> Option<DiffTarget> {
    let pending = repo.history_state.pending_diff_follow.as_ref()?;
    if !answers_selection_and_open_diff(repo, pending) {
        repo.history_state.pending_diff_follow = None;
        return None;
    }
    let details = match &repo.history_state.commit_details {
        Loadable::Ready(details) => details,
        // A failed load answers nothing, and nothing else will.
        Loadable::Error(_) => {
            repo.history_state.pending_diff_follow = None;
            return None;
        }
        Loadable::NotLoaded | Loadable::Loading => return None,
    };
    if pending.stage != DiffFollowStage::AwaitingDetails || details.id != pending.commit_id {
        return None;
    }
    let target = repo
        .diff_state
        .diff_target
        .as_ref()
        .and_then(|diff| same_file_target(diff, details));
    match &target {
        Some(_) => repo.history_state.pending_diff_follow = None,
        None => {
            if let Some(pending) = repo.history_state.pending_diff_follow.as_mut() {
                pending.stage = DiffFollowStage::AwaitingFirstRow;
            }
        }
    }
    target
}

pub(super) fn settle(inputs: &ReducerInputs, state: &mut AppState, repo_id: RepoId) -> Vec<Effect> {
    let Some(target) = state
        .repos
        .iter_mut()
        .find(|repo| repo.id == repo_id)
        .and_then(settle_loaded)
    else {
        return Vec::new();
    };
    diff_selection::select_diff(inputs, state, repo_id, target)
}

fn same_file_target(diff: &DiffTarget, details: &CommitDetails) -> Option<DiffTarget> {
    let DiffTarget::Commit { path, old_path, .. } = diff else {
        return None;
    };
    let same_path = details.files.iter().find(|change| change.path == *path);
    let across_rename = || {
        details.files.iter().find(|change| {
            change.old_path.as_ref() == Some(path) || old_path.as_ref() == Some(&change.path)
        })
    };
    let change = same_path.or_else(across_rename)?;
    Some(
        DiffTarget::commit(details.id.clone(), change.path.clone())
            .with_old_path(change.old_path.clone()),
    )
}

pub(super) fn follow_to_first_row(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    commit_id: CommitId,
    diff_target_rev: u64,
    first_row: Option<DiffFollowRow>,
) -> Vec<Effect> {
    let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    let answered = PendingDiffFollow {
        commit_id: commit_id.clone(),
        diff_target_rev,
        stage: DiffFollowStage::AwaitingFirstRow,
    };
    if repo.history_state.pending_diff_follow.as_ref() != Some(&answered) {
        return Vec::new();
    }
    repo.history_state.pending_diff_follow = None;
    if !answers_selection_and_open_diff(repo, &answered) {
        return Vec::new();
    }
    let Some(row) = first_row else {
        return Vec::new();
    };
    let target = DiffTarget::commit(commit_id, row.path).with_old_path(row.old_path);
    diff_selection::select_diff(inputs, state, repo_id, target)
}
