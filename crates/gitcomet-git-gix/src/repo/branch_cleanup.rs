//! The branches **Clean up branches** offers, and deleting one as it was shown.

mod retention;
mod worktree;

use super::GixRepo;
use super::git_ops::count_unpushed;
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
        let mut repo = self.reopen_repo()?;
        repo.objects.ignore_replacements = true;
        worktree::check_registrations(&repo)?;
        let refs = crate::refs::view_cancellable(&repo, cancellation)?;
        let branches = &request.branches;
        let mut kept_names = local_upstreams(&repo)?;
        kept_names.extend(request.kept.iter().cloned());
        let mut direct = FxHashMap::default();
        for reference in refs.local_branches()? {
            let reference = reference?;
            if let Some(id) = reference.target().try_id()
                && let Ok(name) = std::str::from_utf8(reference.name().shorten())
            {
                direct.insert(name.to_owned(), id.to_owned());
            }
        }
        let mut checked = FxHashSet::default();
        let mut merged_into: FxHashMap<String, &str> = FxHashMap::default();
        for kept in &request.kept {
            let Some(&tip) = direct.get(kept) else {
                continue;
            };
            if !checked.insert(tip) {
                continue;
            }
            for name in self.branches_merged_into(tip, cancellation)? {
                merged_into.entry(name).or_insert(kept);
            }
        }
        let upstreams = self.cleanup_upstreams(&repo, branches)?;
        cancellation.check_cancelled()?;
        let held = self.held_branches(&repo)?;

        let mut rows = Vec::new();
        let mut remaining = Vec::new();
        for branch in branches {
            let tip =
                object_id_from_commit_id(&branch.target, repo.object_hash()).ok_or_else(|| {
                    Error::new(ErrorKind::Backend("Unexpected branch commit id".into()))
                })?;
            if direct.get(&branch.name) != Some(&tip) {
                continue;
            }
            let inactive = branch
                .committed_at
                .is_some_and(|time| time < request.inactive_before);
            let reason = if kept_names.contains(&branch.name)
                || matches!(held.get(&branch.name), Some(HeldBranch::Here))
            {
                None
            } else if let Some(reason) = upstreams.get(&branch.name) {
                Some(reason.clone())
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
        rows.into_iter()
            .map(|(branch, tip, reason)| {
                cancellation.check_cancelled()?;
                let mut lost_commits = lost
                    .as_ref()
                    .and_then(|counts| counts.get(&tip))
                    .map_or(LostCommits::Unknown, |count| LostCommits::Counted(*count));
                if lost_commits.is_none()
                    && !retention::reflog_retained(
                        &repo,
                        &refs,
                        &format!("refs/heads/{}", branch.name),
                        tip,
                    )
                    .unwrap_or(false)
                {
                    lost_commits = LostCommits::UnverifiedReflog;
                }
                Ok(CleanupBranch {
                    worktree: held.get(&branch.name).and_then(worktree_of),
                    lost_commits,
                    tip: branch.target.clone(),
                    name: branch.name.clone(),
                    committed_at: branch.committed_at,
                    reason,
                })
            })
            .collect()
    }

    fn branches_merged_into(
        &self,
        kept: gix::ObjectId,
        cancellation: &CancellationToken,
    ) -> Result<Vec<String>> {
        let mut cmd = self.cleanup_refs_command();
        cmd.arg("for-each-ref")
            .arg("--format=%(refname)")
            .arg(format!("--merged={kept}"))
            .arg("refs/heads");
        let output = run_git_capture_bytes_cancellable(cmd, "git for-each-ref", cancellation)?;
        Ok(std::str::from_utf8(&output)
            .map_err(crate::refs::failure)?
            .lines()
            .filter_map(|name| Some(name.strip_prefix("refs/heads/")?.to_owned()))
            .collect())
    }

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
        let mut kept: FxHashSet<gix::ObjectId> = remaining.into_iter().collect();
        let refs = crate::refs::view(repo)?;
        for tag in refs.tags()? {
            cancellation.check_cancelled()?;
            let mut tag = tag?;
            if tag.target().try_id().is_some()
                && let Ok(commit) = tag.peel_to_commit()
            {
                kept.insert(commit.id);
            }
        }
        cancellation.check_cancelled()?;
        let kept: Vec<gix::ObjectId> = kept.into_iter().collect();
        Ok(count_unpushed(&with_object_cache(repo), tips, &kept).ok())
    }
}

fn local_upstreams(repo: &gix::Repository) -> Result<FxHashSet<String>> {
    let config = repo.config_snapshot();
    let file = config.plumbing();
    let mut names = FxHashSet::default();
    for section in file.sections_by_name("branch").into_iter().flatten() {
        let Some(branch) = section.header().subsection_name() else {
            continue;
        };
        if !file
            .raw_value_by("branch", Some(branch), "remote")
            .is_ok_and(|remote| remote.as_slice() == b".")
        {
            continue;
        }
        for value in section.values("merge") {
            if let Some(name) = value.strip_prefix(b"refs/heads/") {
                names.insert(
                    std::str::from_utf8(name)
                        .map_err(crate::refs::failure)?
                        .to_owned(),
                );
            }
        }
    }
    Ok(names)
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
