//! Auth prompts raised by failed commands, and replaying the command with
//! the credentials the user then enters.

use super::{
    actions_emit_effects, begin_commit_action, begin_local_action, external_and_history,
    force_offers, maintenance, refresh_selected_head_gitlink, repo_management, submodule_push,
    util, worktree_removal,
};
use crate::model::{
    AppState, AuthPromptState, AuthRetryOperation, CloneRequest, CommitRequest, RepoId,
};
use crate::model::{AuthPromptKind, AuthPromptStatus};
use crate::msg::{Effect, FetchMsg, Msg, RepoCommandKind};
use crate::store::reducer::prepared::ReducerInputs;
use crate::store::repository_runtime::RepositoryRuntimes;
#[cfg(test)]
use gitcomet_core::auth::stage_git_auth;
use gitcomet_core::auth::{
    AuthChallenge, AuthOutcome, GitAuthKind, PassphraseValidation, SSH_PASSPHRASE_PROMPT_MARKER,
    StagedGitAuth, clear_staged_git_auth,
};
use gitcomet_core::error::{Error, ErrorKind, GitFailure};
use gitcomet_core::large_files::LargeFileCommand;
use gitcomet_core::services::{
    CommandOutput, CommitOperationOutcome, SafePushAfterCommitContext, SafePushAfterCommitDecision,
};
use std::sync::atomic::AtomicU64;

fn auth_prompt_for_repo_command(
    repo_id: RepoId,
    command: &RepoCommandKind,
    error: &gitcomet_core::error::Error,
) -> Option<AuthPromptState> {
    let operation = AuthRetryOperation::RepoCommand {
        repo_id,
        command: command.clone(),
    };
    retry_msg_for_auth_operation(operation.clone())?;
    auth_prompt_for_error(error, operation)
}

fn auth_prompt_for_safe_push_after_commit(
    repo_id: RepoId,
    context: SafePushAfterCommitContext,
    error: &gitcomet_core::error::Error,
) -> Option<AuthPromptState> {
    auth_prompt_for_error(
        error,
        AuthRetryOperation::SafePushAfterCommit { repo_id, context },
    )
}

fn auth_prompt_for_commit(
    repo_id: RepoId,
    request: CommitRequest,
    shelve: Option<crate::model::SubmoduleShelve>,
    error: &gitcomet_core::error::Error,
) -> Option<AuthPromptState> {
    auth_prompt_for_error(
        error,
        AuthRetryOperation::Commit {
            repo_id,
            request,
            shelve,
        },
    )
}

fn auth_prompt_for_clone(
    request: &CloneRequest,
    error: &gitcomet_core::error::Error,
) -> Option<AuthPromptState> {
    auth_prompt_for_error(
        error,
        AuthRetryOperation::Clone {
            request: request.clone(),
        },
    )
}

fn auth_prompt_for_error(error: &Error, operation: AuthRetryOperation) -> Option<AuthPromptState> {
    let kind = detect_auth_prompt_kind(error)?;
    let (challenge, status) = match error.kind() {
        ErrorKind::Git(failure) => match failure.auth_outcome() {
            Some(AuthOutcome::NeedsInput(challenge)) => {
                (Some(challenge.clone()), AuthPromptStatus::AwaitingInput)
            }
            Some(AuthOutcome::Rejected(challenge)) => (
                Some(challenge.clone()),
                AuthPromptStatus::Rejected {
                    message: rejected_auth_message(kind, Some(challenge)).to_string(),
                },
            ),
            _ => (None, AuthPromptStatus::AwaitingInput),
        },
        _ => (None, AuthPromptStatus::AwaitingInput),
    };
    // A first prompt's output only says git could not ask; its challenge is
    // the better explanation. A rejection's output says why the remote refused.
    let rejected = matches!(status, AuthPromptStatus::Rejected { .. });
    let output = (rejected || challenge.is_none()).then(|| util::format_error_for_user(error));
    Some(AuthPromptState {
        generation: 0,
        challenge,
        status,
        kind,
        output,
        operation,
    })
}

fn rejected_auth_message(kind: AuthPromptKind, challenge: Option<&AuthChallenge>) -> &'static str {
    match kind {
        AuthPromptKind::Passphrase if challenge.is_some_and(AuthChallenge::is_pin) => {
            "The security key PIN was not accepted. Try again."
        }
        AuthPromptKind::Passphrase => "The passphrase could not unlock this key. Try again.",
        AuthPromptKind::UsernamePassword => "The credentials were rejected. Enter them again.",
        AuthPromptKind::HostVerification => "The host confirmation was not accepted.",
    }
}

fn cancel_auth_validation(state: &mut AppState) {
    if let Some(cancellation) = state.auth_validation_cancellation.take() {
        cancellation.cancel();
    }
}

/// Only one prompt is answerable at a time. A newer request for the same
/// operation supersedes it, but another operation's request must not discard
/// it: that failure is reported as an ordinary error instead, and its
/// operation can be retried once the pending prompt is answered.
fn may_install_auth_prompt(state: &AppState, prompt: &AuthPromptState) -> bool {
    auth_operation_repo_id(&prompt.operation)
        .is_none_or(|id| state.repos.iter().any(|repo| repo.id == id))
        && state
            .auth_prompt
            .as_ref()
            .is_none_or(|pending| pending.operation == prompt.operation)
}

fn auth_operation_repo_id(operation: &AuthRetryOperation) -> Option<RepoId> {
    match operation {
        AuthRetryOperation::RepoCommand { repo_id, .. }
        | AuthRetryOperation::SafePushAfterCommit { repo_id, .. }
        | AuthRetryOperation::Commit { repo_id, .. } => Some(*repo_id),
        AuthRetryOperation::Clone { .. } => None,
    }
}

fn discard_auth_prompt_if(state: &mut AppState, stale: impl FnOnce(&AuthPromptState) -> bool) {
    if state.auth_prompt.as_ref().is_some_and(stale) {
        if let Some(prompt) = state.auth_prompt.as_ref() {
            super::reword::cancel_auth(state, &prompt.operation.clone());
        }
        cancel_auth_validation(state);
        state.auth_prompt = None;
    }
}

/// A closed repository cannot replay its operation, and its pending prompt
/// would otherwise refuse every other operation's request.
pub(super) fn discard_auth_prompt_for_repo(state: &mut AppState, repo_id: RepoId) {
    discard_auth_prompt_if(state, |prompt| {
        auth_operation_repo_id(&prompt.operation) == Some(repo_id)
    });
}

pub(super) fn discard_reword_auth_prompt(
    state: &mut AppState,
    repo_id: RepoId,
    request_id: crate::model::RewordRequestId,
) {
    discard_auth_prompt_if(state, |prompt| {
        matches!(
            &prompt.operation,
            AuthRetryOperation::RepoCommand {
                repo_id: pending_repo,
                command: RepoCommandKind::RewordCommit { request_id: pending_request, .. },
            } if *pending_repo == repo_id && *pending_request == request_id
        )
    });
}

fn install_auth_prompt(state: &mut AppState, mut prompt: AuthPromptState) {
    cancel_auth_validation(state);
    state.auth_prompt_generation = state.auth_prompt_generation.wrapping_add(1);
    prompt.generation = state.auth_prompt_generation;
    state.auth_prompt = Some(prompt);
}

fn retry_msg_for_auth_operation(operation: AuthRetryOperation) -> Option<Msg> {
    match operation {
        AuthRetryOperation::RepoCommand { repo_id, command } => {
            retry_msg_for_repo_command(repo_id, command)
        }
        AuthRetryOperation::SafePushAfterCommit { repo_id, context } => {
            Some(Msg::SafePushAfterCommit { repo_id, context })
        }
        AuthRetryOperation::Commit {
            repo_id,
            request,
            shelve: None,
        } => Some(Msg::Commit { repo_id, request }),
        AuthRetryOperation::Commit {
            repo_id,
            request,
            shelve: Some(shelve),
        } => Some(Msg::CommitShelvingSubmodules {
            repo_id,
            request,
            shelve,
        }),
        AuthRetryOperation::Clone { request } => Some(Msg::CloneRepo { request }),
    }
}

pub(super) enum AnnexAction<'a> {
    Pull,
    Push(Option<&'a str>),
}

/// On an annex adjusted branch, Pull and Push go through git-annex: its pull
/// propagates to the base branch and syncs the `git-annex` branch, where a
/// plain merge would commit adjusted content to the wrong branch and a plain
/// push would publish the adjusted branch. `None`: plain Git applies.
pub(super) fn annex_takeover(
    inputs: &ReducerInputs,
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    action: AnnexAction<'_>,
) -> Option<Vec<Effect>> {
    let settings = state.large_file_settings;
    let repo = state.repos.iter().find(|repo| repo.id == repo_id)?;
    if !repo.annex_takes_over_pull_push(&settings) {
        return None;
    }
    let linked = state.linked_commit.as_ref();
    let content = settings.annex_sync_content;
    let (label, command) = match action {
        AnnexAction::Pull if linked.is_some_and(|plan| plan.reconciling(repo_id)) => {
            state.linked_commit = None;
            return annex_refusal(
                inputs,
                state,
                repo_id,
                "Pull before pushing the submodule",
                ADJUSTED_CONTENT,
            );
        }
        AnnexAction::Push(Some(branch))
            if repo.head_branch.ready().map(String::as_str) != Some(branch) =>
        {
            if linked.is_some_and(|plan| plan.pushing() == Some(repo_id)) {
                state.linked_commit = None;
            }
            submodule_push::clear_override(state, repo_id);
            return annex_refusal(
                inputs,
                state,
                repo_id,
                "Push",
                "stopped because the branch changed",
            );
        }
        AnnexAction::Pull => ("Pull", LargeFileCommand::AnnexPull { content }),
        AnnexAction::Push(_) => ("Push", LargeFileCommand::AnnexPush { content }),
    };
    if state.large_file_tools.git_annex.is_not_found() {
        return annex_refusal(
            inputs,
            state,
            repo_id,
            label,
            "needs git-annex, which Git cannot find. Install git-annex where Git can find it",
        );
    }
    Some(actions_emit_effects::run_large_file_command(
        inputs, repos, state, repo_id, command,
    ))
}

/// Branch operations git-annex has no equivalent for are refused on an
/// adjusted branch rather than run as plain Git.
pub(super) fn annex_adjusted_refusal(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    action: &str,
) -> Option<Vec<Effect>> {
    let settings = state.large_file_settings;
    let repo = state.repos.iter().find(|repo| repo.id == repo_id)?;
    if !repo.annex_takes_over_pull_push(&settings) {
        return None;
    }
    annex_refusal(inputs, state, repo_id, action, ADJUSTED_CONTENT)
}

/// A push of an adjusted HEAD goes through git-annex. A push or fast-forward
/// of a named adjusted branch is as unsafe as the current branch's, whichever
/// branch HEAD is on, so it is refused.
pub(super) fn annex_adjusted_branch_op(
    inputs: &ReducerInputs,
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    op: &crate::msg::BranchOp,
) -> Option<Vec<Effect>> {
    use crate::msg::BranchOp;
    let (branch, action) = match op {
        BranchOp::PushHead(request) => {
            return annex_takeover(
                inputs,
                repos,
                state,
                repo_id,
                AnnexAction::Push(Some(&request.local_branch)),
            );
        }
        BranchOp::Push(request) if request.partial() => (&request.local_branch, "Push up to here"),
        BranchOp::Push(request) => (&request.local_branch, "Push branch"),
        BranchOp::FastForward(request) => (&request.branch, "Fast-forward"),
        BranchOp::SetUpstream { .. } | BranchOp::UnsetUpstream { .. } => return None,
    };
    if !state.large_file_settings.annex_pull_push {
        return None;
    }
    let repo = state.repos.iter().find(|repo| repo.id == repo_id)?;
    let (base, _) = repo.annex_adjusted(branch)?;
    refuse_on_adjusted_branch(inputs, state, repo_id, action, ADJUSTED_CONTENT, base)
}

const ADJUSTED_CONTENT: &str =
    "is not available here: adjusted content must not be merged or published through plain Git";

pub(super) fn annex_refusal(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    action: &str,
    reason: &str,
) -> Option<Vec<Effect>> {
    let repo = state.repos.iter().find(|repo| repo.id == repo_id)?;
    let base = repo
        .annex_adjusted_branch()
        .map_or_else(String::new, |(base, _)| base.to_string());
    refuse_on_adjusted_branch(inputs, state, repo_id, action, reason, &base)
}

fn refuse_on_adjusted_branch(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    action: &str,
    reason: &str,
    base: &str,
) -> Option<Vec<Effect>> {
    let repo = state.repos.iter_mut().find(|repo| repo.id == repo_id)?;
    let summary = format!(
        "{action} on a git-annex adjusted branch {reason}. Check out {base} to use plain Git."
    );
    repo.feedback_mut().last_error = Some(summary.clone());
    util::push_action_log(
        inputs,
        repo,
        false,
        action.to_string(),
        summary,
        None,
        false,
    );
    Some(Vec::new())
}

#[cfg(test)]
pub(crate) fn repo_command_replay_msg_for_test(
    repo_id: RepoId,
    command: RepoCommandKind,
) -> Option<Msg> {
    retry_msg_for_repo_command(repo_id, command)
}

pub(super) fn retry_msg_for_repo_command(repo_id: RepoId, command: RepoCommandKind) -> Option<Msg> {
    Some(match command {
        RepoCommandKind::FetchAll => Msg::Fetch(FetchMsg::All { repo_id }),
        RepoCommandKind::FetchRemote { remote } => Msg::Fetch(FetchMsg::Remote { repo_id, remote }),
        RepoCommandKind::FetchRefspecs { remote, refspecs } => Msg::Fetch(FetchMsg::Refspecs {
            repo_id,
            remote,
            refspecs,
        }),
        RepoCommandKind::PruneMergedBranches => Msg::PruneMergedBranches { repo_id },
        RepoCommandKind::PruneLocalTags => Msg::PruneLocalTags { repo_id },
        RepoCommandKind::RunMaintenance => Msg::StartRepoMaintenance { repo_id },
        RepoCommandKind::Pull { mode } => Msg::Pull { repo_id, mode },
        RepoCommandKind::PullBranch { remote, branch } => Msg::PullBranch {
            repo_id,
            remote,
            branch,
        },
        RepoCommandKind::MergeRef {
            reference,
            fast_forward,
        } => Msg::MergeRef {
            repo_id,
            reference,
            fast_forward,
        },
        RepoCommandKind::SquashRef { reference } => Msg::SquashRef { repo_id, reference },
        RepoCommandKind::Push => Msg::Push { repo_id },
        RepoCommandKind::PushWithTags { push } => Msg::PushWithTags { repo_id, push },
        RepoCommandKind::PushAfterCommit {
            target,
            set_upstream,
            hooks,
        } => Msg::PushAfterCommit {
            repo_id,
            target,
            set_upstream,
            hooks,
        },
        RepoCommandKind::ForcePush => Msg::ForcePush { repo_id },
        RepoCommandKind::ForcePushWithLease { lease } => Msg::ForcePushWithLease { repo_id, lease },
        RepoCommandKind::PushSetUpstream { remote, branch } => Msg::PushSetUpstream {
            repo_id,
            remote,
            branch,
        },
        RepoCommandKind::PushSubmodules { pointers, then } => Msg::PushSubmodules {
            repo_id,
            pointers,
            then,
        },
        RepoCommandKind::DeleteRemoteBranch { remote, branch } => Msg::DeleteRemoteBranch {
            repo_id,
            remote,
            branch,
        },
        RepoCommandKind::DeleteRemoteBranches { remote, branches } => Msg::DeleteRemoteBranches {
            repo_id,
            remote,
            branches,
        },
        RepoCommandKind::Reset { mode, target } => Msg::Reset {
            repo_id,
            target,
            mode,
        },
        RepoCommandKind::SquashCommits {
            oldest,
            expected_head,
            message,
            count,
        } => Msg::SquashCommits {
            repo_id,
            oldest,
            expected_head,
            message,
            count,
        },
        // An older commit is reworded by a rebase, which a signing failure
        // leaves paused with the new message persisted: continue it like the
        // interactive rebase below. A failure that left nothing behind (an
        // amend of HEAD, or a rebase that never started) replays whole.
        RepoCommandKind::RewordCommit {
            request_id,
            rebase_paused: true,
            ..
        } => Msg::ContinueRewordCommit {
            repo_id,
            request_id,
        },
        RepoCommandKind::RewordCommit {
            request_id,
            commit_id,
            message,
            ..
        } => Msg::RewordCommit {
            repo_id,
            request_id,
            commit_id,
            message,
        },
        RepoCommandKind::Rebase { onto } => Msg::Rebase { repo_id, onto },
        RepoCommandKind::RebaseContinue => Msg::RebaseContinue { repo_id },
        RepoCommandKind::RebaseAbort => Msg::RebaseAbort { repo_id },
        // Sequencer commands only reach an auth prompt through a signing
        // passphrase failure, and by then git has already left cherry-pick
        // or rebase state on disk: replaying the original plan would be
        // rejected as already in progress (and its effect has no auth slot).
        // Continue the paused sequencer with the staged auth instead.
        RepoCommandKind::InteractiveCherryPick { commit: true, .. } => {
            Msg::RebaseContinue { repo_id }
        }
        // Uncommitted picks never sign or leave a sequencer; replay them, and
        // the steps that already landed merge again as no-ops.
        RepoCommandKind::InteractiveCherryPick {
            entries,
            commit: false,
        } => Msg::InteractiveCherryPick {
            repo_id,
            entries,
            commit: false,
        },
        // Replayed whole, like revert: a pick beside staged work rolls back a
        // failed commit step, and one stopped at its commit step resumes there.
        RepoCommandKind::CherryPick {
            commit_id,
            commit,
            mainline,
            summary,
        } => Msg::CherryPickCommit {
            repo_id,
            commit_id,
            commit,
            mainline,
            summary,
        },
        // Replayed whole: the auth may be for the `--no-commit` step (a
        // promisor fetch), and a revert stopped at its commit step resumes
        // there with the same hooks skipped, which `revert --continue` would not.
        RepoCommandKind::Revert {
            commit_id,
            commit,
            mainline,
            summary,
        } => Msg::RevertCommit {
            repo_id,
            commit_id,
            commit,
            mainline,
            summary,
        },
        // Only a command with the failed commit's checkpoint can skip apply.
        RepoCommandKind::ApplyFileChange {
            target,
            commit,
            commit_retry,
        } => Msg::ApplyFileChange {
            repo_id,
            target,
            commit,
            commit_retry,
        },
        RepoCommandKind::MergeAbort => Msg::MergeAbort { repo_id },
        RepoCommandKind::CreateTag {
            name,
            target,
            message,
            annotated,
        } => Msg::CreateTag {
            repo_id,
            name,
            target,
            message,
            annotated,
        },
        RepoCommandKind::DeleteTag { name } => Msg::DeleteTag { repo_id, name },
        RepoCommandKind::BranchOp(op) => Msg::BranchOp { repo_id, op },
        RepoCommandKind::PushTag { remote, name } => Msg::PushTag {
            repo_id,
            remote,
            name,
        },
        RepoCommandKind::DeleteRemoteTag { remote, name } => Msg::DeleteRemoteTag {
            repo_id,
            remote,
            name,
        },
        RepoCommandKind::AddRemote { name, url } => Msg::AddRemote { repo_id, name, url },
        RepoCommandKind::RemoveRemote { name } => Msg::RemoveRemote { repo_id, name },
        RepoCommandKind::SetRemoteUrl { name, url, kind } => Msg::SetRemoteUrl {
            repo_id,
            name,
            url,
            kind,
        },
        RepoCommandKind::CheckoutConflict { path, side } => Msg::CheckoutConflictSide {
            repo_id,
            path,
            side,
        },
        RepoCommandKind::AcceptConflictDeletion { path } => {
            Msg::AcceptConflictDeletion { repo_id, path }
        }
        RepoCommandKind::CheckoutConflictBase { path } => {
            Msg::CheckoutConflictBase { repo_id, path }
        }
        RepoCommandKind::LaunchMergetool { merge } => Msg::LaunchMergetool { repo_id, merge },
        RepoCommandKind::ExportPatch { commit_ids, dest } => Msg::ExportPatch {
            repo_id,
            commit_ids,
            dest,
        },
        RepoCommandKind::ApplyPatch { patch } => Msg::ApplyPatch { repo_id, patch },
        RepoCommandKind::AddWorktree {
            path,
            checkout,
            open_after,
        } => Msg::AddWorktree {
            repo_id,
            path,
            checkout,
            open_after,
        },
        RepoCommandKind::RemoveWorktree {
            path,
            delete_branch,
        } => Msg::RemoveWorktree {
            repo_id,
            path,
            delete_branch,
        },
        RepoCommandKind::ForceRemoveWorktree {
            path,
            delete_branch,
        } => Msg::ForceRemoveWorktree {
            repo_id,
            path,
            delete_branch,
        },
        RepoCommandKind::AddSubmodule {
            url,
            path,
            branch,
            name,
            force,
            approved_sources,
        } => Msg::AddSubmoduleTrusted {
            repo_id,
            url,
            path,
            branch,
            name,
            force,
            approved_sources,
        },
        RepoCommandKind::UpdateSubmodules { approved_sources } => Msg::UpdateSubmodulesTrusted {
            repo_id,
            approved_sources,
        },
        RepoCommandKind::LoadSubmodule {
            path,
            approved_sources,
        } => Msg::LoadSubmoduleTrusted {
            repo_id,
            path,
            approved_sources,
        },
        RepoCommandKind::ChangeSubmodulePointer { path, reference } => {
            Msg::ChangeSubmodulePointer {
                repo_id,
                path,
                reference,
            }
        }
        RepoCommandKind::RemoveSubmodule { path } => Msg::RemoveSubmodule { repo_id, path },
        // A signing failure mid-rebase leaves git's state (and GitComet's
        // persisted reword messages) on disk; continue it with the staged
        // auth like the cherry-pick commands above.
        RepoCommandKind::InteractiveRebase { .. } => Msg::RebaseContinue { repo_id },
        // Writes `.gitignore` on the local filesystem, so it never fails for
        // want of credentials — and this replay path exists only to re-run a
        // command after an auth prompt. Retaining `patterns` would make a replay
        // possible; there is just nothing here that an auth prompt could fix.
        RepoCommandKind::AppendGitignorePatterns { .. }
        | RepoCommandKind::AppendGitattributesRule { .. } => return None,
        RepoCommandKind::GitFlow(command) => return command.retry_msg(repo_id),
        // Network LFS/annex commands fail for want of credentials like fetch.
        RepoCommandKind::LargeFile { command } => Msg::RunLargeFileCommand { repo_id, command },
        // Not replayable because command metadata does not retain original content.
        RepoCommandKind::SaveWorktreeFile { .. }
        | RepoCommandKind::StageHunk
        | RepoCommandKind::UnstageHunk
        | RepoCommandKind::ApplyWorktreePatch { .. } => return None,
    })
}

fn attach_git_auth_to_effects(mut effects: Vec<Effect>, auth: StagedGitAuth) -> Vec<Effect> {
    if let Some(slot) = effects.first_mut().and_then(Effect::git_auth_slot) {
        *slot = Some(auth);
    }
    effects
}

pub(super) fn submit_auth_prompt(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    generation: u64,
    username: Option<String>,
    secret: String,
) -> Vec<Effect> {
    if state.auth_prompt.as_ref().is_none_or(|prompt| {
        prompt.generation != generation || prompt.status == AuthPromptStatus::Validating
    }) {
        return Vec::new();
    }
    let mut prompt = state
        .auth_prompt
        .take()
        .expect("current authentication prompt");

    let username = username
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let mut auth = match prepare_staged_git_auth(prompt.kind, username.as_deref(), &secret) {
        Ok(auth) => auth,
        Err(err) => {
            prompt.status = AuthPromptStatus::Rejected {
                message: util::format_error_for_user(&err),
            };
            install_auth_prompt(state, prompt);
            return Vec::new();
        }
    };
    auth.challenge = prompt.challenge.clone();
    if prompt.kind == AuthPromptKind::Passphrase
        && let Some(challenge) = prompt
            .challenge
            .as_ref()
            .filter(|challenge| challenge.key_path.is_some())
    {
        let cancellation = gitcomet_core::services::CancellationToken::new();
        let effect = Effect::ValidateAuthPrompt {
            generation,
            challenge: challenge.clone(),
            auth,
            cancellation: cancellation.clone(),
        };
        prompt.status = AuthPromptStatus::Validating;
        state.auth_validation_cancellation = Some(cancellation);
        state.auth_prompt = Some(prompt);
        return vec![effect];
    }
    replay_auth_prompt(inputs, repos, id_alloc, state, prompt, auth)
}

pub(super) fn auth_prompt_validated(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    generation: u64,
    result: PassphraseValidation,
    auth: StagedGitAuth,
) -> Vec<Effect> {
    if state.auth_prompt.as_ref().is_none_or(|prompt| {
        prompt.generation != generation || prompt.status != AuthPromptStatus::Validating
    }) {
        return Vec::new();
    }
    // Cancelling or replacing the prompt also cancels its token, and both
    // change the prompt the guard above checks, so this validation is current.
    state.auth_validation_cancellation = None;
    let mut prompt = state
        .auth_prompt
        .take()
        .expect("validated authentication prompt");
    if result == PassphraseValidation::Rejected {
        prompt.status = AuthPromptStatus::Rejected {
            message: rejected_auth_message(prompt.kind, prompt.challenge.as_ref()).to_string(),
        };
        install_auth_prompt(state, prompt);
        return Vec::new();
    }
    if result == PassphraseValidation::Verified
        && let Some(challenge) = prompt.challenge.as_ref()
    {
        gitcomet_core::auth::remember_verified_passphrase(challenge, &auth);
    }
    replay_auth_prompt(inputs, repos, id_alloc, state, prompt, auth)
}

fn replay_auth_prompt(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    prompt: AuthPromptState,
    auth: StagedGitAuth,
) -> Vec<Effect> {
    // A conflicting operation can defer this retry. Attach its credentials to
    // the newly queued command just as we attach them to an immediate effect.
    let queued_before = match &prompt.operation {
        AuthRetryOperation::RepoCommand { repo_id, .. }
        | AuthRetryOperation::SafePushAfterCommit { repo_id, .. } => state
            .repos
            .iter()
            .find(|repo| repo.id == *repo_id)
            .map(|repo| (*repo_id, repo.pending.large_file_commands.len())),
        _ => None,
    };
    match retry_msg_for_auth_operation(prompt.operation) {
        Some(mut msg) => {
            inputs.normalize_auth_retry(state, &mut msg);
            // The enclosing auth message finalizes and counts these effects.
            // Re-entering reduce_prepared here counted sequencer work twice,
            // so only its repository gate runs again.
            if super::refuse_for_repository_requirement(inputs, state, &msg) {
                return Vec::new();
            }
            let effects = super::reduce_inner(inputs, repos, id_alloc, state, msg);
            if let Some((repo_id, before)) = queued_before
                && let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id)
                && repo.pending.large_file_commands.len() > before
                && let Some(queued) = repo.pending.large_file_commands.back_mut()
            {
                queued.auth = Some(auth);
                effects
            } else {
                attach_git_auth_to_effects(effects, auth)
            }
        }
        None => Vec::new(),
    }
}

pub(super) fn cancel_auth_prompt(state: &mut AppState) -> Vec<Effect> {
    cancel_auth_validation(state);
    clear_staged_git_auth_env();
    let Some(prompt) = state.auth_prompt.take() else {
        return Vec::new();
    };
    super::reword::cancel_auth(state, &prompt.operation);
    super::submodule_push::auth_cancelled(state, &prompt.operation);
    super::linked_commit::auth_cancelled(state, &prompt.operation);
    if let AuthRetryOperation::RepoCommand { repo_id, command } = &prompt.operation
        && let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == *repo_id)
    {
        return super::git_flow::cancel_fetch_auth(repo, command);
    }
    if let AuthRetryOperation::Clone {
        request: crate::model::CloneRequest { dest, .. },
        ..
    } = prompt.operation
        && state.clone.as_ref().is_some_and(|operation| {
            operation.dest.as_ref() == &dest
                && matches!(
                    operation.status,
                    crate::model::CloneOpStatus::WaitingForAuthentication
                )
        })
    {
        // The clone process already exited to request credentials. Dismissing
        // that request is quiet and requires no process-abort effect.
        state.clone = None;
    }
    Vec::new()
}

pub(super) fn clone_repo_finished(
    state: &mut AppState,
    request: CloneRequest,
    result: Result<CommandOutput, Error>,
) -> Vec<Effect> {
    let requested_auth = result
        .as_ref()
        .err()
        .and_then(|error| auth_prompt_for_clone(&request, error));
    let CloneRequest { url, dest, .. } = request;
    // An abort that races the clone exiting for credentials ends the clone
    // quietly rather than asking for credentials the user no longer wants,
    // even when another operation's prompt would have refused this one.
    let abort_requested = state.clone.as_ref().is_some_and(|operation| {
        operation.dest.as_ref() == &dest
            && matches!(operation.status, crate::model::CloneOpStatus::Cancelling)
    });
    let quiet_abort = abort_requested && requested_auth.is_some();
    let auth_prompt = requested_auth
        .filter(|_| !abort_requested)
        .filter(|prompt| may_install_auth_prompt(state, prompt));
    let effects = repo_management::clone_repo_finished(
        state,
        url,
        dest,
        result,
        quiet_abort || auth_prompt.is_some(),
    );
    if let Some(prompt) = auth_prompt {
        clear_staged_git_auth_env();
        install_auth_prompt(state, prompt);
    }
    effects
}

pub(super) fn commit(
    state: &mut AppState,
    repo_id: RepoId,
    request: CommitRequest,
    shelve: Option<crate::model::SubmoduleShelve>,
) -> Vec<Effect> {
    begin_commit_action(state, repo_id);
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        repo_state.pending.commit_retry = Some(request.clone());
    }
    vec![Effect::Commit {
        repo_id,
        request,
        identity: None,
        auth: None,
        shelve,
    }]
}

pub(super) fn commit_finished(
    inputs: &ReducerInputs,
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    request: CommitRequest,
    shelve: Option<crate::model::SubmoduleShelve>,
    result: Result<CommitOperationOutcome, Error>,
) -> Vec<Effect> {
    let outcome = result.as_ref().ok().cloned();
    let push_after_commit = outcome.is_some() && request.push_after_commit;
    let auth_prompt = result
        .as_ref()
        .err()
        .and_then(|error| auth_prompt_for_commit(repo_id, request.clone(), shelve, error))
        .filter(|prompt| may_install_auth_prompt(state, prompt));
    let mut effects = actions_emit_effects::commit_finished(
        inputs,
        state,
        repo_id,
        result.map(|_| ()),
        request.amend,
        auth_prompt.is_some(),
    );
    // A commit started while this one ran keeps its pending slot.
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id)
        && repo_state.pending.commit_retry.as_ref() == Some(&request)
    {
        repo_state.pending.commit_retry = None;
    }
    if let Some(prompt) = auth_prompt {
        clear_staged_git_auth_env();
        install_auth_prompt(state, prompt);
    }
    if push_after_commit && let Some(outcome) = outcome {
        effects.extend(push_after_commit_of(
            inputs,
            repos,
            state,
            repo_id,
            SafePushAfterCommitContext {
                guard: request
                    .push_plan
                    .as_ref()
                    .map(|plan| plan.guard(repo_id))
                    .unwrap_or_default(),
                amend: request.amend,
                local_branch: outcome.local_branch,
                pre_head: outcome.pre_head,
                post_head: outcome.post_head,
                hooks: request.hooks,
            },
        ));
    }
    effects
}

/// Commit & Push's push of the commit `context` describes: git-annex's own
/// push where annex takes over, otherwise the safe push preflight.
pub(super) fn push_after_commit_of(
    inputs: &ReducerInputs,
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    context: SafePushAfterCommitContext,
) -> Vec<Effect> {
    let action = AnnexAction::Push(context.local_branch.as_deref());
    annex_takeover(inputs, repos, state, repo_id, action).unwrap_or_else(|| {
        actions_emit_effects::safe_push_after_commit(state, repo_id, context, false)
    })
}

pub(super) fn safe_push_after_commit_finished(
    inputs: &ReducerInputs,
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    context: SafePushAfterCommitContext,
    auth: Option<StagedGitAuth>,
    result: Result<SafePushAfterCommitDecision, Error>,
) -> Vec<Effect> {
    let auth_prompt = result
        .as_ref()
        .err()
        .and_then(|error| auth_prompt_for_safe_push_after_commit(repo_id, context.clone(), error))
        .filter(|prompt| may_install_auth_prompt(state, prompt));
    let effects = actions_emit_effects::safe_push_after_commit_finished(
        inputs,
        repos,
        state,
        repo_id,
        context.hooks,
        auth,
        result,
        auth_prompt.is_some(),
    );
    if let Some(prompt) = auth_prompt {
        clear_staged_git_auth_env();
        install_auth_prompt(state, prompt);
    }
    effects
}

pub(super) fn repo_command_finished(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    id_alloc: &std::sync::atomic::AtomicU64,
    state: &mut AppState,
    repo_id: RepoId,
    command: RepoCommandKind,
    result: Result<CommandOutput, Error>,
) -> Vec<Effect> {
    worktree_removal::settle(state, repo_id, &command, result.is_ok());
    worktree_removal::report_without_repository(inputs, state, repo_id, &command, &result);
    let auth_prompt = result
        .as_ref()
        .err()
        .and_then(|error| auth_prompt_for_repo_command(repo_id, &command, error))
        .filter(|prompt| may_install_auth_prompt(state, prompt));
    if !super::reword::finished(
        state,
        repo_id,
        &command,
        result.is_ok(),
        auth_prompt.is_some(),
    ) {
        return Vec::new();
    }
    if result.is_ok() && matches!(command, RepoCommandKind::RebaseAbort) {
        discard_auth_prompt_if(state, |prompt| {
            matches!(
                &prompt.operation,
                AuthRetryOperation::RepoCommand {
                    repo_id: prompt_repo,
                    command: RepoCommandKind::RewordCommit { .. },
                } if *prompt_repo == repo_id
            )
        });
    }
    // The same command succeeded another way, e.g. an agent unlocked the key,
    // so its pending prompt no longer asks for anything.
    if result.is_ok() {
        discard_auth_prompt_if(state, |prompt| {
            matches!(
                &prompt.operation,
                AuthRetryOperation::RepoCommand {
                    repo_id: prompt_repo,
                    command: prompt_command,
                } if *prompt_repo == repo_id && *prompt_command == command
            )
        });
    }
    let cleanup = command.worktree_cleanup(result.is_ok());
    let force_remove_prompt = worktree_removal::force_prompt(
        state
            .force_remove_worktree_prompt_generation
            .wrapping_add(1),
        repo_id,
        &command,
        &result,
    )
    .filter(|_| state.repos.iter().any(|repo| repo.id == repo_id));
    let unpushed_submodules_prompt = submodule_push::prompt(
        state.unpushed_submodules_prompt_generation.wrapping_add(1),
        repo_id,
        &command,
        &result,
    );
    let replay_after_submodules = submodule_push::replay_after(&command, result.is_ok());
    submodule_push::push_finished(state, repo_id, &command, auth_prompt.as_ref());
    let branch_to_delete = worktree_removal::branch_to_delete(&command, &result);
    // Only the origin tab's workdir resolves the path git was given.
    let opened_worktree_path = result
        .is_ok()
        .then(|| command.opens_worktree().cloned())
        .flatten()
        .filter(|_| state.repos.iter().any(|repo| repo.id == repo_id));
    // Their start cleared the HEAD gitlink cache; reclassify the
    // retained selection before the completion reloads it.
    if matches!(
        &command,
        RepoCommandKind::CherryPick { .. }
            | RepoCommandKind::InteractiveCherryPick { .. }
            | RepoCommandKind::Revert { .. }
    ) {
        refresh_selected_head_gitlink(inputs, state, repo_id);
    }

    let maintenance_ended = matches!(command, RepoCommandKind::RunMaintenance);
    // Open first, like an action redirected to a worktree, so the origin tab
    // is inactive when its refresh runs.
    let mut effects = opened_worktree_path.map_or_else(Vec::new, |path| {
        repo_management::open_worktree_after_command(inputs, id_alloc, state, path)
    });
    effects.extend(actions_emit_effects::repo_command_finished(
        inputs,
        state,
        repo_id,
        command,
        result,
        auth_prompt.is_some()
            || force_remove_prompt.is_some()
            || unpushed_submodules_prompt.is_some(),
    ));
    if maintenance_ended {
        for (deferred_repo, change) in maintenance::finished(state, repo_id) {
            effects.extend(external_and_history::repo_externally_changed(
                inputs,
                state,
                deferred_repo,
                change,
            ));
        }
    }

    effects.extend(actions_emit_effects::start_queued_large_file_commands(
        inputs, repos, state, repo_id,
    ));

    if let Some(cleanup) = cleanup {
        repo_management::apply_worktree_cleanup(inputs, repos, state, cleanup, &mut effects);
    }

    if let Some(prompt) = auth_prompt {
        clear_staged_git_auth_env();
        install_auth_prompt(state, prompt);
    }
    if let Some(prompt) = force_remove_prompt {
        force_offers::offer_worktree_removal(state, prompt);
    }
    if let Some(prompt) = unpushed_submodules_prompt {
        submodule_push::install(state, prompt);
    }
    if let Some(push) = replay_after_submodules {
        effects.extend(submodule_push::replay(
            inputs, repos, id_alloc, state, repo_id, push,
        ));
    }
    if let Some(branch) = branch_to_delete
        && state.repos.iter().any(|repo| repo.id == repo_id)
    {
        force_offers::clear_branch(state, repo_id, &branch);
        begin_local_action(state, repo_id);
        effects.extend(actions_emit_effects::delete_branch(repo_id, branch, false));
    }

    effects
}

// Recognizing auth failures and staging the credentials the user enters.

pub(in crate::store) fn detect_auth_prompt_kind(error: &Error) -> Option<AuthPromptKind> {
    match error.kind() {
        ErrorKind::Git(failure) => detect_auth_prompt_kind_from_git_failure(failure),
        ErrorKind::Backend(message) => detect_auth_prompt_kind_from_message(message),
        _ => None,
    }
}

pub(super) fn detect_auth_prompt_kind_from_message(message: &str) -> Option<AuthPromptKind> {
    // These trailers describe a prompt observed earlier in the command. They
    // do not establish why the command eventually exited unsuccessfully.
    let message = message
        .split(SSH_PASSPHRASE_PROMPT_MARKER)
        .next()
        .unwrap_or(message);
    let message = message
        .split("SSH host verification prompt:")
        .next()
        .unwrap_or(message);
    let lower = message.to_ascii_lowercase();

    if gitcomet_core::error::git_output_reports_local_refusal(&lower)
        || lower.contains("connection timed out")
        || lower.contains("requested url returned error: 403")
    {
        return None;
    }
    let host_verification =
        lower.contains("are you sure you want to continue connecting") && lower.contains("yes/no");
    if host_verification {
        return Some(AuthPromptKind::HostVerification);
    }

    let passphrase = lower.contains("could not read passphrase")
        // OpenSSH uses "for key '<path>'", while ssh-keygen signing uses
        // "for \"<path>\"".
        || lower.contains("enter passphrase for")
        || lower.contains("read_passphrase")
        || lower.contains("passphrase for key")
        || lower.contains("incorrect passphrase supplied to decrypt private key")
        || (lower.contains("passphrase") && lower.contains("terminal prompts disabled"));
    if passphrase {
        return Some(AuthPromptKind::Passphrase);
    }

    let user_password = lower.contains("could not read username")
        || lower.contains("could not read password")
        || (lower.contains("terminal prompts disabled")
            && (lower.contains("https://")
                || lower.contains("http://")
                || lower.contains("username")
                || lower.contains("password")));
    if user_password {
        return Some(AuthPromptKind::UsernamePassword);
    }

    None
}

pub(super) fn clear_staged_git_auth_env() {
    clear_staged_git_auth();
}

pub(super) fn prepare_staged_git_auth(
    kind: AuthPromptKind,
    username: Option<&str>,
    secret: &str,
) -> Result<StagedGitAuth, Error> {
    let normalized_secret = match kind {
        AuthPromptKind::HostVerification => {
            let trimmed = secret.trim();
            if trimmed.eq_ignore_ascii_case("yes") {
                "yes".to_string()
            } else {
                trimmed.to_string()
            }
        }
        AuthPromptKind::UsernamePassword | AuthPromptKind::Passphrase => secret.to_string(),
    };

    if normalized_secret.trim().is_empty() {
        return Err(Error::new(ErrorKind::Backend(
            "credential/passphrase/confirmation cannot be empty".to_string(),
        )));
    }
    if kind.requires_username() && username.unwrap_or_default().trim().is_empty() {
        return Err(Error::new(ErrorKind::Backend(
            "username cannot be empty".to_string(),
        )));
    }

    Ok(StagedGitAuth {
        kind: match kind {
            AuthPromptKind::UsernamePassword => GitAuthKind::UsernamePassword,
            AuthPromptKind::Passphrase => GitAuthKind::Passphrase,
            AuthPromptKind::HostVerification => GitAuthKind::HostVerification,
        },
        username: username.map(ToOwned::to_owned),
        secret: normalized_secret,
        challenge: None,
    })
}

#[cfg(test)]
pub(super) fn stage_git_auth_env(
    kind: AuthPromptKind,
    username: Option<&str>,
    secret: &str,
) -> Result<(), Error> {
    stage_git_auth(prepare_staged_git_auth(kind, username, secret)?);
    Ok(())
}

fn detect_auth_prompt_kind_from_git_failure(failure: &GitFailure) -> Option<AuthPromptKind> {
    if matches!(
        failure.id(),
        gitcomet_core::error::GitFailureId::WorktreeWouldBeOverwritten
            | gitcomet_core::error::GitFailureId::StoppedAtConflicts
            | gitcomet_core::error::GitFailureId::Timeout
    ) {
        return None;
    }
    if let Some(outcome) = failure.auth_outcome() {
        return match outcome {
            AuthOutcome::NeedsInput(challenge) | AuthOutcome::Rejected(challenge) => {
                Some(match challenge.kind {
                    GitAuthKind::UsernamePassword => AuthPromptKind::UsernamePassword,
                    GitAuthKind::Passphrase => AuthPromptKind::Passphrase,
                    GitAuthKind::HostVerification => AuthPromptKind::HostVerification,
                })
            }
            AuthOutcome::NotRequested
            | AuthOutcome::Supplied
            | AuthOutcome::Verified
            | AuthOutcome::Unknown => None,
        };
    }
    if failure.id() != gitcomet_core::error::GitFailureId::CommandFailed {
        return None;
    }
    let stderr = String::from_utf8_lossy(failure.stderr());
    detect_auth_prompt_kind_from_message(&stderr)
        .or_else(|| {
            detect_auth_prompt_kind_from_message(&String::from_utf8_lossy(failure.stdout()))
        })
        .or_else(|| detect_auth_prompt_kind_from_message(&failure.to_string()))
}
