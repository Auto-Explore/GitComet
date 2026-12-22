//! A commit in a submodule tab that its parent records too: commit the
//! submodule, record the new commit in the parent alone, then push the
//! submodule and only after it the parent.

use super::prepared::ReducerInputs;
use super::util::push_notification;
use super::{actions_emit_effects, begin_commit_action};
use crate::model::{
    AppNotificationKind, AppState, AuthRetryOperation, CommitRequest, LinkedCommit,
    LinkedCommitStage, LinkedPushChoice, LinkedPushPrompt, RepoId, SubmoduleRecord,
    SubmoduleShelve,
};
use crate::msg::{Effect, RepoCommandKind};
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::domain::short_commit_id;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::large_files::LargeFileCommand;
use gitcomet_core::services::{
    CommandOutput, CommitOperationOutcome, CommitPushGuard, GitHooks, PullMode,
    SafePushAfterCommitContext, SafePushAfterCommitDecision,
};

/// Commits `child`, recorded in its parent unless the parent's tab is gone
/// or another linked commit still runs, which a notice says.
pub(super) fn commit(
    inputs: &ReducerInputs,
    state: &mut AppState,
    child: RepoId,
    request: CommitRequest,
    parent_message: &str,
    shelve: Option<SubmoduleShelve>,
) -> Vec<Effect> {
    let linked = start(inputs, state, child, &request, parent_message);
    // The plan pushes the submodule itself, after the parent records it.
    let request = CommitRequest {
        push_after_commit: request.push_after_commit && !linked,
        ..request
    };
    super::auth::commit(state, child, request, shelve)
}

fn start(
    inputs: &ReducerInputs,
    state: &mut AppState,
    child: RepoId,
    request: &CommitRequest,
    parent_message: &str,
) -> bool {
    // The form never links an amend: its pushes would need the amend's
    // lease, and the parent recorded the commit it replaces.
    if request.amend {
        return false;
    }
    let Some(tab) = state.submodule_parent_tab(child) else {
        return false;
    };
    if let Some(running) = &state.linked_commit {
        let notice = format!(
            "{} is committed without recording it in {}: the commit in {} is still being recorded and pushed.",
            repo_name(state, child),
            repo_name(state, tab.parent),
            repo_name(state, running.child)
        );
        push_notification(inputs, state, AppNotificationKind::Info, notice);
        return false;
    }
    state.linked_commit = Some(LinkedCommit::new(child, tab, request, parent_message));
    true
}

fn repo_name(state: &AppState, repo_id: RepoId) -> String {
    state
        .repo_name(repo_id)
        .unwrap_or_else(|| "the repository".to_string())
}

fn end(inputs: &ReducerInputs, state: &mut AppState, notice: Option<String>) {
    state.linked_commit = None;
    if let Some(notice) = notice {
        push_notification(inputs, state, AppNotificationKind::Info, notice);
    }
}

fn set_stage(state: &mut AppState, stage: LinkedCommitStage) {
    if let Some(plan) = state.linked_commit.as_mut() {
        plan.stage = stage;
    }
}

fn record(state: &mut AppState, plan: &LinkedCommit, record: SubmoduleRecord) -> Vec<Effect> {
    begin_commit_action(state, plan.parent);
    vec![Effect::RecordSubmoduleCommit {
        repo_id: plan.parent,
        path: plan.path.clone(),
        record,
        hooks: plan.hooks,
        // The store fills in the identity configured for the parent.
        identity: None,
    }]
}

fn push(
    inputs: &ReducerInputs,
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    plan: &LinkedCommit,
    repo_id: RepoId,
    commit: Option<&CommitOperationOutcome>,
) -> Vec<Effect> {
    let guard = plan.push_guard(repo_id, None);
    if let Some(commit) = commit {
        return super::auth::push_after_commit_of(
            inputs,
            repos,
            state,
            repo_id,
            SafePushAfterCommitContext {
                guard,
                amend: false,
                local_branch: commit.local_branch.clone(),
                pre_head: commit.pre_head.clone(),
                post_head: commit.post_head.clone(),
                hooks: plan.hooks,
            },
        );
    }
    let local_branch = match &guard {
        CommitPushGuard::Disabled => return actions_emit_effects::push(repos, state, repo_id),
        CommitPushGuard::Expected(expected) => Some(expected.local_branch.clone()),
        CommitPushGuard::CheckDefault => state
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .and_then(|repo| repo.head_branch.ready())
            .map(ToString::to_string),
    };
    actions_emit_effects::safe_push_after_commit(
        state,
        repo_id,
        SafePushAfterCommitContext {
            guard,
            amend: false,
            local_branch,
            pre_head: None,
            post_head: None,
            hooks: GitHooks::Run,
        },
        true,
    )
}

fn push_child(
    inputs: &ReducerInputs,
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    plan: &LinkedCommit,
) -> Vec<Effect> {
    set_stage(state, LinkedCommitStage::PushChild);
    push(
        inputs,
        repos,
        state,
        plan,
        plan.child,
        plan.child_commit.as_ref(),
    )
}

/// Whether the sign-in prompt now open retries the plan's current step,
/// whose result comes back here then.
fn retried_by_auth_prompt(state: &AppState, plan: &LinkedCommit) -> bool {
    state
        .auth_prompt
        .as_ref()
        .is_some_and(|prompt| waits_for(plan, &prompt.operation))
}

/// The submodule's own commit finished.
pub(super) fn child_commit_finished(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    result: &Result<CommitOperationOutcome, Error>,
) -> Vec<Effect> {
    let Some(plan) = state.linked_commit.clone() else {
        return Vec::new();
    };
    if plan.child != repo_id || plan.stage != LinkedCommitStage::CommitChild {
        return Vec::new();
    }
    match result {
        Ok(commit) => {
            let plan = LinkedCommit {
                child_commit: Some(commit.clone()),
                stage: LinkedCommitStage::RecordInParent,
                ..plan
            };
            let message = plan.parent_message.clone();
            state.linked_commit = Some(plan.clone());
            let guard = plan.push_guard(plan.parent, None);
            record(state, &plan, SubmoduleRecord::New { message, guard })
        }
        // A signing passphrase or sign-in retries the commit from its prompt.
        Err(_) if retried_by_auth_prompt(state, &plan) => Vec::new(),
        Err(_) => {
            let notice = format!(
                "Nothing was recorded in {} because the commit in {} failed.",
                repo_name(state, plan.parent),
                repo_name(state, plan.child)
            );
            end(inputs, state, Some(notice));
            Vec::new()
        }
    }
}

/// The parent recorded, or recorded again, the submodule.
pub(super) fn recorded(
    inputs: &ReducerInputs,
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    result: Result<CommitOperationOutcome, Error>,
) -> Vec<Effect> {
    let plan = state
        .linked_commit
        .clone()
        .filter(|plan| plan.parent == repo_id);
    let amend = plan
        .as_ref()
        .is_some_and(|plan| plan.stage == LinkedCommitStage::RerecordInParent);
    let mut effects = actions_emit_effects::commit_finished(
        inputs,
        state,
        repo_id,
        result.as_ref().map(|_| ()).map_err(Clone::clone),
        amend,
        false,
    );
    let Some(plan) = plan.filter(|plan| {
        matches!(
            plan.stage,
            LinkedCommitStage::RecordInParent | LinkedCommitStage::RerecordInParent
        )
    }) else {
        return effects;
    };
    let (child, parent) = (repo_name(state, plan.child), repo_name(state, plan.parent));
    let Ok(commit) = result else {
        let notice = format!(
            "{child} is committed, but recording it in {parent} failed. Stage {} in {parent} and commit to record it.",
            plan.path.display()
        );
        end(inputs, state, Some(notice));
        return effects;
    };
    if !plan.push {
        let notice = match commit.post_head.as_ref() {
            Some(head) => format!(
                "Recorded {child} in {parent} as {}",
                short_commit_id(head.as_ref())
            ),
            None => format!("Recorded {child} in {parent}"),
        };
        end(inputs, state, Some(notice));
        return effects;
    }
    let plan = LinkedCommit {
        parent_commit: Some(commit),
        // A re-record follows a rebase, which rewrote the submodule commit.
        child_commit: if amend { None } else { plan.child_commit },
        ..plan
    };
    state.linked_commit = Some(plan.clone());
    effects.extend(push_child(inputs, repos, state, &plan));
    effects
}

/// The plan's own step whose sign-in, now open, retries it.
fn waits_for(plan: &LinkedCommit, operation: &AuthRetryOperation) -> bool {
    let pushing = plan.pushing();
    match operation {
        AuthRetryOperation::Commit { repo_id, .. } => {
            plan.stage == LinkedCommitStage::CommitChild && *repo_id == plan.child
        }
        AuthRetryOperation::SafePushAfterCommit { repo_id, .. } => pushing == Some(*repo_id),
        AuthRetryOperation::RepoCommand { repo_id, command } => match command {
            RepoCommandKind::Pull { .. } => {
                matches!(plan.stage, LinkedCommitStage::ReconcileChild { .. })
                    && *repo_id == plan.child
            }
            command => pushes(command) && pushing == Some(*repo_id),
        },
        _ => false,
    }
}

/// The pushes a pushing stage waits on: its own, git-annex's push where
/// annex takes over, and the guard's replays.
fn pushes(command: &RepoCommandKind) -> bool {
    matches!(
        command,
        RepoCommandKind::Push
            | RepoCommandKind::PushAfterCommit { .. }
            | RepoCommandKind::PushSubmodules { .. }
            | RepoCommandKind::LargeFile {
                command: LargeFileCommand::AnnexPush { .. },
            }
    )
}

/// Commit & Push's preflight for a push of the plan finished.
pub(super) fn safe_push_finished(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    result: &Result<SafePushAfterCommitDecision, Error>,
) {
    let Some(plan) = state.linked_commit.clone() else {
        return;
    };
    let reason = match result {
        Ok(SafePushAfterCommitDecision::Push { .. })
        | Ok(SafePushAfterCommitDecision::PushSetUpstream { .. }) => return,
        Ok(SafePushAfterCommitDecision::Blocked { summary, .. }) => summary.clone(),
        Err(error) => error.to_string(),
    };
    push_failed(inputs, state, &plan, repo_id, reason);
}

/// A push of the plan failed before or while it ran.
fn push_failed(
    inputs: &ReducerInputs,
    state: &mut AppState,
    plan: &LinkedCommit,
    repo_id: RepoId,
    reason: String,
) {
    if retried_by_auth_prompt(state, plan) {
        return;
    }
    match plan.stage {
        LinkedCommitStage::PushChild if repo_id == plan.child => {
            set_stage(state, LinkedCommitStage::PushStopped);
            let generation = state.linked_push_prompt_generation.wrapping_add(1);
            state.linked_push_prompt_generation = generation;
            state.linked_push_prompt = Some(LinkedPushPrompt {
                generation,
                child: plan.child,
                parent: plan.parent,
                error: reason,
            });
        }
        // The parent's push failure shows as any push failure does.
        LinkedCommitStage::PushParent if repo_id == plan.parent => end(inputs, state, None),
        _ => {}
    }
}

/// A push or pull in one of the plan's repositories finished.
pub(super) fn command_finished(
    inputs: &ReducerInputs,
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    command: &RepoCommandKind,
    result: &Result<CommandOutput, Error>,
) -> Vec<Effect> {
    let Some(plan) = state.linked_commit.clone() else {
        return Vec::new();
    };
    match (&plan.stage, command) {
        (LinkedCommitStage::PushChild | LinkedCommitStage::PushParent, command)
            if pushes(command) =>
        {
            pushed(inputs, repos, state, &plan, repo_id, command, result)
        }
        (LinkedCommitStage::ReconcileChild { rebase }, RepoCommandKind::Pull { .. })
            if repo_id == plan.child =>
        {
            pulled(inputs, repos, state, &plan, *rebase, result)
        }
        _ => Vec::new(),
    }
}

fn pushed(
    inputs: &ReducerInputs,
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    plan: &LinkedCommit,
    repo_id: RepoId,
    command: &RepoCommandKind,
    result: &Result<CommandOutput, Error>,
) -> Vec<Effect> {
    let Some(pushing) = plan.pushing().filter(|pushing| *pushing == repo_id) else {
        return Vec::new();
    };
    match result {
        // The guard's "Push submodules first" runs the push again after this.
        Ok(_) if matches!(command, RepoCommandKind::PushSubmodules { .. }) => Vec::new(),
        Ok(_) if pushing == plan.child => {
            set_stage(state, LinkedCommitStage::PushParent);
            push(
                inputs,
                repos,
                state,
                plan,
                plan.parent,
                plan.parent_commit.as_ref(),
            )
        }
        Ok(_) => {
            let notice = format!(
                "Pushed {}, then {}",
                repo_name(state, plan.child),
                repo_name(state, plan.parent)
            );
            end(inputs, state, Some(notice));
            Vec::new()
        }
        // The guard's prompt took the push over; its answers run it again,
        // and dismissing it ends the plan.
        Err(error) if matches!(error.kind(), ErrorKind::UnpushedSubmodulePointers(_)) => Vec::new(),
        Err(error) => {
            push_failed(inputs, state, plan, repo_id, error.to_string());
            Vec::new()
        }
    }
}

fn pulled(
    inputs: &ReducerInputs,
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    plan: &LinkedCommit,
    rebase: bool,
    result: &Result<CommandOutput, Error>,
) -> Vec<Effect> {
    if let Err(error) = result {
        if !retried_by_auth_prompt(state, plan) {
            let notice = format!(
                "Pulling {} stopped, so nothing was pushed: {error}",
                repo_name(state, plan.child)
            );
            end(inputs, state, Some(notice));
        }
        return Vec::new();
    }
    if rebase
        && let Some(expected) = plan
            .parent_commit
            .as_ref()
            .and_then(|c| c.post_head.clone())
    {
        set_stage(state, LinkedCommitStage::RerecordInParent);
        let guard = plan.push_guard(plan.parent, Some(&expected));
        return record(state, plan, SubmoduleRecord::Amend { expected, guard });
    }
    // After a merge the recorded commit is part of what gets pushed.
    let plan = LinkedCommit {
        child_commit: None,
        ..plan.clone()
    };
    state.linked_commit = Some(plan.clone());
    push_child(inputs, repos, state, &plan)
}

pub(super) fn answer_push_prompt(
    inputs: &ReducerInputs,
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    prompt: LinkedPushPrompt,
    choice: LinkedPushChoice,
) -> Vec<Effect> {
    if state.linked_push_prompt.as_ref() == Some(&prompt) {
        state.linked_push_prompt = None;
    }
    let Some(plan) = state.linked_commit.clone() else {
        return Vec::new();
    };
    if plan.child != prompt.child || plan.stage != LinkedCommitStage::PushStopped {
        return Vec::new();
    }
    let rebase = match choice {
        LinkedPushChoice::KeepLocal => {
            let notice = format!(
                "{child} and {} keep their commits local. Push {child} before {}.",
                repo_name(state, plan.parent),
                repo_name(state, plan.parent),
                child = repo_name(state, plan.child),
            );
            end(inputs, state, Some(notice));
            return Vec::new();
        }
        LinkedPushChoice::Rebase => true,
        LinkedPushChoice::Merge => false,
    };
    set_stage(state, LinkedCommitStage::ReconcileChild { rebase });
    let mode = if rebase {
        PullMode::Rebase
    } else {
        PullMode::Merge
    };
    actions_emit_effects::pull(repos, state, plan.child, mode)
}

/// A cancelled sign-in ends the step that asked for it, and with it the
/// plan: the rest would run out of order.
pub(super) fn auth_cancelled(state: &mut AppState, operation: &AuthRetryOperation) {
    if state
        .linked_commit
        .as_ref()
        .is_some_and(|plan| waits_for(plan, operation))
    {
        state.linked_commit = None;
    }
}

/// Dismissing the unpushed-submodule prompt over one of the plan's pushes
/// ends the plan, as cancelling that push would.
pub(super) fn unpushed_prompt_dismissed(state: &mut AppState, repo_id: RepoId) {
    let pushing = state.linked_commit.as_ref().and_then(LinkedCommit::pushing);
    if pushing == Some(repo_id) {
        state.linked_commit = None;
    }
}

/// A closed submodule or parent tab leaves nothing to record or push in
/// order.
pub(super) fn forget_repo(state: &mut AppState, repo_id: RepoId) {
    if state
        .linked_commit
        .as_ref()
        .is_some_and(|plan| plan.child == repo_id || plan.parent == repo_id)
    {
        state.linked_commit = None;
    }
    if state
        .linked_push_prompt
        .as_ref()
        .is_some_and(|prompt| prompt.child == repo_id || prompt.parent == repo_id)
    {
        state.linked_push_prompt = None;
    }
}
