//! Bringing the main worktree's commits into a linked worktree.
//!
//! The base is the branch the main worktree has checked out. A preview reads
//! where the linked worktree stands against it; the update carries the heads
//! that preview saw, so a worktree or base that moved meanwhile is refused.

use crate::domain::CommitId;
use std::path::PathBuf;

/// Refused when either head moved after the preview.
pub const WORKTREE_MOVED: &str = "The worktree or the main worktree's branch changed. Reopen the update to see where they stand.";
/// Fast-forward cannot keep commits the base does not have.
pub const HAS_OWN_COMMITS: &str =
    "This worktree has commits the main worktree's branch does not. Rebase or merge instead.";
/// How many incoming commits a preview lists.
pub const INCOMING_LIMIT: usize = 50;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum WorktreeUpdateStrategy {
    FastForward,
    Rebase,
    Merge,
}

impl WorktreeUpdateStrategy {
    pub const ALL: [Self; 3] = [Self::FastForward, Self::Rebase, Self::Merge];

    pub fn label(self) -> &'static str {
        match self {
            Self::FastForward => "Fast-forward",
            Self::Rebase => "Rebase",
            Self::Merge => "Merge",
        }
    }
}

/// One incoming commit's id and subject.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IncomingCommit {
    pub id: CommitId,
    pub summary: String,
}

/// Where a linked worktree stands against the main worktree's branch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorktreeUpdatePreview {
    pub path: PathBuf,
    pub head: CommitId,
    /// `None` for a detached worktree.
    pub branch: Option<String>,
    pub base: CommitId,
    pub base_branch: String,
    /// Commits the worktree has that the base does not.
    pub ahead: usize,
    /// Commits the base has that the worktree does not.
    pub behind: usize,
    /// The newest of the `behind` commits, at most [`INCOMING_LIMIT`].
    pub incoming: Vec<IncomingCommit>,
    /// Files with uncommitted changes, untracked included.
    pub dirty_files: usize,
    pub has_upstream: bool,
    /// Why the update cannot run at all, such as an operation in progress.
    pub blocker: Option<String>,
}

impl WorktreeUpdatePreview {
    /// Fast-forward when nothing would be lost, rebase for a private branch,
    /// merge for a published one.
    pub fn recommended(&self) -> WorktreeUpdateStrategy {
        if self.ahead == 0 {
            WorktreeUpdateStrategy::FastForward
        } else if self.has_upstream {
            WorktreeUpdateStrategy::Merge
        } else {
            WorktreeUpdateStrategy::Rebase
        }
    }

    /// Why `strategy` cannot run, before anything else is checked.
    pub fn refusal(&self, strategy: WorktreeUpdateStrategy) -> Option<&str> {
        if let Some(blocker) = &self.blocker {
            return Some(blocker);
        }
        if self.behind == 0 {
            return Some("Already up to date with the main worktree's branch.");
        }
        (strategy == WorktreeUpdateStrategy::FastForward && self.ahead > 0)
            .then_some(HAS_OWN_COMMITS)
    }

    /// The worktree's name in labels: its branch, or its short commit id.
    pub fn label(&self) -> String {
        self.branch
            .clone()
            .unwrap_or_else(|| self.head.as_ref().chars().take(10).collect())
    }
}

/// An update the user confirmed in the preview.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct WorktreeUpdate {
    pub path: PathBuf,
    pub expected_head: CommitId,
    pub base: CommitId,
    pub strategy: WorktreeUpdateStrategy,
    /// Stash uncommitted changes first and restore them afterwards.
    pub autostash: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorktreeUpdateOutcome {
    UpToDate,
    FastForwarded,
    Rebased,
    Merged,
    MergeConflict,
    RebaseConflict,
    /// The update finished but restoring the stashed changes conflicted;
    /// the changes stay in the stash list.
    StashConflict,
}

impl WorktreeUpdateOutcome {
    pub fn summary(self) -> &'static str {
        match self {
            Self::UpToDate => "Already up to date",
            Self::FastForwarded => "Fast-forwarded",
            Self::Rebased => "Rebased",
            Self::Merged => "Merged",
            Self::MergeConflict => "Merge stopped on a conflict. Resolve it in the worktree's tab",
            Self::RebaseConflict => {
                "Rebase stopped on a conflict. Resolve it in the worktree's tab"
            }
            Self::StashConflict => {
                "Updated, but restoring your changes conflicted. They are still in the stash list"
            }
        }
    }

    /// Whether the worktree is left mid-operation or with conflicted files,
    /// so its own tab should open on them.
    pub fn needs_attention(self) -> bool {
        matches!(
            self,
            Self::MergeConflict | Self::RebaseConflict | Self::StashConflict
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview(ahead: usize, behind: usize, has_upstream: bool) -> WorktreeUpdatePreview {
        WorktreeUpdatePreview {
            path: PathBuf::from("/w"),
            head: CommitId("a".repeat(40).into()),
            branch: None,
            base: CommitId("b".repeat(40).into()),
            base_branch: "main".into(),
            ahead,
            behind,
            incoming: Vec::new(),
            dirty_files: 0,
            has_upstream,
            blocker: None,
        }
    }

    #[test]
    fn the_recommendation_never_rewrites_published_commits() {
        use WorktreeUpdateStrategy::*;
        assert_eq!(preview(0, 3, true).recommended(), FastForward);
        assert_eq!(preview(2, 3, false).recommended(), Rebase);
        assert_eq!(preview(2, 3, true).recommended(), Merge);
    }

    #[test]
    fn refusals_name_why() {
        use WorktreeUpdateStrategy::*;
        assert_eq!(
            preview(2, 3, false).refusal(FastForward),
            Some(HAS_OWN_COMMITS)
        );
        assert_eq!(preview(2, 3, false).refusal(Rebase), None);
        assert!(
            preview(0, 0, false)
                .refusal(Merge)
                .unwrap()
                .contains("up to date")
        );
        let mut blocked = preview(0, 3, false);
        blocked.blocker = Some("A merge is in progress.".into());
        assert_eq!(blocked.refusal(Merge), Some("A merge is in progress."));
        assert_eq!(blocked.label(), "aaaaaaaaaa");
    }
}
