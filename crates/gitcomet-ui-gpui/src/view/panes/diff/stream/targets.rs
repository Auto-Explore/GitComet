//! The files a diff stream shows, in the order their list draws them.

use crate::view::panels::status_navigation_section;
use crate::view::{ChangeTrackingView, StatusSection, StatusSectionEntries};
use gitcomet_core::domain::DiffTarget;
use gitcomet_state::model::{RepoState, StreamScope};
use std::path::PathBuf;
use std::sync::Arc;

/// The list a stream walks: one status section, or a commit's or a
/// comparison's files.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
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
    /// A diff too long to load unasked.
    Deferred,
}

/// Changed lines past which a file's diff waits to be asked for. A diff
/// this long is rarely read line by line, and its rows would be most of
/// the stream.
pub(in crate::view) const STREAM_DEFERRED_CHANGED_LINES: u32 = 5_000;

/// The body for a file of `kind` with `stats`.
pub(in crate::view) fn stream_body(
    kind: gitcomet_core::domain::FileStatusKind,
    stats: Option<&gitcomet_core::domain::LineStats>,
) -> StreamBody {
    if kind == gitcomet_core::domain::FileStatusKind::Conflicted {
        return StreamBody::Conflict;
    }
    let changed = stats
        .map(|stats| stats.additions.unwrap_or(0) + stats.deletions.unwrap_or(0))
        .unwrap_or(0);
    if changed > STREAM_DEFERRED_CHANGED_LINES {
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
            status_navigation_section(repo, path, *area, view).map(StreamList::Status)
        }
        StreamScope::Commit { .. } => Some(StreamList::Files { range: false }),
        StreamScope::Range { .. } => Some(StreamList::Files { range: true }),
    }
}

/// `list`'s files in `scope`, in `order` (indexes into the list's source
/// entries as the details pane draws them), or in source order without one.
pub(in crate::view) fn stream_entries(
    repo: &RepoState,
    scope: &StreamScope,
    list: StreamList,
    order: Option<Arc<[usize]>>,
) -> Vec<StreamEntry> {
    match (scope, list) {
        (StreamScope::Worktree { area }, StreamList::Status(section)) => {
            let entries = match order {
                Some(order) => StatusSectionEntries::from_repo_with_order(repo, section, order),
                None => StatusSectionEntries::from_repo(repo, section),
            };
            let stats = repo.line_stats_for_area(*area);
            entries
                .map(|entries| {
                    entries
                        .iter()
                        .map(|entry| {
                            let stats = stats.and_then(|stats| stats.get(&entry.path)).copied();
                            StreamEntry {
                                key: entry.path.clone(),
                                target: DiffTarget::working_tree(entry.path.clone(), *area),
                                kind: entry.kind,
                                stats,
                                body: stream_body(entry.kind, stats.as_ref()),
                            }
                        })
                        .collect()
                })
                .unwrap_or_default()
        }
        (StreamScope::Commit { commit_id }, StreamList::Files { .. }) => {
            let probe = DiffTarget::commit(commit_id.clone(), PathBuf::new());
            listed_in_order(repo, &probe, order, |change| {
                DiffTarget::commit_change(commit_id.clone(), change)
            })
        }
        (StreamScope::Range { from, to }, StreamList::Files { .. }) => {
            let probe = DiffTarget::commit_range(from.clone(), to.clone(), None);
            listed_in_order(repo, &probe, order, |change| {
                DiffTarget::commit_range(from.clone(), to.clone(), None).for_change(change)
            })
        }
        _ => Vec::new(),
    }
}

fn listed_in_order(
    repo: &RepoState,
    probe: &DiffTarget,
    order: Option<Arc<[usize]>>,
    target: impl Fn(&gitcomet_core::domain::CommitFileChange) -> DiffTarget,
) -> Vec<StreamEntry> {
    let Some(files) = repo.history_state.listed_files(probe) else {
        return Vec::new();
    };
    let entry = |change: &gitcomet_core::domain::CommitFileChange| StreamEntry {
        key: change.path.clone(),
        target: target(change),
        kind: change.kind,
        stats: Some(change.line_stats),
        body: stream_body(change.kind, Some(&change.line_stats)),
    };
    match order {
        Some(order) => order
            .iter()
            .filter_map(|ix| files.get(*ix))
            .map(entry)
            .collect(),
        None => files.iter().map(entry).collect(),
    }
}

#[cfg(test)]
mod tests;
