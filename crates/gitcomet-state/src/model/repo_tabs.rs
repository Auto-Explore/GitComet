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

    /// Whether this checkout's latest nested-repository scan found `workdir`.
    pub fn found_nested(&self, workdir: &Path) -> bool {
        self.nested_repos.ready().is_some_and(|scan| {
            scan.repos
                .iter()
                .any(|repo| gitcomet_core::nested_repos::same_path(&repo.root, workdir))
        })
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
        if grouped {
            let checkouts = self.first_checkouts();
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
            for repo in &self.repos {
                if attached.contains(&repo.id) {
                    continue;
                }
                if let Some(parent) = enclosing_checkout(repo, &checkouts) {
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

    /// The tab of each checked-out folder, the oldest when several share it.
    fn first_checkouts(&self) -> FxHashMap<&Path, &RepoState> {
        let mut checkouts: FxHashMap<&Path, &RepoState> = FxHashMap::default();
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
        checkouts
    }

    /// How many tabs of repositories found inside `repo_id`'s working folder
    /// are grouped under its tab. Submodules are not counted.
    pub fn nested_tab_count(&self, repo_id: RepoId) -> usize {
        fn find<'a>(nodes: &'a [RepoTabNode<'a>], id: RepoId) -> Option<&'a RepoTabNode<'a>> {
            nodes.iter().find_map(|node| {
                if node.repo.id == id {
                    Some(node)
                } else {
                    find(&node.children, id)
                }
            })
        }
        self.repo_tab_groups()
            .iter()
            .find_map(|group| {
                find(&group.worktrees, repo_id).map(|node| {
                    node.children
                        .iter()
                        .filter(|child| !child.repo.is_submodule())
                        .count()
                })
            })
            .unwrap_or(0)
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

/// The innermost other open checkout whose latest nested-repository scan
/// found `repo`. Derived at run time, so nothing is saved.
fn enclosing_checkout<'a>(
    repo: &RepoState,
    checkouts: &FxHashMap<&Path, &'a RepoState>,
) -> Option<&'a RepoState> {
    // Only an opened checkout is known not to be a submodule still loading.
    if !repo.can_identify_checkout()
        || repo.is_submodule()
        || !matches!(repo.open, Loadable::Ready(()))
    {
        return None;
    }
    repo.spec
        .workdir
        .ancestors()
        .skip(1)
        .filter_map(|path| checkouts.get(path).copied())
        .find(|parent| {
            parent.id != repo.id
                && parent.found_nested(&repo.spec.workdir)
                // A linked worktree stays with its repository's group.
                && (repo.tab_common_dir().is_none()
                    || parent.tab_common_dir() != repo.tab_common_dir())
        })
}
