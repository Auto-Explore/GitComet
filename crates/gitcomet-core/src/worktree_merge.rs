use crate::domain::{CommitId, Worktree};
use crate::services::{CancellationToken, GitRepository};

const ORIGIN: &str = "origin";
const USUAL_BASES: [&str; 6] = [
    "origin/main",
    "origin/master",
    "main",
    "master",
    "trunk",
    "develop",
];

/// The branch worktrees would merge into, with the commit it named when read.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct MergeBase {
    pub name: String,
    pub commit: CommitId,
}

impl MergeBase {
    /// `main` for both `origin/main` and `main`.
    pub fn local_branch(&self) -> &str {
        self.name
            .strip_prefix(ORIGIN)
            .and_then(|rest| rest.strip_prefix('/'))
            .unwrap_or(&self.name)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WorktreeMergeState {
    /// The worktree has the base branch itself checked out.
    Base,
    /// Its head is on the base's first-parent line: no commit of its own.
    NothingToMerge,
    /// A merge commit on the base's first-parent line brought its head in.
    MergedViaMergeCommit {
        into: String,
    },
    NotMerged,
    Unknown(WorktreeMergeUnknown),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorktreeMergeUnknown {
    NoDefaultBranch,
    NoCommit,
    GitFailed,
}

/// Where a head sits against the base, as a backend's ancestry walk finds it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HeadRelation {
    OnBaseLine,
    MergedIn,
    Diverged,
}

/// Origin's default branch when the clone knows it, else the first of the
/// usual names that resolves.
pub fn default_base(repo: &dyn GitRepository, cancellation: &CancellationToken) -> Option<String> {
    let origin_default = repo
        .list_remotes(cancellation)
        .unwrap_or_default()
        .into_iter()
        .find(|remote| remote.name == ORIGIN)
        .and_then(|origin| origin.default_branch);
    if let Some(branch) = origin_default {
        return Some(format!("{ORIGIN}/{branch}"));
    }
    USUAL_BASES
        .into_iter()
        .find(|name| repo.resolve_commit(&CommitId((*name).into())).is_ok())
        .map(str::to_owned)
}

/// [`default_base`] with the commit it names now; `None` when it names none.
pub fn resolve_merge_base(
    repo: &dyn GitRepository,
    cancellation: &CancellationToken,
) -> Option<MergeBase> {
    let name = default_base(repo, cancellation)?;
    let commit = repo
        .resolve_commit(&CommitId(name.as_str().into()))
        .ok()?
        .id;
    Some(MergeBase { name, commit })
}

/// Decides from the branch and head first, and asks `relation` only when
/// those do not settle it; `None` from it is a Git that did not answer.
pub fn worktree_merge_state(
    worktree: &Worktree,
    base: &MergeBase,
    relation: impl FnOnce(&CommitId) -> Option<HeadRelation>,
) -> WorktreeMergeState {
    if worktree.branch.as_deref() == Some(base.local_branch()) {
        return WorktreeMergeState::Base;
    }
    let Some(head) = worktree.head.as_ref() else {
        return WorktreeMergeState::Unknown(WorktreeMergeUnknown::NoCommit);
    };
    match relation(head) {
        Some(HeadRelation::OnBaseLine) => WorktreeMergeState::NothingToMerge,
        Some(HeadRelation::MergedIn) => WorktreeMergeState::MergedViaMergeCommit {
            into: base.name.clone(),
        },
        Some(HeadRelation::Diverged) => WorktreeMergeState::NotMerged,
        None => WorktreeMergeState::Unknown(WorktreeMergeUnknown::GitFailed),
    }
}

#[cfg(test)]
mod tests;
