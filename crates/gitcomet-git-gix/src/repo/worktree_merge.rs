use super::{GixRepo, object_id_from_commit_id, oid_to_arc_str};
use gitcomet_core::domain::{CommitId, Worktree};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CancellationToken, Result};
use gitcomet_core::worktree_merge::{
    HeadRelation, MergeBase, WorktreeMergeState, worktree_merge_state,
};

impl GixRepo {
    pub(super) fn worktree_merge_states_impl(
        &self,
        worktrees: &[Worktree],
        base: &MergeBase,
        cancellation: &CancellationToken,
    ) -> Result<Vec<WorktreeMergeState>> {
        let repo = self.repo();
        let mut states = Vec::with_capacity(worktrees.len());
        for worktree in worktrees {
            states.push(worktree_merge_state(worktree, base, |head| {
                self.head_relation(&repo, head, &base.commit, cancellation)
                    .ok()
            }));
            cancellation.check_cancelled()?;
        }
        Ok(states)
    }

    /// Finds the lowest commit of the base's first-parent line that holds
    /// `head`, probing ancestry at doubling then halving distances, so the
    /// cost grows with how far back the head joined the line, not with history.
    /// Every commit probed is compared with `head` first, so the lowest one
    /// reached that is not `head` is a merge commit.
    fn head_relation(
        &self,
        repo: &gix::Repository,
        head: &CommitId,
        base: &CommitId,
        cancellation: &CancellationToken,
    ) -> Result<HeadRelation> {
        if head == base {
            return Ok(HeadRelation::OnBaseLine);
        }
        if !self.commit_is_ancestor(head, base)? {
            return Ok(HeadRelation::Diverged);
        }
        let mut line = FirstParentLine::new(repo, base)?;
        let mut holding = 0;
        let mut step = 1;
        let mut missing = loop {
            cancellation.check_cancelled()?;
            let probe = holding + step;
            match line.at(probe)? {
                None => break probe,
                Some(commit) if commit == *head => return Ok(HeadRelation::OnBaseLine),
                Some(commit) if self.commit_is_ancestor(head, &commit)? => {
                    holding = probe;
                    step *= 2;
                }
                Some(_) => break probe,
            }
        };
        while missing - holding > 1 {
            cancellation.check_cancelled()?;
            let mid = holding + (missing - holding) / 2;
            match line.at(mid)? {
                Some(commit) if commit == *head => return Ok(HeadRelation::OnBaseLine),
                Some(commit) if self.commit_is_ancestor(head, &commit)? => holding = mid,
                _ => missing = mid,
            }
        }
        Ok(HeadRelation::MergedIn)
    }
}

/// A commit's first parents, read only as far as asked.
struct FirstParentLine<'repo> {
    repo: &'repo gix::Repository,
    commits: Vec<gix::ObjectId>,
    ended: bool,
}

impl<'repo> FirstParentLine<'repo> {
    fn new(repo: &'repo gix::Repository, tip: &CommitId) -> Result<Self> {
        let tip = object_id_from_commit_id(tip, repo.object_hash()).ok_or_else(|| {
            Error::new(ErrorKind::Backend(format!("not a full commit id: {tip}")))
        })?;
        Ok(Self {
            repo,
            commits: vec![tip],
            ended: false,
        })
    }

    fn at(&mut self, ix: usize) -> Result<Option<CommitId>> {
        while self.commits.len() <= ix && !self.ended {
            let last = *self.commits.last().expect("the line starts at its tip");
            let parent = self
                .repo
                .find_commit(last)
                .map_err(|e| Error::new(ErrorKind::Backend(format!("gix commit {last}: {e}"))))?
                .parent_ids()
                .next()
                .map(|parent| parent.detach());
            match parent {
                Some(parent) => self.commits.push(parent),
                None => self.ended = true,
            }
        }
        Ok(self
            .commits
            .get(ix)
            .map(|commit| CommitId(oid_to_arc_str(commit))))
    }
}

#[cfg(test)]
mod tests;
