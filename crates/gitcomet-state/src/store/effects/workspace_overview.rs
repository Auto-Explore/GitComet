//! Overview reads and batch fetches for tabs without a live repository. Each
//! opens a throwaway handle, as the tab indicators do, so a parked tab is
//! never woken.

use crate::msg::{InternalMsg, Msg};
use crate::store::{executor::TaskExecutor, worker_channel::StoreWorkerSender};
use crate::workspace_overview::{
    OverviewReadout, WorkspaceOverviewEffect, WorkspaceOverviewReply, distinct_paths,
};
use gitcomet_core::error::Error;
use gitcomet_core::services::{CancellationToken, GitBackend, GitRepository};
use std::sync::Arc;

use super::util::send_or_log;

mod sync;

pub(super) fn schedule(
    executor: &TaskExecutor,
    backend: &Arc<dyn GitBackend>,
    msg_tx: StoreWorkerSender,
    effect: WorkspaceOverviewEffect,
) {
    let backend = Arc::clone(backend);
    executor.spawn(move || {
        let cancellation = match &effect {
            WorkspaceOverviewEffect::Sync(effect) => effect.cancellation.clone(),
            _ => CancellationToken::new(),
        };
        let workdir = match &effect {
            WorkspaceOverviewEffect::Sync(effect) => effect.workdir.clone(),
            WorkspaceOverviewEffect::Read { workdir, .. }
            | WorkspaceOverviewEffect::Fetch { workdir, .. } => workdir.clone(),
        };
        let repo = match backend.open_cancellable(&workdir, &cancellation) {
            Ok(repo) => repo,
            Err(error) => {
                send_or_log(&msg_tx, effect.failed(error));
                return;
            }
        };
        let common_dir = super::super::auto_fetch::repository_key(repo.as_ref());
        let reply = match effect {
            WorkspaceOverviewEffect::Sync(job) => WorkspaceOverviewReply::Sync(sync::run(
                &job,
                repo.as_ref(),
                common_dir.clone(),
                &msg_tx,
                &cancellation,
            )),
            WorkspaceOverviewEffect::Read {
                repo_id, request, ..
            } => WorkspaceOverviewReply::Read {
                repo_id,
                request,
                result: read(repo.as_ref(), &cancellation, common_dir.clone()),
            },
            WorkspaceOverviewEffect::Fetch {
                repo_id,
                prune,
                generation,
                ..
            } => {
                // Like a foreground fetch: the automatic fetch of the same
                // repository steps aside while this one runs.
                let reservation = msg_tx.auto_fetch.admission().reserve(common_dir.clone());
                let result = reservation
                    .wait(&cancellation)
                    .and_then(|()| repo.fetch_all_background(prune, &cancellation));
                drop(reservation);
                repo.release_object_store();
                msg_tx.auto_fetch.manual_fetch_finished(
                    &repo.spec().workdir,
                    std::time::SystemTime::now(),
                    &result,
                );
                WorkspaceOverviewReply::Fetched {
                    repo_id,
                    generation,
                    result,
                }
            }
        };
        repo.release_object_store();
        backend.release_object_stores(&common_dir);
        send_or_log(
            &msg_tx,
            Msg::Internal(InternalMsg::WorkspaceOverview(reply)),
        );
    });
}

fn read(
    repo: &dyn GitRepository,
    cancellation: &CancellationToken,
    common_dir: std::path::PathBuf,
) -> Result<OverviewReadout, Error> {
    let tracking = repo.head_tracking(cancellation)?;
    let bare = repo.repository_mode()? == gitcomet_core::domain::RepositoryMode::Bare;
    let unborn = !matches!(tracking, gitcomet_core::domain::HeadTracking::Detached)
        && repo.head_commit_id()?.is_none();
    let dirty_files = if bare {
        0
    } else {
        let status = repo.status(cancellation)?;
        distinct_paths(&status.staged, &status.unstaged)
    };
    Ok(OverviewReadout {
        tracking,
        unborn,
        bare,
        dirty_files,
        common_dir,
    })
}
