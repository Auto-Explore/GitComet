//! Workers for the shelf: list and patch reads, and the commands that run as
//! repo actions under the repository's exclusive mutation gate.

use super::super::{executor::TaskExecutor, worker_channel::StoreWorkerSender};
use super::repo_actions::schedule_shelf_action;
use super::util::{
    missing_repo_error, send_or_log, single_line_context, spawn_detached_with_repo_or_else,
};
use crate::msg::{InternalMsg, Msg};
use crate::shelf::ShelfEffect;
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::CancellationToken;

pub(super) fn schedule(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    msg_tx: StoreWorkerSender,
    effect: ShelfEffect,
) {
    let action = effect.action();
    match effect {
        ShelfEffect::Load { repo_id, request } => {
            let loaded = move |result| {
                Msg::Internal(InternalMsg::ShelfLoaded {
                    repo_id,
                    request,
                    result,
                })
            };
            spawn_detached_with_repo_or_else(
                executor,
                "load-shelf",
                repos,
                repo_id,
                msg_tx,
                move |repo, msg_tx| {
                    send_or_log(&msg_tx, loaded(repo.shelf_list(&CancellationToken::new())));
                },
                move |msg_tx| send_or_log(&msg_tx, loaded(Err(missing_repo_error(repo_id)))),
            );
        }
        ShelfEffect::Patch {
            repo_id,
            request,
            id,
            path,
        } => {
            let loaded = move |result| {
                Msg::Internal(InternalMsg::ShelfPatchLoaded {
                    repo_id,
                    request,
                    result,
                })
            };
            spawn_detached_with_repo_or_else(
                executor,
                "load-shelf-patch",
                repos,
                repo_id,
                msg_tx,
                move |repo, msg_tx| {
                    send_or_log(&msg_tx, loaded(repo.shelf_file_patch(&id, &path)));
                },
                move |msg_tx| send_or_log(&msg_tx, loaded(Err(missing_repo_error(repo_id)))),
            );
        }
        ShelfEffect::Shelve { repo_id, request } => schedule_shelf_action(
            executor,
            repos,
            msg_tx,
            repo_id,
            action.expect("shelve is an action"),
            single_line_context(request.name.clone()),
            move |repo, cancellation| repo.shelf_create(&request, cancellation).map(|_| ()),
        ),
        ShelfEffect::Unshelve {
            repo_id,
            id,
            paths,
            keep,
        } => schedule_shelf_action(
            executor,
            repos,
            msg_tx,
            repo_id,
            action.expect("unshelve is an action"),
            None,
            move |repo, _| {
                let outcome = repo.shelf_restore(&id, paths.as_deref(), keep)?;
                if outcome.conflicted.is_empty() {
                    return Ok(());
                }
                let files = outcome
                    .conflicted
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                Err(Error::new(ErrorKind::Backend(format!(
                    "Unshelved with conflicts in {files}. Resolve them; the entry stays on the shelf."
                ))))
            },
        ),
        ShelfEffect::Delete { repo_id, id } => schedule_shelf_action(
            executor,
            repos,
            msg_tx,
            repo_id,
            action.expect("delete is an action"),
            None,
            move |repo, _| repo.shelf_delete(&id),
        ),
    }
}
