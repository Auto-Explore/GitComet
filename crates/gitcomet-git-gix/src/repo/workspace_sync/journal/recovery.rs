use super::super::{
    checkout::{self, Checkouts},
    fetch,
};
use super::{
    BranchSyncPlan, CancellationToken, CommitId, GixRepo, Journal, Result, Storage, blocked,
    digest, index_id,
};
use crate::repo::{history_transaction::RefTransaction, object_id_from_commit_id, oid_to_arc_str};
use gitcomet_core::workspace_sync::{BranchSyncStatus, RepositorySyncPreview, SyncIssue};

impl Storage {
    fn load(&self, handle: &GixRepo) -> Result<(Journal, String)> {
        let bytes = std::fs::read(&self.path)?;
        let journal: Journal = serde_json::from_slice(&bytes).map_err(|error| {
            blocked(format!(
                "Cannot read recovery record at {}. {error}",
                self.path.display()
            ))
        })?;
        if journal.version != 1
            || journal.common != handle.common_dir_impl()
            || journal.files.is_empty()
        {
            return Err(blocked(
                "The recovery record does not match this repository.",
            ));
        }
        Ok((journal, digest(&bytes)?))
    }

    pub(in super::super) fn preview_recovery(
        &self,
        handle: &GixRepo,
        cancellation: &CancellationToken,
    ) -> Result<Option<RepositorySyncPreview>> {
        if !self.path.try_exists()? {
            return Ok(None);
        }
        let (journal, record) = self.load(handle)?;
        let checked = journal
            .current_plan(handle, record.clone(), cancellation)
            .and_then(|plan| journal.check(handle, &plan, cancellation).map(|_| plan));
        let plan = match checked {
            Ok(plan) => plan,
            Err(error) => {
                cancellation.check_cancelled()?;
                let worktrees = handle
                    .list_worktrees_cancellable_impl(cancellation)?
                    .into_iter()
                    .filter(|tree| {
                        !tree.bare && journal.files.iter().any(|file| file.path == tree.path)
                    })
                    .map(|tree| tree.path)
                    .collect();
                BranchSyncPlan {
                    name: journal.branch,
                    local: CommitId(journal.old.into()),
                    worktrees,
                    upstream: None,
                    status: BranchSyncStatus::ManualRecovery {
                        record,
                        reason: error.to_string(),
                    },
                }
            }
        };
        let reason = if matches!(plan.status, BranchSyncStatus::ManualRecovery { .. }) {
            "Recovery paused. Only clear the record after you have finished the repair manually."
        } else {
            "An update was interrupted. Recover the worktree at its current branch tip, then preview again."
        };
        Ok(Some(RepositorySyncPreview {
            common_dir: journal.common,
            fetch: None,
            branches: vec![plan],
            issues: vec![SyncIssue {
                worktree: None,
                reason: reason.into(),
            }],
        }))
    }

    pub(in super::super) fn acknowledge(&self, handle: &GixRepo, record: &str) -> Result<()> {
        if self.load(handle)?.1 != record {
            return Err(blocked("The recovery record changed. Inspect it again."));
        }
        self.clear()
    }

    pub(in super::super) fn recover(&self, handle: &GixRepo, plan: &BranchSyncPlan) -> Result<()> {
        let token = CancellationToken::new();
        let (journal, record) = self.load(handle)?;
        let transaction =
            RefTransaction::verify_branch(handle.git_workdir_cmd(), &plan.name, &plan.local)?;
        if journal.current_plan(handle, record, &token)? != *plan {
            return Err(blocked(
                "The recovery record or checkout changed. Preview again.",
            ));
        }
        let actions = journal.check(handle, plan, &token)?;
        for (file, action) in journal.files.iter().zip(actions) {
            if let Some((from, before, after)) = action {
                file.require_index(before)?;
                checkout::check_overlap(&file.path, &from, &plan.local, &token)?;
                checkout::require_checkout(handle, &file.path, &plan.name)?;
                checkout::read_tree(&file.path, &from, &plan.local, false, &token)?;
                file.require_index(after)?;
                checkout::check_overlap(&file.path, &plan.local, &from, &token)?;
            }
        }
        transaction.commit()?;
        self.clear()
    }
}

type Restore<'a> = (CommitId, &'a str, &'a str);

impl Journal {
    fn current_plan(
        &self,
        handle: &GixRepo,
        record: String,
        token: &CancellationToken,
    ) -> Result<BranchSyncPlan> {
        let repo = handle.reopen_repo()?;
        let reference = format!("refs/heads/{}", self.branch);
        let id = fetch::direct_tip(&repo, &reference)?;
        let local = CommitId(oid_to_arc_str(&id));
        let trees = Checkouts::read(handle, token)?;
        trees.require_available(handle, &self.branch)?;
        let worktrees = trees.paths(&self.branch).to_vec();
        if !worktrees
            .iter()
            .eq(self.files.iter().map(|file| &file.path))
        {
            return Err(blocked(
                "Worktrees changed since the interrupted update. Inspect them manually.",
            ));
        }
        let status = BranchSyncStatus::Recover {
            record,
            branch_advanced: local.as_ref() == self.new,
        };
        Ok(BranchSyncPlan {
            name: self.branch.clone(),
            local,
            worktrees,
            upstream: None,
            status,
        })
    }

    fn check(
        &self,
        handle: &GixRepo,
        plan: &BranchSyncPlan,
        token: &CancellationToken,
    ) -> Result<Vec<Option<Restore<'_>>>> {
        let old = CommitId(self.old.as_str().into());
        let new = CommitId(self.new.as_str().into());
        let kind = handle.repo().object_hash();
        super::super::require_original_history(&handle.reopen_repo()?)?;
        if object_id_from_commit_id(&old, kind).is_none()
            || object_id_from_commit_id(&new, kind).is_none()
            || old == new
            || (plan.local != old && plan.local != new)
            || !handle.sync_is_fast_forward(&old, &new)?
        {
            return Err(blocked(
                "The branch no longer matches the recorded fast-forward.",
            ));
        }
        let mut actions = Vec::new();
        for file in &self.files {
            token.check_cancelled()?;
            let index = index_id(&file.path, None)?;
            let (current, other, before, after) = if index == file.before {
                (&old, &new, &file.before, &file.after)
            } else if index == file.after {
                (&new, &old, &file.after, &file.before)
            } else {
                return Err(blocked(
                    "The index contains other edits. Inspect the worktree first.",
                ));
            };
            if *current == plan.local || file.before == file.after {
                checkout::check_overlap(&file.path, current, other, token)?;
                actions.push(None);
            } else {
                checkout::check_files(&file.path, current, other, token)?;
                actions.push(Some((current.clone(), before.as_str(), after.as_str())));
            }
        }
        Ok(actions)
    }
}
