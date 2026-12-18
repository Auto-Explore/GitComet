use super::{AppState, Loadable, RepoId, RepoState, RepositoryKey};
use gitcomet_core::domain::Worktree;
use rustc_hash::FxHashMap;
use smallvec::SmallVec;
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum RepoTabMode {
    #[default]
    Grouped,
    Flat,
}

pub struct RepoTabGroup<'a> {
    pub members: SmallVec<[&'a RepoState; 1]>,
}

impl<'a> RepoTabGroup<'a> {
    pub fn latest_worktrees(&self) -> Option<(RepoId, &'a [Worktree])> {
        self.members
            .iter()
            .copied()
            .filter(|repo| !repo.is_backend_parked())
            .filter_map(|repo| {
                repo.worktrees
                    .ready()
                    .map(|list| (repo.worktrees_read_seq, (repo.id, list.as_slice())))
            })
            .max_by_key(|(seq, _)| *seq)
            .map(|(_, source)| source)
    }

    pub fn common_dir(&self) -> Option<&'a Path> {
        if self.members.len() < 2 {
            return None;
        }
        self.members[0].tab_common_dir()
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
            None => self
                .common_dir
                .as_deref()
                .or(self.restored_tab_common_dir.as_deref()),
        }
    }
}

impl AppState {
    pub fn repo_tab_groups(&self) -> Vec<RepoTabGroup<'_>> {
        let mut groups: Vec<RepoTabGroup<'_>> = Vec::with_capacity(self.repos.len());
        let mut positions = FxHashMap::default();
        for repo in &self.repos {
            let mut index = groups.len();
            if self.repo_tab_mode == RepoTabMode::Grouped
                && let Some(common_dir) = repo.tab_common_dir()
            {
                index = *positions.entry(common_dir).or_insert(index);
            }
            if index == groups.len() {
                groups.push(RepoTabGroup {
                    members: SmallVec::new(),
                });
            }
            groups[index].members.push(repo);
        }
        groups
    }

    pub fn repo_tab_order(&self) -> Vec<RepoId> {
        let mut ids = Vec::with_capacity(self.repos.len());
        for group in self.repo_tab_groups() {
            ids.extend(group.members.iter().map(|repo| repo.id));
        }
        ids
    }

    pub(crate) fn adjacent_after_close(&self, repo_id: RepoId) -> Option<RepoId> {
        let order = self.repo_tab_order();
        let index = order.iter().position(|id| *id == repo_id)?;
        order.get(index.checked_sub(1).unwrap_or(1)).copied()
    }
}
