//! Updating and publishing a branch without checking it out.
//!
//! A fast-forward moves a branch that no working folder has checked out to
//! its upstream's tip; a push publishes a branch, or the current branch up to
//! one of its commits, through an exact lease. Each request carries the tips
//! the user saw, so a branch that moved meanwhile is refused, not overwritten.

use crate::domain::{CommitId, Upstream};

/// Refused when a tip moved after the menu read it.
pub const BRANCH_CHANGED: &str = "The branch changed. Try again.";
pub const DIVERGED: &str =
    "Local and upstream have diverged. Check out the branch to merge or rebase.";
pub const NO_UPSTREAM: &str = "Set an upstream first.";
pub const UPSTREAM_GONE: &str = "The upstream branch no longer exists on the remote.";
pub const REMOTE_AHEAD: &str =
    "The remote branch has commits this push would drop. Fetch and integrate them first.";

/// Moves `branch` to its upstream's tip when that is a fast-forward.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct FastForwardBranch {
    /// The local branch's short name.
    pub branch: String,
    /// The branch tip the user saw.
    pub expected_tip: CommitId,
    pub upstream: Upstream,
    /// Fetch the upstream branch, and only it, first.
    pub fetch: bool,
}

impl FastForwardBranch {
    /// The fetch that refreshes only this upstream's tracking ref.
    pub fn refspec(&self) -> String {
        let Upstream { remote, branch } = &self.upstream;
        format!("+refs/heads/{branch}:refs/remotes/{remote}/{branch}")
    }

    pub fn tracking_ref(&self) -> String {
        format!(
            "refs/remotes/{}/{}",
            self.upstream.remote, self.upstream.branch
        )
    }
}

/// Publishes `new_tip`, the tip of `local_branch` or one of its ancestors, as
/// `remote_branch` on `remote`.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct PushBranchTo {
    pub remote: String,
    pub remote_branch: String,
    /// The remote branch's tip as last fetched; `None` requires it absent.
    pub expected_remote_tip: Option<CommitId>,
    pub new_tip: CommitId,
    pub local_branch: String,
    /// The local branch's tip the user saw; `new_tip` is it or an ancestor.
    pub local_tip: CommitId,
    /// Record `remote/remote_branch` as the local branch's upstream after
    /// the push.
    pub set_upstream: bool,
}

impl PushBranchTo {
    /// Whether this publishes part of the branch, not its tip.
    pub fn partial(&self) -> bool {
        self.new_tip != self.local_tip
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fast_forward_fetches_only_its_upstream() {
        let request = FastForwardBranch {
            branch: "topic".into(),
            expected_tip: CommitId("a".repeat(40).into()),
            upstream: Upstream {
                remote: "origin".into(),
                branch: "feature/topic".into(),
            },
            fetch: true,
        };
        assert_eq!(
            request.refspec(),
            "+refs/heads/feature/topic:refs/remotes/origin/feature/topic"
        );
        assert_eq!(request.tracking_ref(), "refs/remotes/origin/feature/topic");
    }
}
