//! Branches checked out in this repository's worktrees, including switches
//! already known to an open tab but not yet reflected in Git's listing.
use gitcomet_state::model::{AppState, Loadable, RepoId, RepoState};
use gpui::SharedString;
use rustc_hash::FxHashMap;
use std::path::{Path, PathBuf};

pub(in crate::view) const STALE_WORKTREE_STATUS: &str =
    "Worktree status is unavailable. Refresh before removing it.";

/// Removing a worktree waits for a fresh status scan of it.
pub(in crate::view) fn worktree_status_is_stale(
    state: &AppState,
    repo_id: RepoId,
    path: &Path,
) -> bool {
    state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .is_some_and(|repo| repo.worktree_status_is_stale(path))
}

/// What a worktree has checked out. An open tab's live HEAD wins over the
/// listing, which can lag behind it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) enum WorktreeHead {
    Branch(SharedString),
    Detached,
    /// Neither the tab nor the listing says.
    Unknown,
}

impl WorktreeHead {
    pub(super) fn at(state: &AppState, repo_id: RepoId, path: &Path) -> Option<Self> {
        let repo = state.repos.iter().find(|repo| repo.id == repo_id)?;
        let tree = repo
            .worktrees
            .ready()?
            .iter()
            .find(|tree| tree.path == path)?;
        let tab = state
            .repos
            .iter()
            .find(|tab| !tab.is_bare() && tab.spec.workdir == path);
        let branch = tree.branch.as_deref().map(SharedString::new);
        Some(Self::of(branch.as_ref(), tree.detached, tab))
    }

    pub(in crate::view) fn of(
        branch: Option<&SharedString>,
        detached: bool,
        open_repo: Option<&RepoState>,
    ) -> Self {
        // A parked tab stays open, but no longer watches its checkout.
        if let Some(open_repo) = open_repo.filter(|repo| !repo.is_backend_parked()) {
            if open_repo.detached_head_commit.is_some() {
                return Self::Detached;
            }
            match &open_repo.head_branch {
                Loadable::Ready(head_branch) if head_branch != "HEAD" => {
                    return Self::Branch(SharedString::new(head_branch.as_str()));
                }
                Loadable::Ready(_) => return Self::Detached,
                _ => {}
            }
        }
        match branch {
            Some(branch) => Self::Branch(branch.clone()),
            None if detached => Self::Detached,
            None => Self::Unknown,
        }
    }

    pub(in crate::view) fn branch(&self) -> Option<&SharedString> {
        match self {
            Self::Branch(branch) => Some(branch),
            Self::Detached | Self::Unknown => None,
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct WorktreeCheckouts {
    pub(super) elsewhere: FxHashMap<String, PathBuf>,
    pub(super) active: FxHashMap<String, PathBuf>,
    pub(super) heads: FxHashMap<PathBuf, WorktreeHead>,
}

impl WorktreeCheckouts {
    pub(super) fn new(repo: &RepoState, open_repos: &[RepoState]) -> Self {
        let mut checkouts = Self::default();
        let Some(trees) = repo.worktrees.ready() else {
            return checkouts;
        };
        let mut tabs = FxHashMap::default();
        for tab in open_repos.iter().filter(|tab| !tab.is_bare()) {
            tabs.entry(&tab.spec.workdir).or_insert(tab);
        }
        for tree in trees.iter().filter(|tree| !tree.bare) {
            let tab = tabs.get(&tree.path).copied();
            let listed = tree.branch.as_deref().map(SharedString::new);
            let head = WorktreeHead::of(listed.as_ref(), tree.detached, tab);
            if let Some(name) = head.branch() {
                if tab.is_some() {
                    checkouts
                        .active
                        .entry(name.to_string())
                        .or_insert_with(|| tree.path.clone());
                }
                if tree.path != repo.spec.workdir {
                    checkouts
                        .elsewhere
                        .entry(name.to_string())
                        .or_insert_with(|| tree.path.clone());
                }
            }
            checkouts.heads.insert(tree.path.clone(), head);
        }
        checkouts
    }

    pub(super) fn branch_at<'a>(
        &'a self,
        path: &Path,
        listed: Option<&'a SharedString>,
    ) -> Option<&'a SharedString> {
        self.heads.get(path).map_or(listed, WorktreeHead::branch)
    }

    pub(super) fn checked_out_at(&self, repo: &RepoState, name: &str) -> Option<PathBuf> {
        if !repo.is_bare()
            && name != "HEAD"
            && repo.head_branch.ready().is_some_and(|head| head == name)
        {
            return Some(repo.spec.workdir.clone());
        }
        self.elsewhere.get(name).cloned()
    }
}
