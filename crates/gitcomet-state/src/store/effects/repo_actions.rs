use crate::model::{BranchExistsPromptOperation, BranchExistsPromptState, StashTarget};
use crate::msg::{
    InternalMsg, Msg, RepoActionKind, RepoPathList, StageGuard, StageRequest, StageSelection,
    StashAction, StashSubmission,
};
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::auth::StagedGitAuth;
use gitcomet_core::error::{Error, ErrorKind, GitFailureId};
use gitcomet_core::git_flow::branch_keys::{clear_branch_keys, move_branch_keys};
use gitcomet_core::services::{
    CancellationToken, CheckoutRemoteBranchMode, GitBackend, GitHooks, GitRepository,
};
use gitcomet_core::submodule_checkout::{SubmoduleCheckoutPolicy, SubmoduleCheckoutReport};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::super::{RepoId, executor::TaskExecutor, worker_channel::StoreWorkerSender};
use super::util::{
    GitOperationTask, message_subject, missing_repo_error, path_context, paths_context,
    run_with_git_auth, send_or_log, short_commit_id, single_line_context, spawn_with_repo,
    spawn_with_repo_or_else,
};

/// Runs a repo action against the repo's handle, or finishes it at once when
/// the worker holds none (the tab is still opening, or its open failed).
///
/// The reducer counted the action in flight when it dispatched the effect, and
/// only the completion releases that count, so a silently dropped action would
/// leave the stage, unstage and discard controls disabled for good.
fn spawn_repo_action(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    repo_id: RepoId,
    msg_tx: StoreWorkerSender,
    action: RepoActionKind,
    task: impl FnOnce(Arc<dyn GitRepository>, StoreWorkerSender) + Send + 'static,
) {
    spawn_with_repo_or_else(
        executor,
        repos,
        repo_id,
        msg_tx,
        move |repo, msg_tx| {
            let gate = super::super::mutation_gate::for_repo(repo.as_ref());
            // All linked worktrees share one stash reflog. Keep validation,
            // apply and drop together, including across stores and windows.
            let (_shared, _exclusive);
            match action {
                RepoActionKind::Stash
                | RepoActionKind::ApplyStash
                | RepoActionKind::PopStash
                | RepoActionKind::DropStash
                | RepoActionKind::StashBranch => {
                    _exclusive = gate.write().unwrap_or_else(|error| error.into_inner());
                }
                _ => _shared = gate.read().unwrap_or_else(|error| error.into_inner()),
            }
            if let Err(error) = super::super::repository_requirement::check(
                repo.as_ref(),
                action.repository_requirement(),
            ) {
                send_or_log(
                    &msg_tx,
                    Msg::Internal(InternalMsg::RepoActionFinished {
                        repo_id,
                        action,
                        result: Err(error),
                    }),
                );
                return;
            }
            let tracking_repo = action.changes_tracking().then(|| Arc::clone(&repo));
            let tracking_sender = msg_tx.clone();
            task(repo, msg_tx);
            if let Some(repo) = tracking_repo {
                tracking_sender.refresh_other_tracking(repo_id, repo.as_ref());
            }
        },
        move |msg_tx| {
            send_or_log(
                &msg_tx,
                Msg::Internal(InternalMsg::RepoActionFinished {
                    repo_id,
                    action,
                    result: Err(missing_repo_error(repo_id)),
                }),
            );
        },
    );
}

fn schedule_repo_action_with_hook<F, H, M>(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    action: RepoActionKind,
    context: Option<String>,
    run: F,
    hook: H,
    finish: M,
) where
    F: FnOnce(Arc<dyn GitRepository>, &CancellationToken) -> Result<(), Error> + Send + 'static,
    H: FnOnce(&StoreWorkerSender, RepoId, &Result<(), Error>) + Send + 'static,
    M: FnOnce(RepoId, Result<(), Error>) -> InternalMsg + Send + 'static,
{
    spawn_repo_action(
        executor,
        repos,
        repo_id,
        msg_tx,
        action,
        move |repo, msg_tx| {
            let operation =
                GitOperationTask::start(repo_id, action.hook_activity_label(), context, &msg_tx);
            let result = {
                let _scope = operation.attach();
                run(repo, operation.cancellation())
            };
            hook(&msg_tx, repo_id, &result);
            let outcome = GitOperationTask::outcome(&result);
            let message = finish(repo_id, result);
            operation.finish(outcome, message);
        },
    );
}

fn schedule_repo_action_with_result<T, F, M>(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    label: &'static str,
    context: Option<String>,
    run: F,
    finish: M,
) where
    T: Send + 'static,
    F: FnOnce(Arc<dyn GitRepository>) -> Result<T, Error> + Send + 'static,
    M: FnOnce(RepoId, Result<T, Error>) -> InternalMsg + Send + 'static,
{
    // See `spawn_repo_action`: a missing handle must still complete the action.
    if !repos.has_repository(&repo_id) {
        if !msg_tx.is_cancelled() {
            send_or_log(
                &msg_tx,
                Msg::Internal(finish(repo_id, Err(missing_repo_error(repo_id)))),
            );
        }
        return;
    }
    spawn_with_repo(executor, repos, repo_id, msg_tx, move |repo, msg_tx| {
        let gate = super::super::mutation_gate::for_repo(repo.as_ref());
        let _mutation = gate.read().unwrap_or_else(|error| error.into_inner());
        let operation = GitOperationTask::start(repo_id, label, context, &msg_tx);
        let result = {
            let _scope = operation.attach();
            super::super::repository_requirement::check(
                repo.as_ref(),
                gitcomet_core::domain::RepositoryRequirement::WorkingTree,
            )
            .and_then(|()| run(Arc::clone(&repo)))
        };
        msg_tx.refresh_other_tracking(repo_id, repo.as_ref());
        let outcome = GitOperationTask::outcome(&result);
        let message = finish(repo_id, result);
        operation.finish(outcome, message);
    });
}

fn repo_action_finished(
    action: RepoActionKind,
) -> impl FnOnce(RepoId, Result<(), Error>) -> InternalMsg + Send + 'static {
    move |repo_id, result| InternalMsg::RepoActionFinished {
        repo_id,
        action,
        result,
    }
}

fn schedule_repo_action<F>(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    action: RepoActionKind,
    context: Option<String>,
    run: F,
) where
    F: FnOnce(Arc<dyn GitRepository>) -> Result<(), Error> + Send + 'static,
{
    schedule_repo_action_with_hook(
        executor,
        repos,
        msg_tx,
        repo_id,
        action,
        context,
        move |repo, _cancellation| run(repo),
        |_msg_tx, _repo_id, _result| {},
        repo_action_finished(action),
    );
}

fn send_refresh_branches_on_success(
    msg_tx: &StoreWorkerSender,
    repo_id: RepoId,
    result: &Result<(), Error>,
) {
    if result.is_ok() {
        send_or_log(msg_tx, Msg::RefreshBranches { repo_id });
    }
}

fn sorted_unique_paths(paths: &[PathBuf]) -> Vec<&Path> {
    let mut unique = paths.iter().map(PathBuf::as_path).collect::<Vec<_>>();
    unique.sort();
    unique.dedup();
    unique
}

/// Where an action on a branch runs: here, or in the other worktree that has
/// the branch checked out (git refuses to check a branch out twice).
enum BranchActionHost {
    Here,
    OtherWorktree(PathBuf),
}

/// What to do when the branch lives in another worktree.
#[derive(Clone, Copy)]
enum WorktreeRedirect {
    /// Run nothing; just report the worktree so it gets opened.
    OpenOnly,
    /// Run the action through a handle opened at that worktree, then open it.
    RunThere,
}

fn branch_action_host(repo: &dyn GitRepository, branch: &str) -> Result<BranchActionHost, Error> {
    Ok(match repo.branch_checked_out_in_other_worktree(branch)? {
        Some(path) => BranchActionHost::OtherWorktree(path),
        None => BranchActionHost::Here,
    })
}

/// Opens `path` and checks it is a different worktree that still has `branch`
/// checked out, so the action never lands somewhere unexpected.
fn open_worktree_holding_branch(
    backend: &dyn GitBackend,
    origin: &dyn GitRepository,
    path: &Path,
    branch: &str,
    cancellation: &CancellationToken,
) -> Result<Arc<dyn GitRepository>, Error> {
    let handle = backend.open(path)?;
    if handle.spec().workdir == origin.spec().workdir {
        return Err(Error::new(ErrorKind::Backend(format!(
            "worktree at '{}' is this repository's own working directory",
            path.display()
        ))));
    }
    let current = handle.current_branch(cancellation)?;
    if current != branch {
        return Err(Error::new(ErrorKind::Backend(format!(
            "the worktree at '{}' no longer has branch '{branch}' checked out",
            path.display()
        ))));
    }
    Ok(handle)
}

fn is_branch_not_fully_merged(result: &Result<(), Error>) -> bool {
    matches!(
        result,
        Err(error) if matches!(
            error.kind(),
            ErrorKind::Git(failure) if failure.id() == GitFailureId::BranchNotFullyMerged
        )
    )
}

fn is_branch_already_exists(result: &Result<(), Error>) -> bool {
    matches!(
        result,
        Err(error) if matches!(
            error.kind(),
            ErrorKind::Git(failure) if failure.id() == GitFailureId::BranchAlreadyExists
        )
    )
}

/// Finish an action that hit an existing branch: refresh the possibly stale
/// branch list and let shared state open the collision prompt.
fn finish_branch_collision(
    operation: GitOperationTask,
    msg_tx: &StoreWorkerSender,
    action: RepoActionKind,
    prompt: BranchExistsPromptState,
    result: &Result<(), Error>,
) {
    send_or_log(
        msg_tx,
        Msg::RefreshBranches {
            repo_id: prompt.repo_id,
        },
    );
    let outcome = GitOperationTask::outcome(result);
    operation.finish(outcome, InternalMsg::BranchAlreadyExists { action, prompt });
}

/// Runs `run` on `branch` where git allows it, redirecting to the worktree
/// that has the branch checked out.
#[allow(clippy::too_many_arguments)]
fn schedule_branch_action(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    backend: Arc<dyn GitBackend>,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    action: RepoActionKind,
    context: Option<String>,
    branch: String,
    redirect: WorktreeRedirect,
    run: impl FnOnce(&dyn GitRepository, &CancellationToken) -> Result<(), Error> + Send + 'static,
) {
    spawn_repo_action(
        executor,
        repos,
        repo_id,
        msg_tx,
        action,
        move |repo, msg_tx| {
            let operation =
                GitOperationTask::start(repo_id, action.hook_activity_label(), context, &msg_tx);
            let (host, result, ran) = {
                let _scope = operation.attach();
                match branch_action_host(&*repo, &branch) {
                    Err(err) => (BranchActionHost::Here, Err(err), false),
                    Ok(BranchActionHost::Here) => (
                        BranchActionHost::Here,
                        run(&*repo, operation.cancellation()),
                        true,
                    ),
                    Ok(BranchActionHost::OtherWorktree(path)) => {
                        let (result, ran) = match redirect {
                            WorktreeRedirect::OpenOnly => (Ok(()), false),
                            WorktreeRedirect::RunThere => (
                                open_worktree_holding_branch(
                                    &*backend,
                                    &*repo,
                                    &path,
                                    &branch,
                                    operation.cancellation(),
                                )
                                .and_then(|handle| run(&*handle, operation.cancellation())),
                                true,
                            ),
                        };
                        (BranchActionHost::OtherWorktree(path), result, ran)
                    }
                }
            };
            if ran {
                send_refresh_branches_on_success(&msg_tx, repo_id, &result);
            }
            let outcome = GitOperationTask::outcome(&result);
            let message = match host {
                BranchActionHost::Here => InternalMsg::RepoActionFinished {
                    repo_id,
                    action,
                    result,
                },
                BranchActionHost::OtherWorktree(worktree_path) => {
                    InternalMsg::RepoActionFinishedInWorktree {
                        repo_id,
                        action,
                        worktree_path,
                        result,
                    }
                }
            };
            operation.finish(outcome, message);
        },
    );
}

pub(super) fn schedule_checkout_branch(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    backend: Arc<dyn GitBackend>,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    name: String,
    follow_submodules: bool,
) {
    let context = single_line_context(&name);
    let branch = name.clone();
    let follow_tx = msg_tx.clone();
    schedule_branch_action(
        executor,
        repos,
        backend,
        msg_tx,
        repo_id,
        RepoActionKind::CheckoutBranch,
        context,
        branch,
        WorktreeRedirect::OpenOnly,
        move |repo, _cancellation| {
            following_submodule_pointers(repo, follow_submodules, &follow_tx, repo_id, || {
                repo.checkout_branch(&name)
            })
        },
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn schedule_checkout_remote_branch(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    backend: Arc<dyn GitBackend>,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    remote: String,
    branch: String,
    local_branch: String,
    mode: CheckoutRemoteBranchMode,
    follow_submodules: bool,
) {
    let context = single_line_context(format!("{remote}/{branch} → {local_branch}"));
    let target = local_branch.clone();
    let follow_tx = msg_tx.clone();
    let run = move |repo: &dyn GitRepository, _cancellation: &CancellationToken| {
        following_submodule_pointers(repo, follow_submodules, &follow_tx, repo_id, || {
            repo.checkout_remote_branch(&remote, &branch, &local_branch, mode)
        })
    };
    match mode {
        CheckoutRemoteBranchMode::Create => schedule_repo_action_with_hook(
            executor,
            repos,
            msg_tx,
            repo_id,
            RepoActionKind::CheckoutRemoteBranch,
            context,
            move |repo, cancellation| run(repo.as_ref(), cancellation),
            send_refresh_branches_on_success,
            repo_action_finished(RepoActionKind::CheckoutRemoteBranch),
        ),
        CheckoutRemoteBranchMode::Overwrite => schedule_branch_action(
            executor,
            repos,
            backend,
            msg_tx,
            repo_id,
            RepoActionKind::CheckoutRemoteBranch,
            context,
            target,
            WorktreeRedirect::RunThere,
            run,
        ),
    }
}

pub(super) fn schedule_checkout_commit(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    commit_id: gitcomet_core::domain::CommitId,
    follow_submodules: bool,
) {
    let context = Some(short_commit_id(commit_id.as_ref()));
    let follow_tx = msg_tx.clone();
    schedule_repo_action_with_hook(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoActionKind::CheckoutCommit,
        context,
        move |repo, _cancellation| {
            following_submodule_pointers(
                repo.as_ref(),
                follow_submodules,
                &follow_tx,
                repo_id,
                || repo.checkout_commit(&commit_id),
            )
        },
        |_msg_tx, _repo_id, _result| {},
        repo_action_finished(RepoActionKind::CheckoutCommit),
    );
}

pub(super) fn schedule_create_branch(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    name: String,
    target: String,
) {
    let context = single_line_context(format!("{name} at {target}"));
    schedule_repo_action_with_hook(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoActionKind::CreateBranch,
        context,
        move |repo, _cancellation| {
            let target = gitcomet_core::domain::CommitId(target.into());
            repo.create_branch(&name, &target)
        },
        send_refresh_branches_on_success,
        repo_action_finished(RepoActionKind::CreateBranch),
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn schedule_create_branch_and_checkout(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    backend: Arc<dyn GitBackend>,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    name: String,
    target: String,
    force: bool,
    follow_submodules: bool,
) {
    let context = single_line_context(format!("{name} at {target}"));
    let follow_tx = msg_tx.clone();
    if force {
        let branch = name.clone();
        schedule_branch_action(
            executor,
            repos,
            backend,
            msg_tx,
            repo_id,
            RepoActionKind::CreateBranchAndCheckout,
            context,
            branch,
            WorktreeRedirect::RunThere,
            move |repo, _cancellation| {
                let target_id = gitcomet_core::domain::CommitId(target.into());
                following_submodule_pointers(repo, follow_submodules, &follow_tx, repo_id, || {
                    repo.create_branch_force_and_checkout(&name, &target_id)
                })
            },
        );
        return;
    }

    spawn_repo_action(
        executor,
        repos,
        repo_id,
        msg_tx,
        RepoActionKind::CreateBranchAndCheckout,
        move |repo, msg_tx| {
            let operation = GitOperationTask::start(
                repo_id,
                RepoActionKind::CreateBranchAndCheckout.hook_activity_label(),
                context,
                &msg_tx,
            );
            let created = {
                let _scope = operation.attach();
                let target_id = gitcomet_core::domain::CommitId(target.clone().into());
                repo.create_branch(&name, &target_id)
            };
            if is_branch_already_exists(&created) {
                finish_branch_collision(
                    operation,
                    &msg_tx,
                    RepoActionKind::CreateBranchAndCheckout,
                    BranchExistsPromptState {
                        repo_id,
                        name,
                        target,
                        operation: BranchExistsPromptOperation::CreateBranch,
                    },
                    &created,
                );
                return;
            }

            let refresh = created.is_ok();
            let result = {
                let _scope = operation.attach();
                created.and_then(|()| {
                    following_submodule_pointers(
                        repo.as_ref(),
                        follow_submodules,
                        &follow_tx,
                        repo_id,
                        || repo.checkout_branch(&name),
                    )
                })
            };
            if refresh {
                send_or_log(&msg_tx, Msg::RefreshBranches { repo_id });
            }
            let outcome = GitOperationTask::outcome(&result);
            operation.finish(
                outcome,
                InternalMsg::RepoActionFinished {
                    repo_id,
                    action: RepoActionKind::CreateBranchAndCheckout,
                    result,
                },
            );
        },
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn schedule_rename_branch(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    backend: Arc<dyn GitBackend>,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    old_name: String,
    new_name: String,
    force: bool,
) {
    let context = single_line_context(format!("{old_name} → {new_name}"));
    if force {
        let branch = new_name.clone();
        schedule_branch_action(
            executor,
            repos,
            backend,
            msg_tx,
            repo_id,
            RepoActionKind::RenameBranch,
            context,
            branch,
            WorktreeRedirect::RunThere,
            move |repo, cancellation| {
                repo.rename_branch_force(&old_name, &new_name)?;
                move_branch_keys(repo, &old_name, &new_name, cancellation)
            },
        );
        return;
    }

    spawn_repo_action(
        executor,
        repos,
        repo_id,
        msg_tx,
        RepoActionKind::RenameBranch,
        move |repo, msg_tx| {
            let operation = GitOperationTask::start(
                repo_id,
                RepoActionKind::RenameBranch.hook_activity_label(),
                context,
                &msg_tx,
            );
            let result = {
                let _scope = operation.attach();
                repo.rename_branch(&old_name, &new_name).and_then(|()| {
                    move_branch_keys(
                        repo.as_ref(),
                        &old_name,
                        &new_name,
                        operation.cancellation(),
                    )
                })
            };
            if is_branch_already_exists(&result) {
                finish_branch_collision(
                    operation,
                    &msg_tx,
                    RepoActionKind::RenameBranch,
                    BranchExistsPromptState {
                        repo_id,
                        name: new_name,
                        target: old_name.clone(),
                        operation: BranchExistsPromptOperation::RenameBranch { old_name },
                    },
                    &result,
                );
                return;
            }
            send_refresh_branches_on_success(&msg_tx, repo_id, &result);
            let outcome = GitOperationTask::outcome(&result);
            operation.finish(
                outcome,
                InternalMsg::RepoActionFinished {
                    repo_id,
                    action: RepoActionKind::RenameBranch,
                    result,
                },
            );
        },
    );
}

pub(super) fn schedule_delete_branch(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    name: String,
    force: bool,
) {
    if force {
        schedule_force_delete_branch(executor, repos, msg_tx, repo_id, name);
        return;
    }
    let context = single_line_context(&name);
    let refused_name = name.clone();
    schedule_repo_action_with_hook(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoActionKind::DeleteBranch,
        context,
        move |repo, cancellation| {
            repo.delete_branch(&name)?;
            clear_branch_keys(repo.as_ref(), &[&name], cancellation)
        },
        send_refresh_branches_on_success,
        move |repo_id, result| {
            if is_branch_not_fully_merged(&result) {
                InternalMsg::BranchNotFullyMerged {
                    repo_id,
                    name: refused_name,
                }
            } else {
                InternalMsg::RepoActionFinished {
                    repo_id,
                    action: RepoActionKind::DeleteBranch,
                    result,
                }
            }
        },
    );
}

/// Delete a batch of local branches in one action.
///
/// Loops the existing single-branch backend calls rather than adding a batch
/// trait method: local deletes touch only refs, so there is no round trip to
/// save, and looping keeps every backend working unchanged.
///
/// A partial failure is the normal case, not an exception — some branches in a
/// group are merged and some are not — so every name is attempted and the
/// failures are summarised into one error rather than aborting on the first.
pub(super) fn schedule_delete_branches(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    names: Vec<String>,
    force: bool,
) {
    let context = single_line_context(format!(
        "{} branches: {}",
        names.len(),
        crate::name_summary::elide_names(&names, ", ")
    ));
    schedule_repo_action_with_hook(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoActionKind::DeleteBranches,
        context,
        move |repo, cancellation| {
            let total = names.len();
            let mut failed: Vec<String> = Vec::new();
            let mut first_error: Option<String> = None;
            for name in &names {
                let result = if force {
                    repo.delete_branch_force(name)
                } else {
                    repo.delete_branch(name)
                }
                .and_then(|()| clear_branch_keys(repo.as_ref(), &[name], cancellation));
                if let Err(err) = result {
                    if matches!(err.kind(), gitcomet_core::error::ErrorKind::Cancelled) {
                        return Err(err);
                    }
                    failed.push(name.clone());
                    first_error.get_or_insert_with(|| err.to_string());
                }
            }

            if failed.is_empty() {
                return Ok(());
            }
            Err(Error::new(gitcomet_core::error::ErrorKind::Backend(
                delete_branches_failure_message(total, &failed, force, first_error.as_deref()),
            )))
        },
        // Refresh even on a partial failure: the branches that did get deleted
        // are gone, and leaving them in the sidebar would be a lie.
        |msg_tx, repo_id, _result| send_or_log(msg_tx, Msg::RefreshBranches { repo_id }),
        repo_action_finished(RepoActionKind::DeleteBranches),
    );
}

/// Summarises which branches survived a batch delete, and why.
///
/// Carries git's own first error: "not fully merged" is the common cause but
/// not the only one — a branch checked out in a linked worktree fails too, and
/// pointing that user at Force delete would send them round the same loop.
///
/// The name list is elided through [`crate::name_summary`], so this toast stops
/// at the same count and in the same words as the confirm dialog that produced
/// the delete.
fn delete_branches_failure_message(
    total: usize,
    failed: &[String],
    force: bool,
    first_error: Option<&str>,
) -> String {
    let deleted = total - failed.len();
    let noun = crate::name_summary::branch_noun(total);
    let names = crate::name_summary::elide_names(failed, ", ");
    let mut message = format!("Deleted {deleted} of {total} {noun}. Failed: {names}");
    if let Some(error) = first_error.map(str::trim).filter(|error| !error.is_empty()) {
        message.push_str(&format!(". {error}"));
    }
    if !force {
        message.push_str(". Branches that are not fully merged need Force delete.");
    }
    message
}

fn schedule_force_delete_branch(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    name: String,
) {
    let context = single_line_context(&name);
    schedule_repo_action_with_hook(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoActionKind::ForceDeleteBranch,
        context,
        move |repo, cancellation| {
            repo.delete_branch_force(&name)?;
            clear_branch_keys(repo.as_ref(), &[&name], cancellation)
        },
        send_refresh_branches_on_success,
        repo_action_finished(RepoActionKind::ForceDeleteBranch),
    );
}

pub(super) fn schedule_stage(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    request: StageRequest,
) {
    let StageRequest { selection, guard } = request;
    let action = selection.action();
    let (context, completed_paths) = match &selection {
        StageSelection::Path(path) => (path_context(path), vec![path.clone()].into()),
        StageSelection::Paths(paths) => (paths_context(paths.as_slice(), "files"), paths.clone()),
    };
    schedule_repo_action_with_hook(
        executor,
        repos,
        msg_tx,
        repo_id,
        action,
        context,
        move |repo, cancellation| {
            if let Some(guard) = guard {
                let conflicts = match guard {
                    StageGuard::Scanned(paths) => paths,
                    StageGuard::CurrentStatus => {
                        let status = repo.worktree_status(cancellation)?;
                        crate::msg::conflicted_stage_paths(&status, selection.paths()).into()
                    }
                };
                for path in conflicts.as_slice() {
                    if gitcomet_core::conflict_session::worktree_file_has_conflict_markers(
                        &repo.spec().workdir.join(path),
                    )? {
                        return Err(Error::new(ErrorKind::Backend(format!(
                            "{} contains conflict markers. Stage again to review them.",
                            path.display()
                        ))));
                    }
                }
            }
            match selection {
                StageSelection::Path(path) => repo.stage(&[&path]),
                StageSelection::Paths(paths) => repo.stage(&sorted_unique_paths(paths.as_slice())),
            }
        },
        |_msg_tx, _repo_id, _result| {},
        move |repo_id, result| InternalMsg::RepoPathsActionFinished {
            repo_id,
            action,
            paths: completed_paths,
            result,
        },
    );
}

pub(super) fn schedule_unstage_path(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    path: PathBuf,
) {
    let context = path_context(&path);
    let completed_paths = vec![path.clone()].into();
    schedule_repo_action_with_hook(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoActionKind::UnstagePath,
        context,
        move |repo, _cancellation| {
            let path_ref: &Path = &path;
            repo.unstage(&[path_ref])
        },
        |_msg_tx, _repo_id, _result| {},
        move |repo_id, result| InternalMsg::RepoPathsActionFinished {
            repo_id,
            action: RepoActionKind::UnstagePath,
            paths: completed_paths,
            result,
        },
    );
}

pub(super) fn schedule_unstage_paths(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    paths: RepoPathList,
) {
    let context = paths_context(paths.as_slice(), "files");
    let completed_paths = paths.clone();
    schedule_repo_action_with_hook(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoActionKind::UnstagePaths,
        context,
        move |repo, _cancellation| repo.unstage(&sorted_unique_paths(paths.as_slice())),
        |_msg_tx, _repo_id, _result| {},
        move |repo_id, result| InternalMsg::RepoPathsActionFinished {
            repo_id,
            action: RepoActionKind::UnstagePaths,
            paths: completed_paths,
            result,
        },
    );
}

/// Discards `paths`, moving the checkouts of the submodules among them to
/// the pointers the discard restores, as `policy` says.
#[allow(clippy::too_many_arguments)]
pub(super) fn schedule_discard_worktree_changes(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    backend: Arc<dyn GitBackend>,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    action: RepoActionKind,
    paths: Vec<PathBuf>,
    policy: SubmoduleCheckoutPolicy,
    target: gitcomet_core::submodule_checkout::DiscardTarget,
) {
    let context = match paths.as_slice() {
        [path] => path_context(path),
        paths => paths_context(paths, "files"),
    };
    schedule_submodule_checkout(
        executor,
        repos,
        (policy == SubmoduleCheckoutPolicy::KeepWorkAndCheckOut).then_some(backend),
        msg_tx,
        repo_id,
        action,
        context,
        paths.clone(),
        move |repo| {
            repo.discard_worktree_changes_with_submodules(
                &sorted_unique_paths(&paths),
                policy,
                target,
            )
        },
    );
}

pub(super) fn schedule_update_submodule_to_recorded(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    backend: Arc<dyn GitBackend>,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    path: PathBuf,
    policy: SubmoduleCheckoutPolicy,
) {
    schedule_submodule_checkout(
        executor,
        repos,
        (policy == SubmoduleCheckoutPolicy::KeepWorkAndCheckOut).then_some(backend),
        msg_tx,
        repo_id,
        RepoActionKind::UpdateSubmoduleToRecorded,
        path_context(&path),
        vec![path.clone()],
        move |repo| repo.update_submodule_to_recorded(&path, policy),
    );
}

/// Runs an action that may move submodule checkouts, reports what moved, and
/// finishes for `paths`, which name the operation a guard prompt runs again.
/// With `stash_in`, the action may stash inside the submodules among `paths`,
/// so it holds their mutation gates as their own tabs' stash actions do.
#[allow(clippy::too_many_arguments)]
fn schedule_submodule_checkout(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    stash_in: Option<Arc<dyn GitBackend>>,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    action: RepoActionKind,
    context: Option<String>,
    paths: Vec<PathBuf>,
    run: impl FnOnce(&dyn GitRepository) -> Result<SubmoduleCheckoutReport, Error> + Send + 'static,
) {
    spawn_repo_action(
        executor,
        repos,
        repo_id,
        msg_tx,
        action,
        move |repo, msg_tx| {
            let gates = stash_in
                .map(|backend| submodule_gates(backend.as_ref(), repo.as_ref(), &paths))
                .unwrap_or_default();
            let operation =
                GitOperationTask::start(repo_id, action.hook_activity_label(), context, &msg_tx);
            let result = {
                let _writes: Vec<_> = gates
                    .values()
                    .map(|gate| gate.write().unwrap_or_else(|error| error.into_inner()))
                    .collect();
                let _scope = operation.attach();
                run(repo.as_ref())
            };
            // What the other submodules did is reported either way; a
            // failed one fails the action.
            let result = result.and_then(|report| {
                let failed = report.failure();
                if !report.is_empty() {
                    send_or_log(
                        &msg_tx,
                        Msg::Internal(InternalMsg::SubmoduleCheckoutReported { repo_id, report }),
                    );
                }
                failed.map_or(Ok(()), Err)
            });
            let outcome = GitOperationTask::outcome(&result);
            operation.finish(
                outcome,
                InternalMsg::RepoPathsActionFinished {
                    repo_id,
                    action,
                    paths: paths.into(),
                    result,
                },
            );
        },
    );
}

/// The mutation gates of the loaded repositories at `paths` in `parent`,
/// keyed as every holder of several gates orders them.
fn submodule_gates(
    backend: &dyn GitBackend,
    parent: &dyn GitRepository,
    paths: &[PathBuf],
) -> std::collections::BTreeMap<PathBuf, Arc<std::sync::RwLock<()>>> {
    paths
        .iter()
        .filter_map(|path| {
            let workdir = parent.spec().workdir.join(path);
            if !workdir.join(".git").exists() {
                return None;
            }
            let submodule = backend.open(&workdir).ok()?;
            let key = submodule
                .common_dir()
                .unwrap_or_else(|| submodule.spec().workdir.clone());
            Some((
                key,
                super::super::mutation_gate::for_repo(submodule.as_ref()),
            ))
        })
        .collect()
}

/// Runs `operation`, then checks out the first-level submodules whose
/// recorded commit it moved and that were in sync before, and reports them.
pub(super) fn following_submodule_pointers<T>(
    repo: &dyn GitRepository,
    follow: bool,
    msg_tx: &StoreWorkerSender,
    repo_id: RepoId,
    operation: impl FnOnce() -> Result<T, Error>,
) -> Result<T, Error> {
    let report_failure = |what: &str, error: Error| {
        send_or_log(
            msg_tx,
            Msg::ReportError {
                repo_id: Some(repo_id),
                message: format!("{what}: {error}"),
            },
        );
    };
    // A snapshot that cannot be read leaves the submodules where they are;
    // the operation itself does not fail because of it.
    let snapshot = if follow {
        repo.submodule_pointer_snapshot()
            .map_err(|error| report_failure("Could not read the submodules, so none follow", error))
            .ok()
            .flatten()
    } else {
        None
    };
    let result = operation();
    if result.is_ok()
        && let Some(snapshot) = snapshot
    {
        match repo.follow_submodule_pointers(&snapshot) {
            Ok(report) if report.is_empty() => {}
            Ok(report) => send_or_log(
                msg_tx,
                Msg::Internal(InternalMsg::SubmodulePointersFollowed { repo_id, report }),
            ),
            Err(error) => report_failure("Moving submodules to their new commits failed", error),
        }
    }
    result
}

fn commit_context(message: &str, hooks: GitHooks) -> Option<String> {
    let subject = message_subject(message).unwrap_or_else(|| "No commit message".to_string());
    Some(if hooks.skipped() {
        format!("{subject} · skipping pre-commit and commit-msg")
    } else {
        subject
    })
}

#[test]
fn commit_activity_names_only_the_hooks_skipped_by_no_verify() {
    assert_eq!(
        commit_context("ship\n\nbody", GitHooks::Run).as_deref(),
        Some("ship")
    );
    assert_eq!(
        commit_context("ship\n\nbody", GitHooks::Skip).as_deref(),
        Some("ship · skipping pre-commit and commit-msg")
    );
}

pub(super) fn schedule_commit(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    request: crate::model::CommitRequest,
    identity: Option<gitcomet_core::commit_identity::CommitIdentity>,
    auth: Option<StagedGitAuth>,
    shelve: Option<(Arc<dyn GitBackend>, crate::model::SubmoduleShelve)>,
) {
    let context = commit_context(&request.message, request.hooks);
    let (message, amend, hooks) = (request.message.clone(), request.amend, request.hooks);
    let finished_shelve = shelve.as_ref().map(|(_, shelve)| shelve.clone());
    let stranded_tx = msg_tx.clone();
    schedule_repo_action_with_result(
        executor,
        repos,
        msg_tx,
        repo_id,
        if amend { "Amend commit" } else { "Commit" },
        context,
        move |repo| {
            let report_stranded = |message: String| {
                send_or_log(
                    &stranded_tx,
                    Msg::ReportError {
                        repo_id: Some(repo_id),
                        message,
                    },
                );
            };
            let shelved = match &shelve {
                Some((backend, shelve)) => shelve_submodule_changes(
                    backend.as_ref(),
                    repo.as_ref(),
                    shelve,
                    &report_stranded,
                )?,
                None => Vec::new(),
            };
            let result = run_with_git_auth(auth, || {
                if amend {
                    repo.commit_amend_with_hooks(&message, identity.as_ref(), hooks)
                } else {
                    repo.commit_with_hooks(&message, identity.as_ref(), hooks)
                }
            });
            if let Err(error) = &result
                && !shelved.is_empty()
            {
                if matches!(error.kind(), ErrorKind::CommitHeadChanged { .. }) {
                    let paths = shelved
                        .iter()
                        .map(|entry| entry.path.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", ");
                    report_stranded(format!(
                        "HEAD changed. The changes in {paths} remain stashed."
                    ));
                } else {
                    // A sign-in retry shelves the changes again.
                    give_back_shelved(&shelved, &report_stranded);
                }
            }
            result
        },
        move |repo_id, result| InternalMsg::CommitFinished {
            repo_id,
            request,
            shelve: finished_shelve,
            result,
        },
    );
}

pub(super) fn schedule_record_submodule_commit(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    path: PathBuf,
    record: crate::model::SubmoduleRecord,
    hooks: GitHooks,
    identity: Option<gitcomet_core::commit_identity::CommitIdentity>,
) {
    use crate::model::SubmoduleRecord;
    let (label, context) = match &record {
        SubmoduleRecord::New { message } => ("Commit", commit_context(message, hooks)),
        SubmoduleRecord::Amend { .. } => (
            "Amend commit",
            commit_context(&path.to_string_lossy(), hooks),
        ),
    };
    schedule_repo_action_with_result(
        executor,
        repos,
        msg_tx,
        repo_id,
        label,
        context,
        move |repo| match record {
            SubmoduleRecord::New { message } => {
                repo.record_submodule_commit(&path, &message, identity.as_ref(), hooks)
            }
            SubmoduleRecord::Amend { expected } => {
                repo.amend_submodule_record(&path, &expected, identity.as_ref(), hooks)
            }
        },
        move |repo_id, result| InternalMsg::SubmoduleRecorded { repo_id, result },
    );
}

/// A stash the commit's shelve made in one submodule.
struct Shelved {
    path: PathBuf,
    submodule: Arc<dyn GitRepository>,
    stash: gitcomet_core::domain::CommitId,
}

/// Stashes the tracked changes in each submodule `shelve` names, through the
/// submodule's own repository and under its mutation gate, as its own tab's
/// stash actions run. The first failure gives back what was stashed and
/// stops the commit.
fn shelve_submodule_changes(
    backend: &dyn GitBackend,
    parent: &dyn GitRepository,
    shelve: &crate::model::SubmoduleShelve,
    report_stranded: &dyn Fn(String),
) -> Result<Vec<Shelved>, Error> {
    let mut shelved = Vec::new();
    for path in &shelve.paths {
        let stashed = backend
            .open(&parent.spec().workdir.join(path))
            .and_then(|submodule| {
                let gate = super::super::mutation_gate::for_repo(submodule.as_ref());
                let _write = gate.write().unwrap_or_else(|error| error.into_inner());
                let before = newest_stash(submodule.as_ref())?;
                submodule.stash_create(&shelve.message, false)?;
                // A submodule with nothing Git would stash makes no entry.
                Ok(newest_stash(submodule.as_ref())?
                    .filter(|after| before.as_ref() != Some(after))
                    .map(|stash| Shelved {
                        path: path.clone(),
                        submodule,
                        stash,
                    }))
            });
        match stashed {
            Ok(entry) => shelved.extend(entry),
            Err(error) => {
                give_back_shelved(&shelved, report_stranded);
                return Err(Error::new(ErrorKind::Backend(format!(
                    "Stashing the changes in {} failed. Check its stash before retrying. Nothing was committed. {error}",
                    path.display()
                ))));
            }
        }
    }
    Ok(shelved)
}

fn newest_stash(
    repo: &dyn GitRepository,
) -> Result<Option<gitcomet_core::domain::CommitId>, Error> {
    Ok(repo
        .stash_list(&CancellationToken::new())?
        .into_iter()
        .find(|entry| entry.index == 0)
        .map(|entry| entry.id))
}

/// After the commit failed: applies and drops each shelved stash, and reports
/// through `report_stranded` the submodules whose changes stay stashed.
fn give_back_shelved(shelved: &[Shelved], report_stranded: &dyn Fn(String)) {
    let stranded: Vec<String> = gitcomet_core::git_operation::with_rollback(|| {
        shelved
            .iter()
            .filter_map(|entry| {
                let gate = super::super::mutation_gate::for_repo(entry.submodule.as_ref());
                let _write = gate.write().unwrap_or_else(|error| error.into_inner());
                let given_back = entry.submodule.stash_apply(&entry.stash).and_then(|()| {
                    let index = entry
                        .submodule
                        .stash_list(&CancellationToken::new())?
                        .into_iter()
                        .find(|stashed| stashed.id == entry.stash)
                        .map(|stashed| stashed.index);
                    index.map_or(Ok(()), |index| entry.submodule.stash_drop(index))
                });
                given_back.err().map(|_| entry.path.display().to_string())
            })
            .collect()
    });
    if !stranded.is_empty() {
        report_stranded(format!(
            "Nothing was committed, and the changes shelved in {} could not be put back. \
             They stay in the stash there.",
            stranded.join(", ")
        ));
    }
}

pub(super) fn schedule_stash(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    submission: StashSubmission,
    state: Arc<std::sync::RwLock<Arc<crate::model::AppState>>>,
) {
    use gitcomet_core::stash::StashOutcome;
    let (lifetime, request, completion) = match submission {
        StashSubmission::All {
            message,
            include_untracked,
        } => {
            return schedule_stash_all(
                executor,
                repos,
                msg_tx,
                repo_id,
                message,
                include_untracked,
            );
        }
        StashSubmission::Selected {
            lifetime,
            request,
            completion,
        } => (lifetime, request, completion),
    };
    let missing = completion.clone();
    spawn_with_repo_or_else(
        executor,
        repos,
        repo_id,
        msg_tx,
        move |repo, tx| {
            let operation = GitOperationTask::start(
                repo_id,
                RepoActionKind::Stash.hook_activity_label(),
                message_subject(&request.message),
                &tx,
            );
            let outcome = {
                let _scope = operation.attach();
                super::super::mutation_gate::with_exclusive_worktree(
                    repo.as_ref(),
                    tx.filesystem,
                    || {
                        if !state
                            .read()
                            .unwrap_or_else(|e| e.into_inner())
                            .repos
                            .iter()
                            .any(|r| r.id == repo_id && r.lifetime() == lifetime)
                        {
                            return Err(Error::new(ErrorKind::RepositoryChanged));
                        }
                        repo.stash_create_selected(&request)
                    },
                )
            };
            if outcome.is_ok() {
                send_or_log(&tx, Msg::LoadStashes { repo_id });
            }
            let _ = completion.try_send(outcome.clone());
            let result = outcome.and_then(|outcome| match outcome {
                StashOutcome::Created => Ok(()),
                StashOutcome::CleanupIncomplete { stash, detail } => {
                    Err(Error::new(ErrorKind::Backend(format!(
                        "Stash {} was saved, but cleanup failed. {detail}",
                        stash.short()
                    ))))
                }
            });
            operation.finish(
                GitOperationTask::outcome(&result),
                repo_action_finished(RepoActionKind::Stash)(repo_id, result),
            );
        },
        move |tx| {
            let error = missing_repo_error(repo_id);
            let _ = missing.try_send(Err(error.clone()));
            send_or_log(
                &tx,
                Msg::Internal(repo_action_finished(RepoActionKind::Stash)(
                    repo_id,
                    Err(error),
                )),
            );
        },
    );
}

fn schedule_stash_all(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    repo_id: RepoId,
    message: String,
    include_untracked: bool,
) {
    let subject = message_subject(&message).unwrap_or_else(|| "Working tree changes".to_string());
    let context = single_line_context(if include_untracked {
        format!("{subject} · including untracked files")
    } else {
        subject
    });
    schedule_repo_action_with_hook(
        executor,
        repos,
        msg_tx,
        repo_id,
        RepoActionKind::Stash,
        context,
        move |repo, _cancellation| repo.stash_create(&message, include_untracked),
        |msg_tx, repo_id, result| {
            if result.is_ok() {
                send_or_log(msg_tx, Msg::LoadStashes { repo_id });
            }
        },
        repo_action_finished(RepoActionKind::Stash),
    );
}

fn resolve_stash_index(
    repo: &dyn GitRepository,
    stash: &StashTarget,
    expected: Option<usize>,
) -> Result<usize, Error> {
    let entries = repo.stash_list(&gitcomet_core::services::CancellationToken::new())?;
    stash
        .resolve(&entries)
        .map(|entry| entry.index)
        .filter(|&index| expected.is_none_or(|slot| index == slot))
        .ok_or_else(|| {
            Error::new(ErrorKind::Backend(
                "The stash list changed. Select the stash again.".to_owned(),
            ))
        })
}

impl StashAction {
    pub(super) fn schedule(
        self,
        executor: &TaskExecutor,
        repos: &RepositoryRuntimes,
        msg_tx: StoreWorkerSender,
        repo_id: RepoId,
        stash: StashTarget,
        follow_submodules: bool,
    ) {
        let index = stash.index;
        let reference = format!("stash@{{{index}}}");
        let (kind, context) = match &self {
            StashAction::Apply => (RepoActionKind::ApplyStash, Some(reference)),
            StashAction::Pop => (RepoActionKind::PopStash, Some(reference)),
            StashAction::Drop => (RepoActionKind::DropStash, Some(reference)),
            StashAction::Branch(name) => (
                RepoActionKind::StashBranch,
                single_line_context(format!("{name} from {reference}")),
            ),
        };
        let refresh = msg_tx.clone();
        let follow_tx = msg_tx.clone();
        schedule_repo_action(
            executor,
            repos,
            msg_tx,
            repo_id,
            kind,
            context,
            move |repo| {
                let reload = || send_or_log(&refresh, Msg::LoadStashes { repo_id });
                // The branch prompt follows its entry while the user names
                // the branch. Immediate actions require the original slot.
                let expected = (!matches!(self, Self::Branch(_))).then_some(index);
                let index = resolve_stash_index(repo.as_ref(), &stash, expected)
                    .inspect_err(|_| reload())?;
                let drop_applied = || {
                    // A checkout hook or another Git client can move the
                    // entry during apply. Only drop the slot we verified.
                    resolve_stash_index(repo.as_ref(), &stash, Some(index)).map_err(|error| {
                        Error::new(ErrorKind::Backend(format!(
                            "Stash applied but not dropped. {error}"
                        )))
                    })?;
                    repo.stash_drop(index)
                };
                let apply = || {
                    following_submodule_pointers(
                        repo.as_ref(),
                        follow_submodules,
                        &follow_tx,
                        repo_id,
                        || repo.stash_apply(&stash.key.id),
                    )
                };
                let result = match self {
                    StashAction::Apply => return apply(),
                    StashAction::Pop => {
                        apply()?;
                        drop_applied()
                    }
                    StashAction::Drop => repo.stash_drop(index),
                    StashAction::Branch(name) => following_submodule_pointers(
                        repo.as_ref(),
                        follow_submodules,
                        &follow_tx,
                        repo_id,
                        || repo.stash_apply_on_new_branch(&name, &stash.key.id),
                    )
                    .and_then(|()| drop_applied()),
                };
                reload();
                result
            },
        );
    }
}

#[cfg(test)]
mod sorted_unique_paths_tests {
    use super::sorted_unique_paths;
    use std::path::{Path, PathBuf};

    #[test]
    fn paths_are_sorted_and_duplicates_keep_the_first_spelling() {
        let paths =
            ["b/z.rs", "a.rs", "b//a.rs", "a.rs", "b", "b/a.rs", "B/a.rs"].map(PathBuf::from);
        let unique = sorted_unique_paths(&paths);
        assert_eq!(
            unique,
            ["B/a.rs", "a.rs", "b", "b/a.rs", "b/z.rs"].map(Path::new)
        );
        assert_eq!(unique[3].as_os_str(), "b//a.rs");
        assert!(sorted_unique_paths(&[]).is_empty());
    }
}

#[cfg(test)]
mod delete_branches_tests {
    use super::delete_branches_failure_message;

    #[test]
    fn failure_message_reports_how_many_survived_and_names_them() {
        let failed = vec!["feat/a".to_string(), "feat/b".to_string()];
        let message = delete_branches_failure_message(5, &failed, false, None);

        assert!(message.starts_with("Deleted 3 of 5 branches. Failed: feat/a, feat/b"));
        // The unforced attempt has to point at the remedy, since a group of
        // finished feature branches fails exactly this way.
        assert!(message.contains("need Force delete"));
    }

    /// Force already failed, so repeating the Force hint would send the user
    /// round the same loop.
    #[test]
    fn failure_message_omits_the_force_hint_when_force_was_already_used() {
        let failed = vec!["feat/a".to_string()];
        let message = delete_branches_failure_message(2, &failed, true, None);

        assert!(!message.contains("Force delete"));
    }

    /// "Not fully merged" is the common cause but not the only one — a branch
    /// checked out in a linked worktree fails too, and the hint alone would
    /// point at the wrong remedy.
    #[test]
    fn failure_message_carries_gits_own_first_error() {
        let failed = vec!["feat/a".to_string()];
        let message = delete_branches_failure_message(
            1,
            &failed,
            true,
            Some("branch is checked out at /tmp/wt"),
        );

        assert!(message.contains("branch is checked out at /tmp/wt"));
    }

    /// Elided through `name_summary`, so the toast stops where the confirm
    /// dialog's own list stopped rather than at a second, private cap.
    #[test]
    fn failure_message_truncates_a_long_failure_list() {
        let failed: Vec<String> = (0..12).map(|ix| format!("feat/{ix}")).collect();
        let message = delete_branches_failure_message(12, &failed, true, None);

        assert!(message.contains("feat/7"), "the first eight are named");
        assert!(!message.contains("feat/8"), "the rest are summarised");
        assert!(message.contains("…and 4 more"), "got {message}");
    }

    /// Every other count message in this flow pluralises; a one-branch group
    /// that fails must not report "Deleted 0 of 1 branches".
    #[test]
    fn failure_message_is_singular_for_a_single_branch() {
        let failed = vec!["feat/a".to_string()];
        let message = delete_branches_failure_message(1, &failed, true, None);

        assert!(
            message.starts_with("Deleted 0 of 1 branch. Failed: feat/a"),
            "got {message}"
        );
    }

    /// A blank error string must not leave a dangling ". ." in the message.
    #[test]
    fn failure_message_ignores_a_blank_error() {
        let failed = vec!["feat/a".to_string()];
        let message = delete_branches_failure_message(1, &failed, true, Some("   "));

        assert!(!message.contains(". ."));
        assert!(message.ends_with("feat/a"));
    }
}
