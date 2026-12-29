//! Keeping a first-level submodule's checkout on the commit its parent
//! records: the prompt a guarded discard or update opens, its answers, and
//! the notices that say which checkouts moved.

use super::prepared::ReducerInputs;
use super::util::push_notification;
use crate::model::{
    AppNotificationKind, AppState, LoadKind, Loadable, RepoId, SubmoduleCheckoutOperation,
    SubmoduleCheckoutPrompt, SubmoduleSettings,
};
use crate::msg::{Effect, RepoActionKind, RepoPathList};
use gitcomet_core::domain::{SubmodulePointer, short_commit_id};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::submodule_checkout::{
    DiscardTarget, SubmoduleCheckoutPolicy, SubmoduleCheckoutReport, SubmoduleFollowReport,
};
use std::path::{Path, PathBuf};

pub(super) fn set_settings(state: &mut AppState, settings: SubmoduleSettings) -> Vec<Effect> {
    state.submodule_settings = settings;
    Vec::new()
}

pub(super) fn update_to_recorded(
    state: &mut AppState,
    repo_id: RepoId,
    path: PathBuf,
) -> Vec<Effect> {
    run(
        state,
        repo_id,
        SubmoduleCheckoutOperation::UpdateToRecorded { path },
        SubmoduleCheckoutPolicy::Guarded,
    )
}

pub(super) fn answer(
    state: &mut AppState,
    prompt: SubmoduleCheckoutPrompt,
    policy: SubmoduleCheckoutPolicy,
) -> Vec<Effect> {
    dismiss(state, &prompt);
    if !state.repos.iter().any(|repo| repo.id == prompt.repo_id) {
        return Vec::new();
    }
    run(state, prompt.repo_id, prompt.operation, policy)
}

fn run(
    state: &mut AppState,
    repo_id: RepoId,
    operation: SubmoduleCheckoutOperation,
    policy: SubmoduleCheckoutPolicy,
) -> Vec<Effect> {
    super::begin_local_action(state, repo_id);
    vec![match operation {
        SubmoduleCheckoutOperation::Discard { paths, target } => {
            Effect::DiscardWorktreeChangesPaths {
                repo_id,
                paths,
                submodules: policy,
                target,
            }
        }
        SubmoduleCheckoutOperation::UpdateToRecorded { path } => {
            Effect::UpdateSubmoduleToRecorded {
                repo_id,
                path,
                policy,
            }
        }
    }]
}

pub(super) fn dismiss(state: &mut AppState, prompt: &SubmoduleCheckoutPrompt) {
    if state.submodule_checkout_prompt.as_ref() == Some(prompt) {
        state.submodule_checkout_prompt = None;
    }
}

/// Opens the prompt when the guard stopped `action`; returns whether it did,
/// so the action finishes as answered rather than failed.
pub(super) fn open_prompt_if_blocked(
    state: &mut AppState,
    repo_id: RepoId,
    action: RepoActionKind,
    paths: &RepoPathList,
    result: &Result<(), Error>,
) -> bool {
    let Err(error) = result else {
        return false;
    };
    let ErrorKind::SubmoduleCheckoutBlocked(blocked) = error.kind() else {
        return false;
    };
    let operation = match (action, paths.as_slice()) {
        (RepoActionKind::DiscardWorktreeChangesPath, paths) => {
            SubmoduleCheckoutOperation::Discard {
                paths: paths.to_vec(),
                target: DiscardTarget::Index,
            }
        }
        (RepoActionKind::DiscardWorktreeChangesPaths(target), paths) => {
            SubmoduleCheckoutOperation::Discard {
                paths: paths.to_vec(),
                target,
            }
        }
        (RepoActionKind::UpdateSubmoduleToRecorded, [path]) => {
            SubmoduleCheckoutOperation::UpdateToRecorded { path: path.clone() }
        }
        _ => return false,
    };
    if !state.repos.iter().any(|repo| repo.id == repo_id) {
        return true;
    }
    let generation = state.submodule_checkout_prompt_generation.wrapping_add(1);
    state.submodule_checkout_prompt_generation = generation;
    state.submodule_checkout_prompt = Some(SubmoduleCheckoutPrompt {
        generation,
        repo_id,
        operation,
        risks: blocked.0.clone(),
    });
    true
}

pub(super) fn checkout_reported(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    report: SubmoduleCheckoutReport,
) -> Vec<Effect> {
    if !state.repos.iter().any(|repo| repo.id == repo_id) {
        return Vec::new();
    }
    // One notice, so the steps read in the order they ran.
    let notices = report_notices(&report);
    if !notices.is_empty() {
        push_notification(inputs, state, AppNotificationKind::Info, notices.join(". "));
    }
    reload_submodules(state, repo_id, !report.checked_out.is_empty())
}

pub(super) fn pointers_followed(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    report: SubmoduleFollowReport,
) -> Vec<Effect> {
    if !state.repos.iter().any(|repo| repo.id == repo_id) {
        return Vec::new();
    }
    if !report.checked_out.is_empty() {
        push_notification(
            inputs,
            state,
            AppNotificationKind::Info,
            checked_out_notice(&report.checked_out),
        );
    }
    for pointer in &report.left_with_changes {
        push_notification(
            inputs,
            state,
            AppNotificationKind::Info,
            format!(
                "{} has uncommitted changes, so it stays where it is instead of moving to {}",
                name(&pointer.path),
                short_commit_id(pointer.commit.as_ref())
            ),
        );
    }
    for pointer in &report.awaiting_approval {
        push_notification(
            inputs,
            state,
            AppNotificationKind::Info,
            format!(
                "{} stays where it is: {} comes from a local folder you have not approved. Use Update submodules to review it",
                name(&pointer.path),
                short_commit_id(pointer.commit.as_ref())
            ),
        );
    }
    for (pointer, reason) in &report.failed {
        push_notification(
            inputs,
            state,
            AppNotificationKind::Error,
            format!(
                "Could not check out {} at {}: {reason}",
                name(&pointer.path),
                short_commit_id(pointer.commit.as_ref())
            ),
        );
    }
    reload_submodules(state, repo_id, !report.checked_out.is_empty())
}

/// A listed submodule whose checkout moved now shows stale drift. Reloaded
/// as a submodule command's list is: an action finishing after this report
/// cancels the load, and its sidebar refresh then asks again.
fn reload_submodules(state: &mut AppState, repo_id: RepoId, moved: bool) -> Vec<Effect> {
    let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    if !moved || !matches!(repo.submodules, Loadable::Ready(_)) {
        return Vec::new();
    }
    repo.set_submodules(Loadable::Loading);
    if repo.loads_in_flight.request(LoadKind::Submodules) {
        vec![Effect::LoadSubmodules { repo_id }]
    } else {
        Vec::new()
    }
}

pub(super) fn forget_repo(state: &mut AppState, repo_id: RepoId) {
    if state
        .submodule_checkout_prompt
        .as_ref()
        .is_some_and(|prompt| prompt.repo_id == repo_id)
    {
        state.submodule_checkout_prompt = None;
    }
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn checked_out_notice(pointers: &[SubmodulePointer]) -> String {
    let at = |pointer: &SubmodulePointer| {
        format!(
            "{} at {}",
            name(&pointer.path),
            short_commit_id(pointer.commit.as_ref())
        )
    };
    match pointers {
        [pointer] => format!("Checked out {}", at(pointer)),
        pointers => format!(
            "Checked out submodules {}",
            pointers.iter().map(at).collect::<Vec<_>>().join(", ")
        ),
    }
}

fn report_notices(report: &SubmoduleCheckoutReport) -> Vec<String> {
    let mut notices = Vec::new();
    for path in &report.stashed {
        notices.push(format!("Stashed the changes in {} first", name(path)));
    }
    for (path, branch) in &report.kept_on_branch {
        notices.push(format!(
            "Kept the commit {} was on as branch {branch}",
            name(path)
        ));
    }
    if !report.checked_out.is_empty() {
        notices.push(checked_out_notice(&report.checked_out));
    }
    notices
}
