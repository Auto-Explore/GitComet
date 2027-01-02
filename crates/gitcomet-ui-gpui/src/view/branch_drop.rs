//! Two branches in a drag: which pairs have something to offer. The dragged
//! branch always goes into, or onto, the branch below the pointer.
use super::branch_sidebar::BranchMenuTarget;
use super::rows::sidebar::branch_commit_id;
use gitcomet_state::model::{RepoId, RepoState};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct BranchDrop {
    pub(in crate::view) repo_id: RepoId,
    pub(in crate::view) source: BranchMenuTarget,
    pub(in crate::view) target: BranchMenuTarget,
}

/// The entries a pair of branches can have, whether or not they can run now.
pub(in crate::view) struct Offers<'a> {
    /// Merges the dragged branch into this local one.
    pub(in crate::view) merge: Option<&'a str>,
    /// Rebases this local one, the dragged branch.
    pub(in crate::view) rebase: Option<&'a str>,
    /// Moves this local branch to the dragged one, its upstream.
    pub(in crate::view) fast_forward: Option<&'a str>,
}

impl<'a> Offers<'a> {
    pub(in crate::view) fn new(
        repo: &RepoState,
        source: &'a BranchMenuTarget,
        target: &'a BranchMenuTarget,
    ) -> Self {
        let local = |branch: &'a BranchMenuTarget| match branch {
            BranchMenuTarget::Local { name } => Some(name.as_ref()),
            BranchMenuTarget::Remote { .. } => None,
        };
        let exists = |branch| branch_commit_id(repo, branch).is_some();
        if source == target || !exists(source) || !exists(target) {
            return Self {
                merge: None,
                rebase: None,
                fast_forward: None,
            };
        }
        let checked_out = |name: &str| {
            !repo.is_bare() && repo.head_branch.ready().is_some_and(|head| head == name)
        };
        let tracks_source = |name: &&str| {
            repo.local_branch(name)
                .and_then(|branch| branch.configured_upstream())
                .is_some_and(|upstream| {
                    source.remote_parts()
                        == Some((upstream.remote.as_str(), upstream.branch.as_str()))
                })
        };
        Self {
            merge: local(target),
            rebase: local(source),
            fast_forward: local(target)
                .filter(tracks_source)
                .filter(|name| !checked_out(name)),
        }
    }

    fn any(&self) -> bool {
        self.merge.is_some() || self.rebase.is_some() || self.fast_forward.is_some()
    }
}

/// Whether dropping `source` on `target` has anything to offer.
pub(in crate::view) fn accepts(
    repo: &RepoState,
    source: &BranchMenuTarget,
    target: &BranchMenuTarget,
) -> bool {
    Offers::new(repo, source, target).any()
}
