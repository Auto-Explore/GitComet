//! Workers for linked worktrees against the main worktree: the counts and the
//! update preview, and the commands, which run as repo actions.

use super::super::{executor::TaskExecutor, worker_channel::StoreWorkerSender};
use super::repo_actions::schedule_worktree_action;
use super::util::{missing_repo_error, send_or_log, spawn_detached_with_repo_or_else};
use crate::msg::{InternalMsg, Msg};
use crate::store::repository_runtime::RepositoryRuntimes;
use crate::worktree_ops::{MainDivergence, MainDivergenceKey, WorktreeOpsEffect, WorktreeOpsReply};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CancellationToken, GitRepository};

/// Counts each linked worktree against the main head. A worktree whose
/// count cannot be read is left out rather than failing the others.
fn main_divergence(
    repo: &dyn GitRepository,
    key: MainDivergenceKey,
) -> Result<MainDivergence, Error> {
    let cancellation = CancellationToken::new();
    let mut counts = Vec::with_capacity(key.linked.len());
    for (path, head) in &key.linked {
        match repo.ref_divergence(head, &key.main_head, &cancellation) {
            Ok(divergence) => counts.push((path.clone(), divergence)),
            Err(error) if matches!(error.kind(), ErrorKind::Unsupported(_)) => return Err(error),
            Err(_) => {}
        }
    }
    Ok(MainDivergence { key, counts })
}

pub(super) fn schedule(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    effect: WorktreeOpsEffect,
) {
    let action = effect.action();
    match effect {
        WorktreeOpsEffect::LoadMainDivergence {
            repo_id,
            request,
            key,
        } => {
            let loaded = move |result| {
                Msg::Internal(InternalMsg::WorktreeOps {
                    repo_id,
                    reply: WorktreeOpsReply::MainDivergence { request, result },
                })
            };
            spawn_detached_with_repo_or_else(
                executor,
                "load-worktree-main-divergence",
                repos,
                repo_id,
                msg_tx,
                move |repo, msg_tx| {
                    send_or_log(&msg_tx, loaded(main_divergence(repo.as_ref(), key)))
                },
                move |msg_tx| send_or_log(&msg_tx, loaded(Err(missing_repo_error(repo_id)))),
            );
        }
        WorktreeOpsEffect::Preview {
            repo_id,
            request,
            path,
        } => {
            let loaded = move |result| {
                Msg::Internal(InternalMsg::WorktreeOps {
                    repo_id,
                    reply: WorktreeOpsReply::Preview { request, result },
                })
            };
            spawn_detached_with_repo_or_else(
                executor,
                "load-worktree-update-preview",
                repos,
                repo_id,
                msg_tx,
                move |repo, msg_tx| {
                    let result = repo.preview_worktree_update(&path, &CancellationToken::new());
                    send_or_log(&msg_tx, loaded(result));
                },
                move |msg_tx| send_or_log(&msg_tx, loaded(Err(missing_repo_error(repo_id)))),
            );
        }
        WorktreeOpsEffect::Lock {
            repo_id,
            path,
            reason,
        } => schedule_worktree_action(
            executor,
            repos,
            msg_tx,
            repo_id,
            action.expect("lock is an action"),
            Some(path.display().to_string()),
            move |repo, _| {
                repo.lock_worktree_with_output(&path, reason.as_deref())
                    .map(|_| ())
            },
        ),
        WorktreeOpsEffect::Unlock { repo_id, path } => schedule_worktree_action(
            executor,
            repos,
            msg_tx,
            repo_id,
            action.expect("unlock is an action"),
            Some(path.display().to_string()),
            move |repo, _| repo.unlock_worktree_with_output(&path).map(|_| ()),
        ),
        WorktreeOpsEffect::Update { repo_id, update } => {
            let outcome_tx = msg_tx.clone();
            schedule_worktree_action(
                executor,
                repos,
                msg_tx,
                repo_id,
                action.expect("update is an action"),
                Some(update.path.display().to_string()),
                move |repo, cancellation| {
                    let outcome = repo.update_worktree(&update, cancellation)?;
                    send_or_log(
                        &outcome_tx,
                        Msg::Internal(InternalMsg::WorktreeOps {
                            repo_id,
                            reply: WorktreeOpsReply::Updated {
                                path: update.path.clone(),
                                outcome,
                            },
                        }),
                    );
                    if outcome.needs_attention() {
                        Err(Error::new(ErrorKind::Backend(outcome.summary().to_owned())))
                    } else {
                        Ok(())
                    }
                },
            );
        }
    }
}
