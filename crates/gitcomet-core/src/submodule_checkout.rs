//! Keeping a first-level submodule's checkout on the commit its parent
//! records: the guard that stops a checkout which could lose work in the
//! submodule, and what a checkout did.

use crate::domain::{CommitId, SubmodulePointer};
use std::fmt;
use std::path::PathBuf;

/// The pointer a discard puts a first-level gitlink back to.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum DiscardTarget {
    /// As `git checkout -- <file>`: a moved checkout goes back to the staged
    /// pointer, and a staged pointer alone goes back to HEAD's. The discard of
    /// the unstaged list.
    #[default]
    Index,
    /// The pointer and the checkout go back to HEAD's, a staged pointer
    /// included. The discard of the staged list.
    Head,
}

/// What a discard or update does to a submodule's checkout when moving it
/// could lose work there.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum SubmoduleCheckoutPolicy {
    /// Refuse with `SubmoduleCheckoutBlocked` before anything changes.
    #[default]
    Guarded,
    /// Stash uncommitted changes and keep a commit no branch holds on a new
    /// branch, then check out.
    KeepWorkAndCheckOut,
    /// Restore the pointer only and leave the checkout where it is.
    KeepCheckout,
}

/// A submodule checkout that moving to `target` could lose work in. At least
/// one of `has_inner_changes` and `unreferenced` holds.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SubmoduleCheckoutRisk {
    pub path: PathBuf,
    pub checked_out: CommitId,
    pub target: CommitId,
    /// Uncommitted changes to tracked files inside the submodule.
    pub has_inner_changes: bool,
    /// No branch, remote-tracking branch or tag holds the checked-out commit,
    /// or which refs hold it could not be read.
    pub unreferenced: bool,
}

/// The guarded checkout stopped before changing anything; never empty.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SubmoduleCheckoutBlocked(pub Vec<SubmoduleCheckoutRisk>);

impl fmt::Display for SubmoduleCheckoutBlocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let paths = self
            .0
            .iter()
            .map(|risk| risk.path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        write!(
            f,
            "Checking out {paths} would lose uncommitted changes or a commit no branch holds. Commit or stash that work first."
        )
    }
}

/// What a discard or update did to the submodule checkouts it touched.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SubmoduleCheckoutReport {
    pub checked_out: Vec<SubmodulePointer>,
    /// Submodules whose uncommitted changes were stashed first.
    pub stashed: Vec<PathBuf>,
    /// Submodules whose checked-out commit a new branch keeps, with its name.
    pub kept_on_branch: Vec<(PathBuf, String)>,
    /// Submodules whose restore failed part way, with Git's reason; the
    /// others still moved.
    pub failed: Vec<(PathBuf, String)>,
}

impl SubmoduleCheckoutReport {
    pub fn is_empty(&self) -> bool {
        self.checked_out.is_empty()
            && self.stashed.is_empty()
            && self.kept_on_branch.is_empty()
            && self.failed.is_empty()
    }

    /// An error naming each submodule whose restore failed, if any did.
    pub fn failure(&self) -> Option<crate::error::Error> {
        (!self.failed.is_empty()).then(|| {
            let reasons = self
                .failed
                .iter()
                .map(|(path, reason)| format!("Could not check out {}: {reason}", path.display()))
                .collect::<Vec<_>>();
            crate::error::Error::new(crate::error::ErrorKind::Backend(reasons.join(". ")))
        })
    }
}

/// What following moved pointers did, submodule by submodule.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SubmoduleFollowReport {
    pub checked_out: Vec<SubmodulePointer>,
    /// Left where they were: uncommitted changes inside would be at risk.
    pub left_with_changes: Vec<SubmodulePointer>,
    /// Left where they were: Git would fetch the commit from a place on this
    /// computer that the user has not approved.
    pub awaiting_approval: Vec<SubmodulePointer>,
    /// Could not be checked out at the new pointer, with Git's reason.
    pub failed: Vec<(SubmodulePointer, String)>,
}

impl SubmoduleFollowReport {
    pub fn is_empty(&self) -> bool {
        self.checked_out.is_empty()
            && self.left_with_changes.is_empty()
            && self.awaiting_approval.is_empty()
            && self.failed.is_empty()
    }
}

/// First-level submodules checked out at their recorded commit before an
/// operation that may move those commits, so their checkouts can follow.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SubmodulePointerSnapshot {
    pub in_sync: Vec<SubmodulePointer>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_refusal_names_every_submodule() {
        let risk = |path: &str| SubmoduleCheckoutRisk {
            path: PathBuf::from(path),
            checked_out: CommitId("b".into()),
            target: CommitId("a".into()),
            has_inner_changes: true,
            unreferenced: false,
        };
        assert_eq!(
            SubmoduleCheckoutBlocked(vec![risk("mods/child"), risk("vendor/lib")]).to_string(),
            "Checking out mods/child, vendor/lib would lose uncommitted changes or a commit no branch holds. Commit or stash that work first."
        );
    }
}
