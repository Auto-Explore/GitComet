use super::super::history_transaction::RefTransaction;
use super::super::remotes::{UpstreamBranch, write_branch_upstream_config};
use super::super::{GixRepo, oid_to_arc_str};
use super::checkout::Checkouts;
use super::journal::{Journal, Storage};
use super::{blocked, configured, fetch};
use gitcomet_core::domain::Upstream;
use gitcomet_core::services::{CancellationToken, RefUpdate, Result};
use gitcomet_core::workspace_sync::{
    BranchSyncPlan, BranchSyncResult, BranchSyncStatus, BranchTarget,
};
use std::path::Path;

struct Update<'a> {
    plan: &'a BranchSyncPlan,
    target: &'a BranchTarget,
    source: &'a Upstream,
}

impl<'a> Update<'a> {
    fn from_plan(plan: &'a BranchSyncPlan) -> Result<Self> {
        let (BranchSyncStatus::Ready(target), Some(source)) = (&plan.status, &plan.upstream) else {
            return Err(blocked("This branch is not eligible for fast-forward."));
        };
        Ok(Self {
            plan,
            target,
            source,
        })
    }

    fn verify_source(&self, handle: &GixRepo, repo: &gix::Repository) -> Result<()> {
        super::require_original_history(repo)?;
        let sources = fetch::Sources::read(repo)?;
        if sources.stamp != self.target.remote_stamp
            || !sources.eligible.contains(&self.source.remote)
            || fetch::tracking_ref(repo, self.source)? != self.target.tracking_ref
        {
            return Err(blocked("Remote settings changed. Preview updates again."));
        }
        let current = configured(repo, &self.plan.name)?;
        if self.target.set_upstream {
            if current.is_some()
                || self.source.branch != self.plan.name
                || sources.alternatives(repo, self.source)? != self.target.alternative_refs
            {
                return Err(blocked("The suggested upstream no longer applies."));
            }
        } else if current.as_ref() != Some(self.source) {
            return Err(blocked("The upstream settings changed. Preview again."));
        }
        super::checkout::require_matching_source(
            handle,
            &self.plan.name,
            &self.plan.worktrees,
            current.as_ref(),
            sources.stamp,
        )?;
        fetch::confirm_tip(
            repo,
            self.source,
            &self.target.tracking_ref,
            &self.target.commit,
            &CancellationToken::new(),
        )
    }

    fn prepare(&self, handle: &GixRepo) -> Result<RefTransaction> {
        let repo = handle.reopen_repo()?;
        self.verify_source(handle, &repo)?;
        let local = format!("refs/heads/{}", self.plan.name);
        let id = fetch::direct_tip(&repo, &local)?;
        if oid_to_arc_str(&id).as_ref() != self.plan.local.as_ref()
            || self.plan.local == self.target.commit
            || !handle.sync_is_fast_forward(&self.plan.local, &self.target.commit)?
        {
            return Err(blocked(
                "The local branch moved or cannot fast-forward. Preview updates again.",
            ));
        }
        let transaction = RefTransaction::fast_forward(
            handle.git_workdir_cmd(),
            RefUpdate {
                reference: local,
                expected: Some(self.plan.local.clone()),
                new: self.target.commit.clone(),
            },
            &self.target.tracking_ref,
            &self.target.alternative_refs,
        )?;
        self.verify_source(handle, &handle.reopen_repo()?)?;
        self.verify_checkouts(handle)?;
        Ok(transaction)
    }

    fn verify_checkouts(&self, handle: &GixRepo) -> Result<()> {
        let trees = Checkouts::read(handle, &CancellationToken::new())?;
        trees.require_available(handle, &self.plan.name)?;
        if trees.paths(&self.plan.name) != self.plan.worktrees {
            return Err(blocked(
                "The checked-out worktrees changed. Preview updates again.",
            ));
        }
        Ok(())
    }

    fn apply(&self, handle: &GixRepo, storage: &Storage) -> Result<BranchSyncResult> {
        storage.require_clear()?;
        let transaction = self.prepare(handle)?;
        if self.plan.worktrees.is_empty() {
            transaction.commit()?;
        } else {
            let journal = Journal::prepare(handle, self.plan, &self.target.commit)?;
            storage.record(&journal)?;
            let write = || {
                journal.write_files(handle, &self.plan.local, &self.target.commit)?;
                self.verify_checkouts(handle)?;
                self.verify_source(handle, &handle.reopen_repo()?)?;
                transaction.commit()?;
                storage.clear()
            };
            if let Err(error) = write() {
                return Ok(BranchSyncResult::RecoveryRequired(format!(
                    "Check the worktree and preview again to recover. {error}"
                )));
            }
        }
        if self.target.set_upstream
            && let Err(error) = self.configure_upstream(handle)
        {
            return Ok(BranchSyncResult::UpstreamFailed(error.to_string()));
        }
        Ok(BranchSyncResult::Updated)
    }

    fn configure_upstream(&self, handle: &GixRepo) -> Result<()> {
        let repo = handle.reopen_repo()?;
        self.verify_source(handle, &repo)?;
        let local = format!("refs/heads/{}", self.plan.name);
        let tip = fetch::direct_tip(&repo, &local)?;
        if oid_to_arc_str(&tip).as_ref() != self.target.commit.as_ref() {
            return Err(blocked("The branch changed before tracking could be set."));
        }
        write_branch_upstream_config(
            &repo,
            &self.plan.name,
            self.source,
            UpstreamBranch::Suggested,
        )
    }
}

impl GixRepo {
    pub(in super::super) fn apply_branch_sync_impl(
        &self,
        common_dir: &Path,
        plan: &BranchSyncPlan,
    ) -> Result<BranchSyncResult> {
        super::require_repository_environment()?;
        if super::common_dir(&self.reopen_repo()?)? != common_dir {
            return Ok(BranchSyncResult::Skipped(
                "The repository changed. Preview updates again.".into(),
            ));
        }
        let storage = Storage::open(common_dir)?;
        if let BranchSyncStatus::ManualRecovery { record, .. } = &plan.status {
            return Ok(match storage.acknowledge(self, record) {
                Ok(()) => BranchSyncResult::Acknowledged,
                Err(error) => BranchSyncResult::RecoveryRequired(error.to_string()),
            });
        }
        if matches!(plan.status, BranchSyncStatus::Recover { .. }) {
            return Ok(match storage.recover(self, plan) {
                Ok(()) => BranchSyncResult::Recovered,
                Err(error) => BranchSyncResult::RecoveryRequired(error.to_string()),
            });
        }
        let update = Update::from_plan(plan)?;
        Ok(update
            .apply(self, &storage)
            .unwrap_or_else(|error| BranchSyncResult::Skipped(error.to_string())))
    }
}
