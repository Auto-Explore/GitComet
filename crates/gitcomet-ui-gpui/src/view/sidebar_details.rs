//! An item row's details, opened under it by a click. Each detail is one line
//! of fixed height, and every line comes from repository state already in
//! memory, so a details row's height is known when the rows are built.

use super::branch_sidebar::{BranchMenuTarget, BranchSidebarRow, layout_path};
use super::caches::{BranchSidebarFingerprint, HistoryBranchSync};
use super::panels::{ContextMenuAction, ShaKind};
use super::worktree_checkouts::WorktreeCheckouts;
use super::{PopoverKind, StashPickerPurpose, WorktreePopoverKind, repo_open};
use gitcomet_core::domain::CommitId;
use gitcomet_core::domain::SubmoduleStatus;
use gitcomet_state::model::{Loadable, RepoId, RepoState, StashTarget};
use gpui::SharedString;
use rustc_hash::FxHashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

/// The item a details row belongs to, by what it shows, so its entry can
/// be dropped once the item is gone.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) enum DetailsOwner {
    Worktree(PathBuf),
    Branch(BranchMenuTarget),
    Stash(StashTarget),
    Submodule(PathBuf),
    Tag(SharedString),
}

impl DetailsOwner {
    /// Whether the item is still in `repo`; true while its list is not loaded.
    fn retain(&mut self, repo: &RepoState, tabs: &[RepoState]) -> bool {
        fn listed<T>(list: &Loadable<Arc<Vec<T>>>, found: impl Fn(&T) -> bool) -> bool {
            list.ready().is_none_or(|items| items.iter().any(found))
        }
        match self {
            Self::Worktree(path) => listed(&repo.worktrees, |tree| tree.path == *path),
            Self::Branch(BranchMenuTarget::Local { name }) => {
                listed(&repo.branches, |branch| branch.name == *name)
            }
            Self::Branch(BranchMenuTarget::Remote { remote, branch }) => {
                listed(&repo.remote_branches, |candidate| {
                    candidate.remote == *remote && candidate.name == *branch
                })
            }
            Self::Stash(target) => {
                if repo.stashes.ready().is_none() {
                    return true;
                }
                let Some(current) = repo.stash_targets().find(|entry| entry.key == target.key)
                else {
                    return false;
                };
                // A new copy above this one keeps its identity. After a
                // removal we can't tell which copy survived.
                if current.copy_count() < target.copy_count() {
                    return false;
                }
                *target = current;
                true
            }
            // Submodule lists can legitimately differ between checkouts.
            Self::Submodule(path) => {
                let present =
                    |tab: &RepoState| listed(&tab.submodules, |module| module.path == *path);
                present(repo)
                    || tabs.iter().any(|tab| {
                        tab.id != repo.id && layout_path(tab) == layout_path(repo) && present(tab)
                    })
            }
            Self::Tag(name) => listed(&repo.tags, |tag| tag.name == name.as_ref()),
        }
    }
}

/// What a click on one item row does to its details.
#[derive(Clone)]
pub(in crate::view) struct DetailsToggle {
    pub(in crate::view) ix: usize,
    pub(in crate::view) key: SharedString,
    pub(in crate::view) owner: DetailsOwner,
}

impl DetailsToggle {
    pub(in crate::view) fn for_row(
        ix: usize,
        key: &SharedString,
        row: &BranchSidebarRow,
    ) -> Option<Self> {
        let owner = match row {
            BranchSidebarRow::Branch { target, .. } => DetailsOwner::Branch(target.clone()),
            BranchSidebarRow::WorktreeItem { path, .. } => DetailsOwner::Worktree(path.clone()),
            BranchSidebarRow::SubmoduleItem { path, .. } => DetailsOwner::Submodule(path.clone()),
            BranchSidebarRow::StashItem { stash, .. } => DetailsOwner::Stash(stash.clone()),
            BranchSidebarRow::TagItem { name, .. } => DetailsOwner::Tag(name.clone()),
            _ => return None,
        };
        Some(Self {
            ix,
            key: key.clone(),
            owner,
        })
    }
}

/// The rows whose details are open, per repository, by their presentation
/// row key. A pinned branch and its copy in the tree have different keys, so
/// each opens on its own, as each is selected on its own. Not saved.
#[derive(Default)]
pub(in crate::view) struct OpenDetails {
    by_repo: FxHashMap<PathBuf, FxHashMap<SharedString, DetailsOwner>>,
    /// Bumped by every change, so a cached list knows to rebuild.
    revision: u64,
    /// Linked tabs share the open rows but have independent data revisions.
    pruned_at: Option<(RepoId, BranchSidebarFingerprint)>,
}

impl OpenDetails {
    pub(in crate::view) fn input(&self, repo: &RepoState) -> Option<DetailsInput<'_>> {
        let rows = self.by_repo.get(layout_path(repo))?;
        (!rows.is_empty()).then_some(DetailsInput {
            revision: self.revision,
            rows,
        })
    }

    pub(in crate::view) fn is_open(&self, repo: &RepoState, key: &str) -> bool {
        self.by_repo
            .get(layout_path(repo))
            .is_some_and(|rows| rows.contains_key(key))
    }

    /// Opens or folds the details of the row with `key`.
    pub(in crate::view) fn set(
        &mut self,
        repo: &RepoState,
        key: SharedString,
        owner: DetailsOwner,
        open: bool,
    ) {
        let rows = self
            .by_repo
            .entry(layout_path(repo).to_owned())
            .or_default();
        let changed = if open {
            rows.insert(key, owner).is_none()
        } else {
            rows.remove(&key).is_some()
        };
        if changed {
            self.revision += 1;
        }
    }

    /// Folds every open row of every repository.
    #[cfg(test)]
    pub(in crate::view) fn fold_all(&mut self) {
        self.by_repo.clear();
        self.revision += 1;
    }

    /// Drops the entries of items gone from `repo`. Checks once per change
    /// of the sidebar's data, against the few entries open.
    pub(in crate::view) fn prune(&mut self, repo: &RepoState, tabs: &[RepoState]) {
        let checked = (repo.id, BranchSidebarFingerprint::from_repo(repo));
        if self.pruned_at.as_ref() == Some(&checked) {
            return;
        }
        self.pruned_at = Some(checked);
        let Some(rows) = self.by_repo.get_mut(layout_path(repo)) else {
            return;
        };
        let before = rows.len();
        rows.retain(|_, owner| owner.retain(repo, tabs));
        if rows.len() != before {
            self.revision += 1;
        }
    }

    #[cfg(test)]
    pub(in crate::view) fn open_keys(&self, repo: &RepoState) -> Vec<SharedString> {
        let mut keys: Vec<_> = self
            .by_repo
            .get(layout_path(repo))
            .map(|rows| rows.keys().cloned().collect())
            .unwrap_or_default();
        keys.sort();
        keys
    }
}

/// The open rows of the active repository, as the list builder reads them.
#[derive(Clone, Copy)]
pub(in crate::view) struct DetailsInput<'a> {
    pub(in crate::view) revision: u64,
    pub(in crate::view) rows: &'a FxHashMap<SharedString, DetailsOwner>,
}

/// A branch's upstream as one detail says it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) enum UpstreamFact {
    Tracks {
        name: SharedString,
        ahead: usize,
        behind: usize,
    },
    Gone,
    /// No upstream, with this many commits on no remote.
    None {
        unpushed: usize,
    },
}

/// One line of an item's details.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) enum DetailLine {
    /// A worktree's folder, with a copy button.
    Folder(PathBuf),
    /// A worktree folder that is gone: what that means and how to clear it.
    MissingFolder,
    Upstream(UpstreamFact),
    /// A worktree's uncommitted changes, by kind. The counts are read when
    /// the line is drawn, so a status refresh that leaves the worktree dirty
    /// changes no row.
    Changes,
    LastActivity,
    /// A linked worktree's commits against the main worktree's branch.
    MainCounts(SharedString),
    /// A locked worktree, with its reason (empty when none was given).
    Locked(SharedString),
    /// The other worktree a local branch is checked out in.
    CheckedOutIn(PathBuf),
    Remote(SharedString),
    /// A remote branch the current branch, named here, tracks.
    TrackedBy(SharedString),
    /// A stash's ref and its commit with a copy button.
    Stash {
        index: usize,
        id: CommitId,
    },
    /// When a stash or a tag was made, in full.
    Date(std::time::SystemTime),
    /// The branch a stash was made on; `None` on a detached HEAD.
    MadeOn(Option<SharedString>),
    SubmoduleStatus(SubmoduleStatus),
    /// The commit a submodule's pointer records, with a copy button.
    Recorded(CommitId),
    CheckedOut {
        id: CommitId,
        branch: Option<SharedString>,
    },
    /// A tag's commit with a copy button.
    Commit(CommitId),
    Actions(Vec<DetailAction>),
}

impl DetailLine {
    /// The copy button's action and tooltip, when this line has one.
    pub(in crate::view) fn copy_action(&self) -> Option<DetailAction> {
        Some(match self {
            Self::Folder(path) => DetailAction::CopyPath(path.clone()),
            Self::Stash { id, .. } => DetailAction::CopyCommit {
                id: id.clone(),
                kind: ShaKind::Stash,
            },
            Self::Recorded(id) => DetailAction::CopyCommit {
                id: id.clone(),
                kind: ShaKind::Recorded,
            },
            Self::Commit(id) => DetailAction::CopyCommit {
                id: id.clone(),
                kind: ShaKind::Commit,
            },
            _ => return None,
        })
    }
}

/// An action in the expanded row. Both copy buttons and the action line
/// use the same commands as the row's context menu.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) enum DetailAction {
    CopyPath(PathBuf),
    CopyCommit {
        id: CommitId,
        kind: ShaKind,
    },
    OpenInNewTab(PathBuf),
    RemoveWorktree {
        path: PathBuf,
        branch: Option<String>,
    },
    Checkout(String),
    /// The other worktree the branch is checked out in.
    OpenWorktree(PathBuf),
    CheckoutRemote {
        remote: String,
        branch: String,
    },
    ApplyStash(StashTarget),
    PopStash(StashTarget),
    /// The submodule's folder, joined to the repository's.
    OpenSubmodule(PathBuf),
    LoadSubmodule(PathBuf),
    /// A nested submodule: loads it again at the recorded commit.
    CheckOutRecordedCommit(PathBuf),
    /// A first-level submodule: the guarded checkout of the recorded commit.
    UpdateToRecordedCommit(PathBuf),
}

impl DetailAction {
    /// The button's label: short enough that a row's buttons fit side by
    /// side in a narrow sidebar, so none is ever cut.
    pub(in crate::view) fn label(&self) -> &'static str {
        match self {
            Self::CopyPath(_) => "Copy path",
            Self::CopyCommit { kind, .. } => kind.label(),
            Self::OpenInNewTab(_) => "Open in new tab",
            Self::RemoveWorktree { .. } => "Remove worktree",
            Self::Checkout(_) | Self::CheckoutRemote { .. } => "Checkout",
            Self::OpenWorktree(_) => "Open worktree",
            Self::ApplyStash(_) => "Apply",
            Self::PopStash(_) => "Pop",
            Self::OpenSubmodule(_) => "Open",
            Self::LoadSubmodule(_) => "Load",
            Self::CheckOutRecordedCommit(_) | Self::UpdateToRecordedCommit(_) => "Use recorded",
        }
    }

    /// The label of the row's menu entry that runs the same command, which
    /// the button's tooltip shows.
    pub(in crate::view) fn menu_label(&self) -> &'static str {
        match self {
            Self::ApplyStash(_) => "Apply stash",
            Self::PopStash(_) => "Pop stash",
            Self::OpenSubmodule(_) => "Open submodule",
            Self::LoadSubmodule(_) => "Load submodule",
            Self::CheckOutRecordedCommit(_) => "Check out recorded commit",
            Self::UpdateToRecordedCommit(_) => "Update to recorded commit",
            other => other.label(),
        }
    }

    /// The menu entry's action, so the button and the entry run one command.
    pub(in crate::view) fn menu_action(&self, repo_id: RepoId) -> ContextMenuAction {
        match self.clone() {
            Self::CopyPath(path) => {
                ContextMenuAction::copy_text("Folder path", path.display().to_string())
            }
            Self::CopyCommit { id, kind } => kind.action(id),
            Self::OpenInNewTab(path) | Self::OpenWorktree(path) | Self::OpenSubmodule(path) => {
                ContextMenuAction::OpenRepo { path }
            }
            Self::RemoveWorktree { path, branch } => ContextMenuAction::OpenPopover {
                kind: PopoverKind::worktree(
                    repo_id,
                    WorktreePopoverKind::RemoveConfirm { path, branch },
                ),
            },
            Self::Checkout(name) => ContextMenuAction::CheckoutBranch { repo_id, name },
            Self::CheckoutRemote { remote, branch } => ContextMenuAction::OpenPopover {
                kind: PopoverKind::CheckoutRemoteBranchPrompt {
                    repo_id,
                    remote,
                    branch,
                },
            },
            Self::ApplyStash(stash) => ContextMenuAction::Stash {
                purpose: StashPickerPurpose::Apply,
                repo_id,
                stash,
            },
            Self::PopStash(stash) => ContextMenuAction::Stash {
                purpose: StashPickerPurpose::Pop,
                repo_id,
                stash,
            },
            Self::LoadSubmodule(path) | Self::CheckOutRecordedCommit(path) => {
                ContextMenuAction::LoadSubmodule { repo_id, path }
            }
            Self::UpdateToRecordedCommit(path) => {
                ContextMenuAction::UpdateSubmoduleToRecorded { repo_id, path }
            }
        }
    }
}

pub(in crate::view) fn linked_worktree_summary<'a>(
    repo: &'a RepoState,
    path: &Path,
) -> Option<&'a gitcomet_core::domain::WorktreeDirtySummary> {
    repo.worktree_dirty
        .ready()?
        .iter()
        .find(|summary| summary.path == path)
}

#[derive(Eq, PartialEq)]
pub(super) struct WorktreeFacts {
    branch: Option<SharedString>,
    dirty: bool,
    missing: bool,
    has_activity: bool,
    locked: Option<SharedString>,
    main_counts: Option<SharedString>,
}

impl WorktreeFacts {
    pub(super) fn for_row(
        repo: &RepoState,
        checkouts: &WorktreeCheckouts,
        row: &BranchSidebarRow,
    ) -> Option<Self> {
        let BranchSidebarRow::WorktreeItem { path, branch, .. } = row else {
            return None;
        };
        let listed = repo
            .worktrees
            .ready()
            .and_then(|trees| trees.iter().find(|tree| tree.path == *path));
        let dirty = if *path == repo.spec.workdir {
            repo.shows_uncommitted_changes_row()
        } else {
            linked_worktree_summary(repo, path).is_some_and(|summary| summary.is_dirty())
        };
        Some(Self {
            branch: checkouts.branch_at(path, branch.as_ref()).cloned(),
            dirty,
            missing: listed.is_some_and(|tree| tree.missing),
            has_activity: listed.is_some_and(|tree| tree.last_activity.is_some()),
            locked: listed.and_then(|tree| tree.locked.clone()).map(Into::into),
            main_counts: listed
                .and_then(|tree| main_counts_label(repo, tree))
                .map(Into::into),
        })
    }
}

fn upstream_fact(branch: &gitcomet_core::domain::Branch) -> UpstreamFact {
    let name = |ahead, behind| match &branch.upstream {
        Some(upstream) => UpstreamFact::Tracks {
            name: format!("{}/{}", upstream.remote, upstream.branch).into(),
            ahead,
            behind,
        },
        None => UpstreamFact::None { unpushed: 0 },
    };
    match HistoryBranchSync::of(branch) {
        HistoryBranchSync::UpstreamGone => UpstreamFact::Gone,
        HistoryBranchSync::Tracking { ahead, behind } => name(ahead, behind),
        HistoryBranchSync::Unpushed { commits } => UpstreamFact::None { unpushed: commits },
        HistoryBranchSync::Settled => name(0, 0),
    }
}

/// The details of item `row`, or `None` for a row that has none.
pub(in crate::view) fn item_details(
    repo: &RepoState,
    row: &BranchSidebarRow,
    worktree: Option<&WorktreeFacts>,
    checkouts: &WorktreeCheckouts,
) -> Option<Rc<[DetailLine]>> {
    let mut lines = Vec::new();
    match row {
        BranchSidebarRow::WorktreeItem {
            path, is_active, ..
        } => {
            let worktree = worktree?;
            if worktree.missing {
                lines.push(DetailLine::MissingFolder);
            }
            lines.push(DetailLine::Folder(path.clone()));
            if let Some(local) = worktree
                .branch
                .as_deref()
                .and_then(|name| repo.local_branch(name))
            {
                lines.push(DetailLine::Upstream(upstream_fact(local)));
            }
            if worktree.dirty {
                lines.push(DetailLine::Changes);
            }
            if let Some(counts) = &worktree.main_counts {
                lines.push(DetailLine::MainCounts(counts.clone()));
            }
            if let Some(reason) = &worktree.locked {
                lines.push(DetailLine::Locked(reason.clone()));
            }
            if worktree.has_activity {
                lines.push(DetailLine::LastActivity);
            }
            if worktree.missing {
                lines.push(DetailLine::Actions(vec![DetailAction::RemoveWorktree {
                    path: path.clone(),
                    branch: worktree.branch.as_ref().map(ToString::to_string),
                }]));
            } else if !is_active {
                lines.push(DetailLine::Actions(vec![DetailAction::OpenInNewTab(
                    path.clone(),
                )]));
            }
        }
        BranchSidebarRow::Branch {
            target: BranchMenuTarget::Local { name },
            is_head,
            ..
        } => {
            if let Some(local) = repo.local_branch(name) {
                lines.push(DetailLine::Upstream(upstream_fact(local)));
            }
            let elsewhere = checkouts.elsewhere.get(name.as_str());
            if let Some(path) = elsewhere {
                lines.push(DetailLine::CheckedOutIn(path.clone()));
            }
            match elsewhere {
                Some(path) => lines.push(DetailLine::Actions(vec![DetailAction::OpenWorktree(
                    path.clone(),
                )])),
                None if !is_head => lines.push(DetailLine::Actions(vec![DetailAction::Checkout(
                    name.to_string(),
                )])),
                None => {}
            }
        }
        BranchSidebarRow::Branch {
            target: BranchMenuTarget::Remote { remote, branch },
            is_upstream,
            ..
        } => {
            lines.push(DetailLine::Remote(remote.clone()));
            if *is_upstream && let Loadable::Ready(head) = &repo.head_branch {
                lines.push(DetailLine::TrackedBy(head.clone().into()));
            }
            lines.push(DetailLine::Actions(vec![DetailAction::CheckoutRemote {
                remote: remote.to_string(),
                branch: branch.to_string(),
            }]));
        }
        BranchSidebarRow::StashItem { stash, branch, .. } => {
            lines.push(DetailLine::Stash {
                index: stash.index,
                id: stash.key.id.clone(),
            });
            lines.extend(stash.key.created_at.map(DetailLine::Date));
            lines.push(DetailLine::MadeOn(branch.clone()));
            lines.push(DetailLine::Actions(vec![
                DetailAction::ApplyStash(stash.clone()),
                DetailAction::PopStash(stash.clone()),
            ]));
        }
        BranchSidebarRow::SubmoduleItem {
            path,
            status,
            recorded_head,
            checked_out_head,
            branch,
            nested,
            sync: _,
        } => {
            lines.push(DetailLine::SubmoduleStatus(*status));
            if recorded_head.as_ref().bytes().any(|b| b != b'0') {
                lines.push(DetailLine::Recorded(recorded_head.clone()));
            }
            if let Some(head) = checked_out_head {
                lines.push(DetailLine::CheckedOut {
                    id: head.clone(),
                    branch: branch.clone(),
                });
            }
            // As the submodule's menu offers them.
            let mut actions = Vec::new();
            if repo_open::submodule_can_open(*status) {
                actions.push(DetailAction::OpenSubmodule(repo.spec.workdir.join(path)));
            }
            match status {
                SubmoduleStatus::NotInitialized => {
                    actions.push(DetailAction::LoadSubmodule(path.clone()));
                }
                SubmoduleStatus::HeadMismatch if *nested => {
                    actions.push(DetailAction::CheckOutRecordedCommit(path.clone()));
                }
                SubmoduleStatus::HeadMismatch => {
                    actions.push(DetailAction::UpdateToRecordedCommit(path.clone()));
                }
                _ => {}
            }
            if !actions.is_empty() {
                lines.push(DetailLine::Actions(actions));
            }
        }
        BranchSidebarRow::TagItem {
            target, created, ..
        } => {
            lines.push(DetailLine::Commit(target.clone()));
            lines.extend(created.map(DetailLine::Date));
        }
        _ => return None,
    }
    Some(lines.into())
}

#[cfg(test)]
mod tests;

/// "N behind main · M ahead of main", for a linked worktree with counts.
pub(in crate::view) fn main_counts_label(
    repo: &RepoState,
    worktree: &gitcomet_core::domain::Worktree,
) -> Option<String> {
    let Loadable::Ready(worktrees) = &repo.worktrees else {
        return None;
    };
    let counts = repo
        .worktree_ops
        .main_divergence
        .as_ref()?
        .for_worktree(worktrees, worktree)?;
    let main = worktrees.first()?.branch.as_deref().unwrap_or("main");
    Some(match (counts.behind, counts.ahead) {
        (0, 0) => format!("Same as {main}"),
        (behind, 0) => format!("{behind} behind {main}"),
        (0, ahead) => format!("{ahead} ahead of {main}"),
        (behind, ahead) => format!("{behind} behind {main} · {ahead} ahead of {main}"),
    })
}

pub(in crate::view) const MAIN_COUNTS_TOOLTIP: &str =
    "Commits compared with the main worktree's branch, not with this branch's upstream.";
