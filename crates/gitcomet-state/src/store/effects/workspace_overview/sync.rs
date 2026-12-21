use super::StoreWorkerSender;
use crate::store::mutation_gate;
use crate::workspace_sync::{SyncCompletion, SyncEffect, SyncJob, SyncReply};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CancellationToken, GitRepository, Result};
use std::path::PathBuf;
use std::sync::Arc;

pub(super) fn run(
    effect: &SyncEffect,
    repo: &dyn GitRepository,
    common: PathBuf,
    sender: &StoreWorkerSender,
    token: &CancellationToken,
) -> SyncReply {
    let execute = || -> Result<SyncCompletion> {
        let expected = match &effect.job {
            SyncJob::Resolve => {
                if repo.common_dir().is_none() {
                    return Err(Error::new(ErrorKind::Backend(
                        "Could not verify the repository's shared Git directory.".into(),
                    )));
                }
                return Ok(SyncCompletion::Resolved(Ok(common)));
            }
            SyncJob::Preview { common_dir, .. } => common_dir,
            SyncJob::Apply { preview, .. } => &preview.common_dir,
        };
        if *expected != common {
            return Err(Error::new(ErrorKind::Backend(
                "The repository changed. Preview updates again.".into(),
            )));
        }
        let reservation = sender.auto_fetch.admission().reserve(common);
        reservation.wait(token)?;
        let result = match &effect.job {
            SyncJob::Resolve => unreachable!(),
            SyncJob::Preview { mode, .. } => {
                let preview = mutation_gate::with_exclusive_repository(repo, None, || {
                    repo.preview_branch_sync(*mode, token)
                })?;
                SyncCompletion::Previewed(Ok(Arc::new(preview)))
            }
            SyncJob::Apply { preview, index } => {
                let plan = &preview.branches[*index];
                let filesystem = (!plan.worktrees.is_empty()).then_some(sender.filesystem);
                let result = mutation_gate::with_exclusive_repository(repo, filesystem, || {
                    token.check_cancelled()?;
                    repo.apply_branch_sync(&preview.common_dir, plan)
                })?;
                SyncCompletion::Applied {
                    index: *index,
                    result: Ok(result),
                }
            }
        };
        sender.refresh_other_tracking(effect.repo_id, repo);
        Ok(result)
    };
    match execute() {
        Ok(completion) => effect.reply(completion),
        Err(error) => effect.failed(error),
    }
}
