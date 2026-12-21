use super::super::history_transaction::RefTransaction;
use super::super::remotes::{UpstreamBranch, write_branch_upstream_config};
use super::super::{GixRepo, oid_to_arc_str};
use super::checkout::Checkouts;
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
        let sources = fetch::Sources::read(handle, repo)?;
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
            return Err(blocked("The branch now tracks a different upstream."));
        }
        fetch::confirm_tip(
            repo,
            self.source,
            &self.target.tracking_ref,
            &self.target.commit,
            &CancellationToken::new(),
        )
    }

    fn prepare(&self, handle: &GixRepo, common_dir: &Path) -> Result<RefTransaction> {
        let repo = handle.reopen_repo()?;
        if super::common_dir(&repo)? != common_dir {
            return Err(blocked("The repository changed. Preview updates again."));
        }
        self.verify_source(handle, &repo)?;
        let local = format!("refs/heads/{}", self.plan.name);
        let id = fetch::direct_tip(&repo, &local)?;
        if oid_to_arc_str(&id).as_ref() != self.plan.local.as_ref()
            || self.plan.local == self.target.commit
            || !handle.commit_is_ancestor_impl(&self.plan.local, &self.target.commit)?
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
        let trees = Checkouts::read(handle, &CancellationToken::new())?;
        trees.require_available(&self.plan.name)?;
        if trees.paths(&self.plan.name) != self.plan.worktrees {
            return Err(blocked(
                "The checked-out worktrees changed. Preview updates again.",
            ));
        }
        if !self.plan.worktrees.is_empty() {
            return Err(blocked(
                "A checked-out branch requires a guarded file update.",
            ));
        }
        Ok(transaction)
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
        let update = Update::from_plan(plan)?;
        let transaction = match update.prepare(self, common_dir) {
            Ok(transaction) => transaction,
            Err(error) => return Ok(BranchSyncResult::Skipped(error.to_string())),
        };
        transaction.commit()?;
        if update.target.set_upstream
            && let Err(error) = update.configure_upstream(self)
        {
            return Ok(BranchSyncResult::UpstreamFailed(error.to_string()));
        }
        Ok(BranchSyncResult::Updated)
    }
}
