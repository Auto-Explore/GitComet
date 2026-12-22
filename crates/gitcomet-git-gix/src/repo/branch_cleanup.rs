//! The branches **Clean up branches** offers, and deleting one as it was shown.

use super::GixRepo;
use super::git_ops::{count_unpushed, remote_branch_tips};
use super::porcelain::HeldBranch;
use super::{object_id_from_commit_id, with_object_cache};
use crate::util::run_git_capture_bytes_cancellable;
use gitcomet_core::branch_cleanup::{
    CleanupBlocker, CleanupBranch, CleanupReason, CleanupRequest, CleanupWorktree, LostCommits,
};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CancellationToken, Result};
use rustc_hash::{FxHashMap, FxHashSet};

impl GixRepo {
    pub(super) fn cleanup_candidates_impl(
        &self,
        request: &CleanupRequest,
        cancellation: &CancellationToken,
    ) -> Result<Vec<CleanupBranch>> {
        let repo = self.reopen_repo()?;
        let branches = self.list_branches_impl()?;
        let mut merged_into: FxHashMap<String, &str> = FxHashMap::default();
        for kept in &request.kept {
            for name in self.branches_merged_into(kept, cancellation)? {
                merged_into.entry(name).or_insert(kept);
            }
        }
        let remote_deleted = self.branches_with_deleted_upstream()?;
        cancellation.check_cancelled()?;
        let held = self.held_branches(&repo)?;

        let mut rows = Vec::new();
        let mut remaining = Vec::new();
        for branch in branches {
            let tip =
                object_id_from_commit_id(&branch.target, repo.object_hash()).ok_or_else(|| {
                    Error::new(ErrorKind::Backend("Unexpected branch commit id".into()))
                })?;
            let inactive = branch
                .committed_at
                .is_some_and(|time| time < request.inactive_before);
            let reason = if request.kept.contains(&branch.name)
                || matches!(held.get(&branch.name), Some(HeldBranch::Here))
            {
                None
            } else if remote_deleted.contains(&branch.name) {
                Some(CleanupReason::RemoteDeleted)
            } else if let Some(kept) = merged_into.get(&branch.name) {
                Some(CleanupReason::MergedInto((*kept).to_owned()))
            } else {
                inactive.then_some(CleanupReason::Inactive)
            };
            match reason {
                Some(reason) => rows.push((branch, tip, reason)),
                None => remaining.push(tip),
            }
        }

        let tips: Vec<gix::ObjectId> = rows.iter().map(|(_, tip, _)| *tip).collect();
        let lost = self.count_lost_commits(&repo, &tips, remaining, cancellation)?;
        Ok(rows
            .into_iter()
            .map(|(branch, tip, reason)| CleanupBranch {
                worktree: held.get(&branch.name).and_then(worktree_of),
                lost_commits: lost
                    .as_ref()
                    .and_then(|counts| counts.get(&tip))
                    .map_or(LostCommits::Unknown, |count| LostCommits::Counted(*count)),
                tip: branch.target,
                name: branch.name,
                committed_at: branch.committed_at,
                reason,
            })
            .collect())
    }

    /// The local branches that the local branch `kept` contains.
    fn branches_merged_into(
        &self,
        kept: &str,
        cancellation: &CancellationToken,
    ) -> Result<Vec<String>> {
        let mut cmd = self.git_workdir_cmd();
        cmd.arg("for-each-ref")
            .arg("--format=%(refname)")
            .arg(format!("--merged=refs/heads/{kept}"))
            .arg("refs/heads");
        let output = run_git_capture_bytes_cancellable(cmd, "git for-each-ref", cancellation)?;
        Ok(String::from_utf8_lossy(&output)
            .lines()
            .filter_map(|name| Some(name.strip_prefix("refs/heads/")?.to_owned()))
            .collect())
    }

    /// For each of `tips`, its commits that no ref the clean-up leaves alone
    /// has: `remaining` local branches, remote branches, tags and detached
    /// worktrees. `None` when there are too many to count.
    fn count_lost_commits(
        &self,
        repo: &gix::Repository,
        tips: &[gix::ObjectId],
        remaining: Vec<gix::ObjectId>,
        cancellation: &CancellationToken,
    ) -> Result<Option<FxHashMap<gix::ObjectId, usize>>> {
        if tips.is_empty() {
            return Ok(Some(FxHashMap::default()));
        }
        let kind = repo.object_hash();
        let mut kept: FxHashSet<gix::ObjectId> = remaining.into_iter().collect();
        kept.extend(remote_branch_tips(repo)?);
        let tags = self.list_tags_cancellable_impl(cancellation)?;
        kept.extend(tags.iter().filter_map(|tag| {
            let id = object_id_from_commit_id(&tag.target, kind)?;
            // A tag can name a tree or a file, which no walk starts from.
            repo.find_commit(id).ok().map(|commit| commit.id)
        }));
        let worktrees = self.list_worktrees_cancellable_impl(cancellation)?;
        kept.extend(
            worktrees
                .iter()
                .filter(|worktree| worktree.branch.is_none())
                .filter_map(|worktree| object_id_from_commit_id(worktree.head.as_ref()?, kind)),
        );
        cancellation.check_cancelled()?;
        let kept: Vec<gix::ObjectId> = kept.into_iter().collect();
        Ok(count_unpushed(&with_object_cache(repo), tips, &kept).ok())
    }
}

fn worktree_of(held: &HeldBranch) -> Option<CleanupWorktree> {
    let (path, blocked) = match held {
        HeldBranch::Here => return None,
        HeldBranch::Linked {
            path,
            locked,
            in_operation,
            several,
        } => {
            let blocked = if *several {
                Some(CleanupBlocker::SeveralWorktrees)
            } else if !path.is_dir() {
                Some(CleanupBlocker::Missing)
            } else if *in_operation {
                Some(CleanupBlocker::Operation)
            } else {
                locked.then_some(CleanupBlocker::Locked)
            };
            (path, blocked)
        }
    };
    Some(CleanupWorktree {
        path: path.clone(),
        blocked,
    })
}
