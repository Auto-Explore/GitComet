use super::diff_selection;
use super::prepared::ReducerInputs;
use crate::model::{
    AppState, DiffFollowRow, DiffFollowStage, DiffFollowTarget, Loadable, PendingDiffFollow,
    RepoId, RepoState,
};
use crate::msg::Effect;
use gitcomet_core::domain::{CommitDetails, CommitFileChange, CommitId, DiffTarget};
use std::path::Path;

pub(super) fn arm(repo: &mut RepoState, commit_id: &CommitId, target: DiffFollowTarget) {
    let follows = match target {
        DiffFollowTarget::SameFile => shows_followable_diff_of_another_commit(repo, commit_id),
        // Asked for by name, so it does not depend on what is open.
        DiffFollowTarget::InFolder { .. } => true,
    };
    repo.history_state.pending_diff_follow = follows.then(|| PendingDiffFollow {
        commit_id: commit_id.clone(),
        diff_target_rev: repo.diff_state.diff_target_rev,
        stage: DiffFollowStage::AwaitingDetails,
        target,
    });
}

/// What the standing folder follow for `commit_id` owes, if there is one.
pub(super) fn folder_follow_owes_step(repo: &RepoState, commit_id: &CommitId) -> Option<bool> {
    let pending = repo.history_state.pending_diff_follow.as_ref()?;
    match pending.target {
        DiffFollowTarget::InFolder { owes_step, .. } if pending.commit_id == *commit_id => {
            Some(owes_step)
        }
        _ => None,
    }
}

pub(super) fn set_owes_step(repo: &mut RepoState, owes: bool) {
    if let Some(PendingDiffFollow {
        target: DiffFollowTarget::InFolder { owes_step, .. },
        ..
    }) = &mut repo.history_state.pending_diff_follow
    {
        *owes_step = owes;
    }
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

pub(super) fn cancel(repo: &mut RepoState) {
    repo.history_state.pending_diff_follow = None;
}

/// The selection the follow is for still stands, and so does the diff it
/// started from. The target's revision misses a change of view alone, such
/// as the same file opened as full content, which ends a same-file follow.
fn answers_selection_and_open_diff(repo: &RepoState, pending: &PendingDiffFollow) -> bool {
    repo.history_state.selected_commit.as_ref() == Some(&pending.commit_id)
        && repo.diff_state.diff_target_rev == pending.diff_target_rev
        && match pending.target {
            DiffFollowTarget::SameFile => {
                shows_followable_diff_of_another_commit(repo, &pending.commit_id)
            }
            DiffFollowTarget::InFolder { .. } => true,
        }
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
    let (target, awaits_row) = match &pending.target {
        DiffFollowTarget::SameFile => {
            let shown = repo.diff_state.diff_target.as_ref();
            let target = shown.and_then(|diff| same_file_target(diff, details));
            let awaits_row = target.is_none();
            (target, awaits_row)
        }
        DiffFollowTarget::InFolder { folder, .. } => {
            (None, first_change_inside(details, folder).is_some())
        }
    };
    match awaits_row {
        false => repo.history_state.pending_diff_follow = None,
        true => {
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

fn first_change_inside<'a>(
    details: &'a CommitDetails,
    folder: &Path,
) -> Option<&'a CommitFileChange> {
    details.files.iter().find(|change| change.is_inside(folder))
}

/// The folder's first file when the list draws no row for any of them.
fn undrawn_row(repo: &RepoState, answered: &PendingDiffFollow) -> Option<DiffFollowRow> {
    let DiffFollowTarget::InFolder { folder, .. } = &answered.target else {
        return None;
    };
    let details = repo.history_state.commit_details.ready()?;
    let change = (details.id == answered.commit_id)
        .then(|| first_change_inside(details, folder))
        .flatten()?;
    Some(DiffFollowRow {
        path: change.path.clone(),
        old_path: change.old_path.clone(),
    })
}

pub(super) fn follow_to_first_row(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    answered: PendingDiffFollow,
    first_row: Option<DiffFollowRow>,
) -> Vec<Effect> {
    let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    if repo.history_state.pending_diff_follow.as_ref() != Some(&answered) {
        return Vec::new();
    }
    repo.history_state.pending_diff_follow = None;
    if !answers_selection_and_open_diff(repo, &answered) {
        return Vec::new();
    }
    let Some(row) = first_row.or_else(|| undrawn_row(repo, &answered)) else {
        return Vec::new();
    };
    let target = DiffTarget::commit(answered.commit_id, row.path).with_old_path(row.old_path);
    diff_selection::select_diff(inputs, state, repo_id, target)
}
