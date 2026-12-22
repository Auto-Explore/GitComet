use super::{BranchSidebarRow, cmp_case_insensitive};
use crate::view::worktree_checkouts::WorktreeCheckouts;
use gitcomet_core::domain::Worktree;
use gitcomet_state::model::RepoState;
use gpui::SharedString;
use rustc_hash::FxHashMap;
use std::borrow::Cow;
use std::path::Path;

pub(in crate::view) enum WorktreeSortSource {
    Rows,
    LiveBranches,
    Activity(u64),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::view) enum WorktreeSort {
    #[default]
    GitOrder,
    ActivityNewest,
    ActivityOldest,
    BranchAscending,
    BranchDescending,
    FolderAscending,
    FolderDescending,
}

impl WorktreeSort {
    pub(in crate::view) const ALL: [Self; 7] = [
        Self::GitOrder,
        Self::ActivityNewest,
        Self::ActivityOldest,
        Self::BranchAscending,
        Self::BranchDescending,
        Self::FolderAscending,
        Self::FolderDescending,
    ];

    pub(in crate::view) fn label(self) -> &'static str {
        match self {
            Self::GitOrder => "Git order",
            Self::ActivityNewest => "Last activity — Newest first",
            Self::ActivityOldest => "Last activity — Oldest first",
            Self::BranchAscending => "Branch — A–Z",
            Self::BranchDescending => "Branch — Z–A",
            Self::FolderAscending => "Folder — A–Z",
            Self::FolderDescending => "Folder — Z–A",
        }
    }

    pub(in crate::view) fn key(self) -> &'static str {
        match self {
            Self::GitOrder => "git_order",
            Self::ActivityNewest => "activity_newest",
            Self::ActivityOldest => "activity_oldest",
            Self::BranchAscending => "branch_ascending",
            Self::BranchDescending => "branch_descending",
            Self::FolderAscending => "folder_ascending",
            Self::FolderDescending => "folder_descending",
        }
    }

    pub(in crate::view) fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|sort| sort.key() == key)
    }

    pub(in crate::view) fn sort_rows(
        self,
        rows: &mut [BranchSidebarRow],
        repo: &RepoState,
        checkouts: &WorktreeCheckouts,
    ) -> WorktreeSortSource {
        if self == Self::GitOrder {
            return WorktreeSortSource::Rows;
        }
        let Some(trees) = repo.worktrees.ready().filter(|trees| trees.len() > 1) else {
            return WorktreeSortSource::Rows;
        };
        let Some(rows) = worktree_rows(rows) else {
            return WorktreeSortSource::Rows;
        };
        if matches!(self, Self::ActivityNewest | Self::ActivityOldest) {
            self.sort_activity(rows, trees);
            return WorktreeSortSource::Activity(repo.worktrees_rev);
        }
        rows.sort_unstable_by(|a, b| {
            let left = self.name(a, checkouts);
            let right = self.name(b, checkouts);
            let order = cmp_case_insensitive(&left, &right);
            let order = match self {
                Self::BranchDescending | Self::FolderDescending => order.reverse(),
                _ => order,
            };
            order.then_with(|| worktree(a).0.cmp(worktree(b).0))
        });
        match self {
            Self::BranchAscending | Self::BranchDescending => WorktreeSortSource::LiveBranches,
            _ => WorktreeSortSource::Rows,
        }
    }

    fn sort_activity(self, rows: &mut [BranchSidebarRow], trees: &[Worktree]) {
        let times: FxHashMap<_, _> = trees
            .iter()
            .filter_map(|tree| Some((tree.path.as_path(), tree.last_activity?)))
            .collect();
        rows.sort_unstable_by(|a, b| {
            let (left, right) = (worktree(a).0, worktree(b).0);
            let order = match (times.get(left), times.get(right)) {
                (Some(a), Some(b)) if self == Self::ActivityOldest => a.cmp(b),
                (a, b) => b.cmp(&a),
            };
            order.then_with(|| left.cmp(right))
        });
    }

    fn name<'a>(self, row: &'a BranchSidebarRow, checkouts: &'a WorktreeCheckouts) -> Cow<'a, str> {
        let (path, listed) = worktree(row);
        if matches!(self, Self::BranchAscending | Self::BranchDescending)
            && let Some(branch) = checkouts.branch_at(path, listed)
        {
            return Cow::Borrowed(branch);
        }
        path.file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
    }
}

fn worktree_rows(rows: &mut [BranchSidebarRow]) -> Option<&mut [BranchSidebarRow]> {
    let is_worktree = |row: &BranchSidebarRow| matches!(row, BranchSidebarRow::WorktreeItem { .. });
    let start = rows.iter().position(is_worktree)?;
    let count = rows[start..]
        .iter()
        .take_while(|row| is_worktree(row))
        .count();
    (count > 1).then_some(&mut rows[start..start + count])
}

fn worktree(row: &BranchSidebarRow) -> (&Path, Option<&SharedString>) {
    let BranchSidebarRow::WorktreeItem { path, branch, .. } = row else {
        unreachable!()
    };
    (path, branch.as_ref())
}
