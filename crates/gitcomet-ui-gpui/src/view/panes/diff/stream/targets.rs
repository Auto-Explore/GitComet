//! The files a diff stream shows, in the order their list draws them.

use crate::view::{ChangeTrackingView, StatusSection, StatusSectionEntries};
use gitcomet_core::domain::DiffTarget;
use gitcomet_state::model::{RepoState, StreamScope};
use std::path::PathBuf;
use std::sync::Arc;

/// The list a stream walks: one status section, or a commit's or a
/// comparison's files.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(in crate::view) enum StreamList {
    Status(StatusSection),
    Files { range: bool },
}

/// One file of the stream.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::view) struct StreamEntry {
    pub key: PathBuf,
    pub target: DiffTarget,
    /// How the file changed, for its heading's icon.
    pub kind: gitcomet_core::domain::FileStatusKind,
    pub is_submodule: bool,
    /// Its added and removed lines, when its list has them.
    pub stats: Option<gitcomet_core::domain::LineStats>,
    pub body: StreamBody,
}

/// What a file's section draws.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum StreamBody {
    Diff,
    /// A conflicted file: resolved in the merge tool, not read as a diff.
    Conflict,
    /// A submodule: its summary is the single-file view's.
    Submodule,
    /// A diff too long to load unasked.
    Deferred,
}

impl StreamEntry {
    pub(super) fn of_change(
        change: &gitcomet_core::domain::CommitFileChange,
        target: DiffTarget,
        summarizes_submodules: bool,
    ) -> Self {
        Self {
            key: change.path.clone(),
            target,
            kind: change.kind,
            is_submodule: change.is_submodule,
            stats: Some(change.line_stats),
            body: stream_body(
                change.kind,
                Some(&change.line_stats),
                summarizes_submodules && change.is_submodule,
            ),
        }
    }

    pub(super) fn selection_target(&self) -> Option<&DiffTarget> {
        match self.body {
            StreamBody::Diff | StreamBody::Deferred => Some(&self.target),
            StreamBody::Conflict | StreamBody::Submodule => None,
        }
    }
}

/// Changed lines past which a file's diff waits to be asked for. A diff
/// this long is rarely read line by line, and its rows would be most of
/// the stream.
pub(in crate::view) const STREAM_DEFERRED_CHANGED_LINES: u32 = 5_000;

pub(super) fn changed_lines(stats: Option<&gitcomet_core::domain::LineStats>) -> u32 {
    stats.map_or(0, |stats| {
        stats
            .additions
            .unwrap_or(0)
            .saturating_add(stats.deletions.unwrap_or(0))
    })
}

/// The body for a file of `kind` with `stats`; `submodule` when the store
/// summarizes it instead of reading a diff.
pub(in crate::view) fn stream_body(
    kind: gitcomet_core::domain::FileStatusKind,
    stats: Option<&gitcomet_core::domain::LineStats>,
    submodule: bool,
) -> StreamBody {
    if kind == gitcomet_core::domain::FileStatusKind::Conflicted {
        return StreamBody::Conflict;
    }
    if submodule {
        return StreamBody::Submodule;
    }
    if changed_lines(stats) > STREAM_DEFERRED_CHANGED_LINES {
        StreamBody::Deferred
    } else {
        StreamBody::Diff
    }
}

/// The list `selected` sits in within `scope`: its status section as the
/// change-tracking `view` splits them, or the scope's file list.
pub(in crate::view) fn stream_list(
    repo: &RepoState,
    scope: &StreamScope,
    selected: &DiffTarget,
    view: ChangeTrackingView,
) -> Option<StreamList> {
    match scope {
        StreamScope::Worktree { area } => {
            let path = selected.file_path()?;
            StatusSection::for_path(repo, path, *area, view).map(StreamList::Status)
        }
        StreamScope::Commit { .. } => Some(StreamList::Files { range: false }),
        StreamScope::Range { .. } => Some(StreamList::Files { range: true }),
    }
}

/// The list a stream over `scope` walks when no selected file says which:
/// the scope's file list, or its status section as `view` draws it. Split
/// from the untracked files, the tracked changes are the unstaged list.
pub(in crate::view) fn default_stream_list(
    scope: &StreamScope,
    view: ChangeTrackingView,
) -> StreamList {
    use gitcomet_core::domain::DiffArea;
    match scope {
        StreamScope::Worktree {
            area: DiffArea::Staged,
        } => StreamList::Status(StatusSection::Staged),
        StreamScope::Worktree {
            area: DiffArea::Unstaged,
        } => StreamList::Status(match view {
            ChangeTrackingView::Combined => StatusSection::CombinedUnstaged,
            ChangeTrackingView::SplitUntracked => StatusSection::Unstaged,
        }),
        StreamScope::Commit { .. } => StreamList::Files { range: false },
        StreamScope::Range { .. } => StreamList::Files { range: true },
    }
}

/// `list`'s files in `scope`, in `order` (indexes into the list's source
/// entries as the details pane draws them), or in source order without one.
/// `None` while the list is not there to read: a status still loading, or a
/// commit's details or a comparison's files not loaded for this scope.
pub(in crate::view) fn stream_entries(
    repo: &RepoState,
    scope: &StreamScope,
    list: StreamList,
    order: Option<Arc<[usize]>>,
) -> Option<Vec<StreamEntry>> {
    match (scope, list) {
        (StreamScope::Worktree { area }, StreamList::Status(section)) => {
            let entries = match order {
                Some(order) => StatusSectionEntries::from_repo_with_order(repo, section, order),
                None => StatusSectionEntries::from_repo(repo, section),
            }?;
            let stats = repo.line_stats_for_area(*area);
            Some(
                entries
                    .iter()
                    .map(|entry| {
                        let stats = stats.and_then(|stats| stats.get(&entry.path)).copied();
                        let target = DiffTarget::working_tree(entry.path.clone(), *area);
                        let submodule = repo.status_shows_submodule_summary(entry);
                        StreamEntry {
                            key: entry.path.clone(),
                            target,
                            kind: entry.kind,
                            is_submodule: submodule,
                            stats,
                            body: stream_body(entry.kind, stats.as_ref(), submodule),
                        }
                    })
                    .collect(),
            )
        }
        (StreamScope::Commit { commit_id }, StreamList::Files { .. }) => {
            let probe = DiffTarget::commit(commit_id.clone(), PathBuf::new());
            // A commit's submodule is summarized; a comparison's is diffed.
            listed_in_order(repo, &probe, order, true, |change| {
                DiffTarget::commit_change(commit_id.clone(), change)
            })
        }
        (StreamScope::Range { from, to }, StreamList::Files { .. }) => {
            let probe = DiffTarget::commit_range(from.clone(), to.clone(), None);
            listed_in_order(repo, &probe, order, false, |change| {
                DiffTarget::commit_range(from.clone(), to.clone(), None).for_change(change)
            })
        }
        _ => None,
    }
}

fn listed_in_order(
    repo: &RepoState,
    probe: &DiffTarget,
    order: Option<Arc<[usize]>>,
    summarizes_submodules: bool,
    target: impl Fn(&gitcomet_core::domain::CommitFileChange) -> DiffTarget,
) -> Option<Vec<StreamEntry>> {
    let files = repo.history_state.listed_files(probe)?;
    let entry = |change: &gitcomet_core::domain::CommitFileChange| {
        StreamEntry::of_change(change, target(change), summarizes_submodules)
    };
    Some(match order {
        Some(order) => order
            .iter()
            .filter_map(|ix| files.get(*ix))
            .map(entry)
            .collect(),
        None => files.iter().map(entry).collect(),
    })
}

/// What a stream's entries are read from, by identity: the same inputs give
/// the same entries, so a state that changed none of them rebuilds nothing.
/// Every read `stream_entries` makes of the repository has its field here;
/// `the_list_inputs_move_with_everything_the_entries_are_read_from` holds
/// the two together.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::view) struct ListInputs {
    /// The backing slice (status entries or listed files; `None` while it
    /// is not loaded) and the revisions its setters bump.
    files: (Option<SliceId>, [u64; 3]),
    /// The line stats map and the revisions its setter bumps.
    stats: (Option<usize>, [u64; 2]),
    /// What tells a submodule from a file: the submodule list and the
    /// paths HEAD holds as gitlinks.
    submodules: (Option<SliceId>, u64, u64),
    order: Option<Arc<[usize]>>,
}

/// Where a shared slice is and how long. It is kept beside the revisions
/// because each catches what the other misses: a slice replaced without the
/// setter that bumps its revision still moves, and a replacement that lands
/// on the old address still bumps the revision.
type SliceId = (usize, usize);

fn slice_id<T>(slice: &[T]) -> SliceId {
    (slice.as_ptr() as usize, slice.len())
}

impl ListInputs {
    pub(in crate::view) fn read(
        repo: &RepoState,
        scope: &StreamScope,
        order: Option<Arc<[usize]>>,
    ) -> Self {
        let listed = |probe: DiffTarget| repo.history_state.listed_files(&probe).map(slice_id);
        let (files, stats) = match scope {
            StreamScope::Worktree { area } => (
                (
                    repo.status_entries_for_area(*area).map(slice_id),
                    [
                        repo.status_rev,
                        repo.worktree_status_rev,
                        repo.staged_status_rev,
                    ],
                ),
                repo.line_stats_for_area(*area)
                    .map(|stats| std::ptr::from_ref(stats) as usize),
            ),
            StreamScope::Commit { commit_id } => (
                (
                    listed(DiffTarget::commit(commit_id.clone(), PathBuf::new())),
                    [repo.history_state.commit_details_rev, 0, 0],
                ),
                None,
            ),
            StreamScope::Range { from, to } => (
                (
                    listed(DiffTarget::commit_range(from.clone(), to.clone(), None)),
                    [repo.history_state.range_files_rev, 0, 0],
                ),
                None,
            ),
        };
        // No revision follows the gitlink set: its paths are folded in, in
        // any order.
        let gitlinks = repo.head_gitlink_paths.iter().fold(
            repo.head_gitlink_paths.len() as u64,
            |digest, path| {
                use std::hash::{Hash, Hasher};
                let mut hasher = rustc_hash::FxHasher::default();
                path.hash(&mut hasher);
                digest.wrapping_add(hasher.finish())
            },
        );
        let submodules = match &repo.submodules {
            gitcomet_state::model::Loadable::Ready(submodules) => Some(slice_id(submodules)),
            _ => None,
        };
        Self {
            files,
            stats: (
                stats,
                [repo.staged_line_stats_rev, repo.unstaged_line_stats_rev],
            ),
            submodules: (submodules, repo.submodules_rev, gitlinks),
            order,
        }
    }
}

#[cfg(test)]
mod tests;
