//! The submodule list's sync facts against the parent's status. Changes
//! inside a submodule come from the status, which already looked inside it;
//! a checkout that moved re-reads the list for how far it moved.

use crate::model::{LoadKind, Loadable, RepoState};
use crate::msg::Effect;
use gitcomet_core::domain::{FileStatus, FileStatusKind, SubmoduleChanges};
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::Path;

/// Whether the worktree status shows a loaded first-level submodule whose
/// checkout moved, or a modified one whose changes Git did not say.
pub(super) fn status_shows_moved_checkout(repo: &RepoState) -> bool {
    let (Loadable::Ready(submodules), Some(entries)) =
        (&repo.submodules, repo.worktree_status_entries())
    else {
        return false;
    };
    let first_level: FxHashSet<&Path> = submodules
        .iter()
        .filter(|submodule| !submodule.nested && submodule.checked_out_head.is_some())
        .map(|submodule| submodule.path.as_path())
        .collect();
    !first_level.is_empty()
        && entries
            .iter()
            .any(|entry| first_level.contains(entry.path.as_path()) && may_have_moved(entry))
}

/// A conflicted, deleted or new gitlink has no checkout drift to read.
fn may_have_moved(entry: &FileStatus) -> bool {
    match entry.submodule {
        Some(changes) => changes.commit_changed,
        None => entry.kind == FileStatusKind::Modified,
    }
}

/// After a status that loaded: takes the inner changes from it, and re-reads
/// the list when a checkout moved now or had moved before, since a move
/// changes the drift and a move back clears it. Only drift costs a list read.
pub(super) fn status_refreshed(
    repo: &mut RepoState,
    moved_before: bool,
    effects: &mut Vec<Effect>,
) {
    apply_inner_changes(repo);
    if (moved_before || status_shows_moved_checkout(repo))
        && repo.loads_in_flight.request(LoadKind::Submodules)
    {
        effects.push(Effect::LoadSubmodules { repo_id: repo.id });
    }
}

/// Sets each loaded first-level row's inner changes from the worktree status.
pub(super) fn apply_inner_changes(repo: &mut RepoState) {
    let Loadable::Ready(submodules) = &repo.submodules else {
        return;
    };
    let changes: FxHashMap<&Path, SubmoduleChanges> = repo
        .worktree_status_entries()
        .unwrap_or_default()
        .iter()
        .filter_map(|entry| Some((entry.path.as_path(), entry.submodule?)))
        .collect();
    let has_inner_changes = |path: &Path| {
        changes
            .get(path)
            .is_some_and(|changes| changes.tracked_changes)
    };
    let stale = submodules.iter().any(|submodule| {
        submodule
            .sync
            .is_some_and(|sync| sync.has_inner_changes != has_inner_changes(&submodule.path))
    });
    if !stale {
        return;
    }
    let mut updated = submodules.as_ref().clone();
    for submodule in &mut updated {
        let inner = has_inner_changes(&submodule.path);
        if let Some(sync) = submodule.sync.as_mut() {
            sync.has_inner_changes = inner;
        }
    }
    repo.set_submodules(Loadable::Ready(updated));
}
