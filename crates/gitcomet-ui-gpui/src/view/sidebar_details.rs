//! An item row's details, opened under it by a click. Each detail is one line
//! of fixed height, and every line comes from repository state already in
//! memory, so a details row's height is known when the rows are built.

use super::branch_sidebar::{BranchMenuTarget, BranchSidebarRow};
use super::caches::{BranchSidebarFingerprint, HistoryBranchSync};
use super::panels::ContextMenuAction;
use super::*;
use gitcomet_core::domain::SubmoduleStatus;
use rustc_hash::{FxHashMap, FxHasher};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// The item a details row belongs to, by what it shows, so its entry can
/// be dropped once the item is gone.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) enum DetailsOwner {
    Worktree(PathBuf),
    Branch(BranchMenuTarget),
    Stash(CommitId),
    Submodule(PathBuf),
    Tag(SharedString),
}

impl DetailsOwner {
    /// Whether the item is still in `repo`; true while its list is not loaded.
    fn exists(&self, repo: &RepoState) -> bool {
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
            Self::Stash(id) => listed(&repo.stashes, |stash| stash.id == *id),
            Self::Submodule(path) => listed(&repo.submodules, |module| module.path == *path),
            Self::Tag(name) => listed(&repo.tags, |tag| tag.name == name.as_ref()),
        }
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
    /// The repository data the entries were last checked against.
    pruned_at: Option<(PathBuf, BranchSidebarFingerprint)>,
}

impl OpenDetails {
    pub(in crate::view) fn input<'a>(&'a self, repo: &'a RepoState) -> DetailsInput<'a> {
        DetailsInput {
            revision: self.revision,
            rows: self.by_repo.get(&repo.spec.workdir),
        }
    }

    pub(in crate::view) fn is_open(&self, workdir: &Path, key: &str) -> bool {
        self.by_repo
            .get(workdir)
            .is_some_and(|rows| rows.contains_key(key))
    }

    /// Opens or folds the details of the row with `key`.
    pub(in crate::view) fn set(
        &mut self,
        workdir: &Path,
        key: SharedString,
        owner: DetailsOwner,
        open: bool,
    ) {
        let rows = self.by_repo.entry(workdir.to_path_buf()).or_default();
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
    pub(in crate::view) fn prune(&mut self, repo: &RepoState) {
        let checked = (
            repo.spec.workdir.clone(),
            BranchSidebarFingerprint::from_repo(repo),
        );
        if self.pruned_at.as_ref() == Some(&checked) {
            return;
        }
        self.pruned_at = Some(checked);
        let Some(rows) = self.by_repo.get_mut(&repo.spec.workdir) else {
            return;
        };
        let before = rows.len();
        rows.retain(|_, owner| owner.exists(repo));
        if rows.len() != before {
            self.revision += 1;
        }
    }

    #[cfg(test)]
    pub(in crate::view) fn open_keys(&self, workdir: &Path) -> Vec<SharedString> {
        let mut keys: Vec<_> = self
            .by_repo
            .get(workdir)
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
    pub(in crate::view) rows: Option<&'a FxHashMap<SharedString, DetailsOwner>>,
}

impl DetailsInput<'_> {
    /// What a built list with details depends on besides its rows: the open
    /// set, and a worktree's uncommitted changes while one is open.
    pub(in crate::view) fn stamp(&self, repo: &RepoState) -> (u64, u64) {
        let worktree_open = self.rows.is_some_and(|rows| {
            rows.values()
                .any(|owner| matches!(owner, DetailsOwner::Worktree(_)))
        });
        let changes = if worktree_open {
            let mut hasher = FxHasher::default();
            (
                repo.worktree_dirty_rev,
                repo.worktree_status_cache_rev(),
                repo.staged_status_cache_rev(),
            )
                .hash(&mut hasher);
            hasher.finish()
        } else {
            0
        };
        (self.revision, changes)
    }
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
    /// Uncommitted changes, by kind.
    Changes {
        modified: usize,
        added: usize,
        deleted: usize,
    },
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
    /// What the line's copy button copies, as the menus copy it.
    pub(in crate::view) fn copy_action(&self) -> Option<ContextMenuAction> {
        match self {
            Self::Folder(path) => Some(ContextMenuAction::CopyText {
                text: path.display().to_string(),
            }),
            Self::Stash { id, .. } | Self::Recorded(id) | Self::Commit(id) => {
                Some(ContextMenuAction::CopyCommitSha {
                    commit_id: id.clone(),
                })
            }
            _ => None,
        }
    }
}

/// A button on a details' action line. Each runs the action its row's menu
/// runs for the same label.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) enum DetailAction {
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
    ApplyStash(usize),
    PopStash(usize),
    /// The submodule's folder, joined to the repository's.
    OpenSubmodule(PathBuf),
    LoadSubmodule(PathBuf),
    CheckOutRecordedCommit(PathBuf),
}

impl DetailAction {
    /// The button's label: short enough that a row's buttons fit side by
    /// side in a narrow sidebar, so none is ever cut.
    pub(in crate::view) fn label(&self) -> &'static str {
        match self {
            Self::OpenInNewTab(_) => "Open in new tab",
            Self::RemoveWorktree { .. } => "Remove worktree…",
            Self::Checkout(_) => "Checkout",
            Self::OpenWorktree(_) => "Open worktree",
            Self::CheckoutRemote { .. } => "Checkout…",
            Self::ApplyStash(_) => "Apply",
            Self::PopStash(_) => "Pop",
            Self::OpenSubmodule(_) => "Open",
            Self::LoadSubmodule(_) => "Load",
            Self::CheckOutRecordedCommit(_) => "Use recorded",
        }
    }

    /// The label of the row's menu entry that runs the same command, which
    /// the button's tooltip shows.
    pub(in crate::view) fn menu_label(&self) -> &'static str {
        match self {
            Self::RemoveWorktree { .. } => "Remove worktree",
            Self::CheckoutRemote { .. } => "Checkout",
            Self::ApplyStash(_) => "Apply stash",
            Self::PopStash(_) => "Pop stash",
            Self::OpenSubmodule(_) => "Open submodule",
            Self::LoadSubmodule(_) => "Load submodule",
            Self::CheckOutRecordedCommit(_) => "Check out recorded commit",
            other => other.label(),
        }
    }

    /// The menu entry's action, so the button and the entry run one command.
    pub(in crate::view) fn menu_action(&self, repo_id: RepoId) -> ContextMenuAction {
        match self.clone() {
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
            Self::ApplyStash(index) => ContextMenuAction::ApplyStash { repo_id, index },
            Self::PopStash(index) => ContextMenuAction::PopStash { repo_id, index },
            Self::LoadSubmodule(path) | Self::CheckOutRecordedCommit(path) => {
                ContextMenuAction::LoadSubmodule { repo_id, path }
            }
        }
    }
}

/// A worktree's uncommitted changes as (added, modified, deleted): the
/// repository's own status for the worktree this tab is in, the per-worktree
/// scan for a linked one. `None` while they are unknown.
pub(in crate::view) fn worktree_change_counts(
    repo: &RepoState,
    path: &Path,
) -> Option<(usize, usize, usize)> {
    if path == repo.spec.workdir {
        let count = |entries: Option<&[gitcomet_core::domain::FileStatus]>| {
            entries.map_or((0, 0, 0), gitcomet_core::domain::count_file_statuses)
        };
        if repo.worktree_status_entries().is_none() && repo.staged_status_entries().is_none() {
            return None;
        }
        let (unstaged, staged) = (
            count(repo.worktree_status_entries()),
            count(repo.staged_status_entries()),
        );
        return Some((
            unstaged.0 + staged.0,
            unstaged.1 + staged.1,
            unstaged.2 + staged.2,
        ));
    }
    repo.worktree_dirty
        .ready()?
        .iter()
        .find(|summary| summary.path == path)
        .map(|summary| (summary.added, summary.modified, summary.deleted))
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

fn local_branch<'a>(repo: &'a RepoState, name: &str) -> Option<&'a gitcomet_core::domain::Branch> {
    repo.branches
        .ready()?
        .iter()
        .find(|branch| branch.name == name)
}

/// The details of item `row`, or `None` for a row that has none.
pub(in crate::view) fn item_details(
    repo: &RepoState,
    row: &BranchSidebarRow,
) -> Option<Rc<[DetailLine]>> {
    let mut lines = Vec::new();
    match row {
        BranchSidebarRow::WorktreeItem {
            path,
            branch,
            detached,
            is_active,
        } => {
            let listed = repo
                .worktrees
                .ready()
                .and_then(|trees| trees.iter().find(|tree| tree.path == *path));
            let missing = listed.is_some_and(|tree| tree.missing);
            if missing {
                lines.push(DetailLine::MissingFolder);
            }
            lines.push(DetailLine::Folder(path.clone()));
            if let Some(local) = branch
                .as_deref()
                .filter(|_| !detached)
                .and_then(|name| local_branch(repo, name))
            {
                lines.push(DetailLine::Upstream(upstream_fact(local)));
            }
            if let Some((added, modified, deleted)) = worktree_change_counts(repo, path)
                && added + modified + deleted > 0
            {
                lines.push(DetailLine::Changes {
                    modified,
                    added,
                    deleted,
                });
            }
            if missing {
                lines.push(DetailLine::Actions(vec![DetailAction::RemoveWorktree {
                    path: path.clone(),
                    branch: branch.as_ref().map(ToString::to_string),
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
            if let Some(local) = local_branch(repo, name) {
                lines.push(DetailLine::Upstream(upstream_fact(local)));
            }
            let elsewhere = crate::view::rows::branch_held_elsewhere(repo, name);
            if let Some(path) = &elsewhere {
                lines.push(DetailLine::CheckedOutIn(path.clone()));
            }
            match elsewhere {
                Some(path) => {
                    lines.push(DetailLine::Actions(vec![DetailAction::OpenWorktree(path)]))
                }
                None if !is_head => lines.push(DetailLine::Actions(vec![DetailAction::Checkout(
                    name.clone(),
                )])),
                None => {}
            }
        }
        BranchSidebarRow::Branch {
            target: BranchMenuTarget::Remote { remote, branch },
            is_upstream,
            ..
        } => {
            lines.push(DetailLine::Remote(remote.clone().into()));
            if *is_upstream && let Loadable::Ready(head) = &repo.head_branch {
                lines.push(DetailLine::TrackedBy(head.clone().into()));
            }
            lines.push(DetailLine::Actions(vec![DetailAction::CheckoutRemote {
                remote: remote.clone(),
                branch: branch.clone(),
            }]));
        }
        BranchSidebarRow::StashItem {
            id,
            index,
            branch,
            created_at,
            ..
        } => {
            lines.push(DetailLine::Stash {
                index: *index,
                id: id.clone(),
            });
            lines.extend(created_at.map(DetailLine::Date));
            lines.push(DetailLine::MadeOn(branch.clone()));
            lines.push(DetailLine::Actions(vec![
                DetailAction::ApplyStash(*index),
                DetailAction::PopStash(*index),
            ]));
        }
        BranchSidebarRow::SubmoduleItem {
            path,
            status,
            recorded_head,
            checked_out_head,
            branch,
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
            if !matches!(
                status,
                SubmoduleStatus::NotInitialized
                    | SubmoduleStatus::MergeConflict
                    | SubmoduleStatus::MissingMapping
            ) {
                actions.push(DetailAction::OpenSubmodule(repo.spec.workdir.join(path)));
            }
            match status {
                SubmoduleStatus::NotInitialized => {
                    actions.push(DetailAction::LoadSubmodule(path.clone()));
                }
                SubmoduleStatus::HeadMismatch => {
                    actions.push(DetailAction::CheckOutRecordedCommit(path.clone()));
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
