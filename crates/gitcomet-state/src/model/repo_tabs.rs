use super::{AppState, Loadable, RepoId, RepoState, RepositoryKey};
use gitcomet_core::domain::Worktree;
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum RepoTabMode {
    #[default]
    Grouped,
    Flat,
}

pub struct RepoTabNode<'a> {
    pub repo: &'a RepoState,
    pub children: Vec<Self>,
}

impl<'a> RepoTabNode<'a> {
    fn new(repo: &'a RepoState, children: &mut FxHashMap<RepoId, Vec<&'a RepoState>>) -> Self {
        let children = children
            .remove(&repo.id)
            .into_iter()
            .flatten()
            .map(|child| Self::new(child, children))
            .collect();
        Self { repo, children }
    }

    pub fn contains(&self, id: RepoId) -> bool {
        self.repo.id == id || self.children.iter().any(|child| child.contains(id))
    }

    pub(crate) fn children_of_mut(&mut self, parent: RepoId) -> Option<&mut [Self]> {
        if self.repo.id == parent {
            Some(&mut self.children)
        } else {
            self.children
                .iter_mut()
                .find_map(|child| child.children_of_mut(parent))
        }
    }
}

pub struct RepoTabGroup<'a> {
    pub worktrees: SmallVec<[RepoTabNode<'a>; 1]>,
}

impl<'a> RepoTabGroup<'a> {
    pub fn tabs(&self) -> impl Iterator<Item = &'a RepoState> + '_ {
        let mut worktrees = self.worktrees.iter();
        let mut pending = SmallVec::<[&RepoTabNode<'a>; 4]>::new();
        std::iter::from_fn(move || {
            let node = pending.pop().or_else(|| worktrees.next())?;
            pending.extend(node.children.iter().rev());
            Some(node.repo)
        })
    }

    pub fn latest_worktrees(&self) -> Option<(&'a RepoState, &'a [Worktree])> {
        self.worktrees
            .iter()
            .map(|node| node.repo)
            .filter(|repo| !repo.is_backend_parked())
            .filter_map(|repo| repo.worktrees.ready().map(|list| (repo, list.as_slice())))
            .max_by_key(|(repo, _)| repo.worktrees_read_seq)
    }

    pub fn common_dir(&self) -> Option<&'a Path> {
        if self.worktrees.len() < 2 {
            return None;
        }
        self.worktrees[0].repo.tab_common_dir()
    }
}

impl RepoState {
    pub fn is_submodule(&self) -> bool {
        !self.superprojects.is_empty() && self.can_identify_checkout()
    }

    pub fn can_identify_checkout(&self) -> bool {
        !self.is_bare()
            && !self.is_provisional_external_drop_open()
            && !matches!(self.open, Loadable::Error(_))
    }

    pub fn accepts_restored_tab_location(&self) -> bool {
        matches!(self.open, Loadable::NotLoaded)
            && self.shared_preferences.is_none()
            && self.common_dir.is_none()
            && self.repository_mode.is_none()
            && !self.is_provisional_external_drop_open()
    }

    /// The first tracking read can supply the grouping key. On failure the
    /// name lookup falls back to discovering it independently.
    pub fn awaiting_tab_location(&self) -> bool {
        self.accepts_restored_tab_location()
            && self.restored_tab_common_dir.is_none()
            && self.tab_read != super::TabRead::Idle
    }

    pub fn has_tracked_tab_location(&self) -> bool {
        self.accepts_restored_tab_location()
            && self.restored_tab_common_dir.is_some()
            && !matches!(self.tracking, super::RepoTrackingState::Unknown)
    }

    pub fn tab_common_dir(&self) -> Option<&Path> {
        if self.is_provisional_external_drop_open() || matches!(self.open, Loadable::Error(_)) {
            return None;
        }
        match self
            .shared_preferences
            .as_ref()
            .map(|snapshot| &snapshot.key)
        {
            Some(RepositoryKey::CommonDir(path)) => Some(path),
            Some(RepositoryKey::Worktree(_)) => None,
            None => self.opened_or_swept_common_dir(),
        }
    }

    pub(crate) fn opened_or_swept_common_dir(&self) -> Option<&Path> {
        self.common_dir
            .as_deref()
            .or(self.restored_tab_common_dir.as_deref())
    }
}

impl AppState {
    pub fn repo_tab_groups(&self) -> Vec<RepoTabGroup<'_>> {
        let grouped = self.repo_tab_mode == RepoTabMode::Grouped;
        let mut attached = FxHashSet::default();
        let mut children: FxHashMap<RepoId, Vec<&RepoState>> = FxHashMap::default();
        if grouped && self.repos.iter().any(RepoState::is_submodule) {
            let mut checkouts = FxHashMap::default();
            for repo in self
                .repos
                .iter()
                .filter(|repo| repo.can_identify_checkout())
            {
                let first = checkouts.entry(repo.spec.workdir.as_path()).or_insert(repo);
                if repo.lifetime_id() < first.lifetime_id() {
                    *first = repo;
                }
            }
            for repo in self.repos.iter().filter(|repo| repo.is_submodule()) {
                let parent = repo
                    .superprojects
                    .iter()
                    .filter(|path| {
                        repo.spec.workdir != **path && repo.spec.workdir.starts_with(path)
                    })
                    .find_map(|path| checkouts.get(path.as_path()));
                if let Some(parent) = parent {
                    children.entry(parent.id).or_default().push(repo);
                    attached.insert(repo.id);
                }
            }
        }
        let mut groups: Vec<RepoTabGroup<'_>> =
            Vec::with_capacity(self.repos.len() - attached.len());
        let mut positions = FxHashMap::default();
        for repo in &self.repos {
            if attached.contains(&repo.id) {
                continue;
            }
            let mut index = groups.len();
            if grouped && let Some(common_dir) = repo.tab_common_dir() {
                index = *positions.entry(common_dir).or_insert(index);
            }
            if index == groups.len() {
                groups.push(RepoTabGroup {
                    worktrees: SmallVec::new(),
                });
            }
            groups[index]
                .worktrees
                .push(RepoTabNode::new(repo, &mut children));
        }
        groups
    }

    pub fn repo_tab_order(&self) -> Vec<RepoId> {
        let mut ids = Vec::with_capacity(self.repos.len());
        for group in self.repo_tab_groups() {
            ids.extend(group.tabs().map(|repo| repo.id));
        }
        ids
    }

    pub(crate) fn adjacent_after_close(&self, repo_id: RepoId) -> Option<RepoId> {
        let order = self.repo_tab_order();
        let index = order.iter().position(|id| *id == repo_id)?;
        order.get(index.checked_sub(1).unwrap_or(1)).copied()
    }
}
