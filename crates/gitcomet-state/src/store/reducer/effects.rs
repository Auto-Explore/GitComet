use super::util::{
    EffectAccumulator, apply_selected_diff_load_plan_state, diff_reload_effects, error_loadable,
    push_diagnostic, push_notification, selected_diff_load_plan,
};
use crate::model::{
    AppNotificationKind, AppState, CommitMultiSelection, ComparisonSource, ConflictFileLoadMode,
    DiagnosticKind, DiffFollowTarget, FileBrowserSettings, ForeignDiffOrigin, LoadKind, Loadable,
    PendingFileBrowserReopen, RangeSelection, RepoId, RepoState, SelectedWorkingTree,
    SidebarDataRequest, SidebarMode, WorktreeDirtyScope,
};
use crate::msg::{CommitSelectMode, Effect, WorktreeListRead};
use crate::msg::{ReferenceEffect, RepoCommandEffect, StatusEffect};
use crate::store::reducer::prepared::ReducerInputs;
use gitcomet_core::domain::{
    Branch, Commit, CommitDetails, CommitId, CommitSignature, FileEntry, FileSource,
    FileStatusKind, RecentCommitMessage, RefMetadata, ReflogEntry, Remote, RemoteBranch, RemoteTag,
    RepoStatus, Submodule, Tag, UpstreamDivergence, Worktree, empty_tree_id_like, is_empty_tree_id,
};
use gitcomet_core::error::Error;
use gitcomet_core::services::{InteractiveRebaseAction, InteractiveRebaseEntry};
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::PathBuf;
use std::sync::Arc;

pub(super) fn blame_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    path: PathBuf,
    source: gitcomet_core::domain::BlameSource,
    result: std::result::Result<Vec<gitcomet_core::services::BlameLine>, Error>,
) -> Vec<Effect> {
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id)
        && repo_state.diff_state.blame_path.as_ref() == Some(&path)
        && repo_state.diff_state.blame_source.as_ref() == Some(&source)
    {
        let retained = repo_state.diff_state.retained_blame_while_loading.take();
        repo_state.diff_state.blame = match result {
            // Reuse the retained allocation when the reload produced identical
            // annotations, so the view's `Arc`-identity fingerprints and the
            // memoized blame time range stay valid and nothing repaints.
            Ok(v) => Loadable::Ready(match retained {
                Some(prev) if *prev == v => prev,
                _ => Arc::new(v),
            }),
            Err(e) => error_loadable(inputs, repo_state, &e),
        };
    }
    Vec::new()
}

pub(super) fn worktrees_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    read: WorktreeListRead,
    result: std::result::Result<Arc<Vec<Worktree>>, Error>,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        if read.seq > repo_state.worktrees_read_seq {
            match result {
                Ok(worktrees) => {
                    repo_state.worktrees_read_seq = read.seq;
                    repo_state.set_worktrees_shared(Loadable::Ready(worktrees));
                }
                Err(e) => {
                    // Only explicit loads publish errors. Cancelled replies are
                    // suppressed by the worker's repo-load guard.
                    let failed = error_loadable(inputs, repo_state, &e);
                    // An unavailable listing is not evidence that the worktrees
                    // disappeared. Keep rows and badges until a read succeeds.
                    if !matches!(repo_state.worktrees, Loadable::Ready(_)) {
                        repo_state.set_worktrees(failed);
                    }
                }
            }
        }
        // A scan observation cannot finish a concurrent explicit list load.
        // A stale explicit reply still has to release its own lane.
        if read.completes_load && repo_state.loads_in_flight.finish(LoadKind::Worktrees) {
            effects.push(Effect::LoadWorktrees { repo_id });
        }
    }
    effects
}

fn apply_worktree_scan(
    repo: &mut RepoState,
    scope: &WorktreeDirtyScope,
    scan: crate::model::WorktreeDirtyScan,
) {
    let crate::model::WorktreeDirtyScan {
        mut dirty,
        mut unknown,
    } = scan;
    // A targeted read can say nothing about another checkout.
    let full = matches!(scope, WorktreeDirtyScope::All);
    if !full {
        unknown.extend(
            repo.worktree_status_unknown
                .iter()
                .filter(|path| !scope.includes(path))
                .cloned(),
        );
    }
    if (!full || !unknown.is_empty())
        && let Loadable::Ready(previous) = &repo.worktree_dirty
    {
        if full {
            dirty.extend(
                previous
                    .iter()
                    .filter(|row| unknown.contains(&row.path))
                    .cloned(),
            );
        } else {
            // Preserve the order of existing rows, appending only new changes.
            let mut merged = Vec::with_capacity(previous.len());
            for row in previous.iter() {
                if !scope.includes(&row.path) || unknown.contains(&row.path) {
                    merged.push(row.clone());
                } else if let Some(ix) = dirty.iter().position(|new| new.path == row.path) {
                    merged.push(dirty.remove(ix));
                }
            }
            merged.extend(dirty);
            dirty = merged;
        }
    }
    // A reply may belong to a selection that has since moved.
    for row in &mut dirty {
        if repo.history_state.worktree_selection.as_ref() != Some(&row.path) {
            row.staged.clear();
            row.unstaged.clear();
            row.line_stats = Default::default();
        }
    }
    repo.set_worktree_observations(Loadable::Ready(Arc::new(dirty)), unknown);
}

fn worktree_scan_failed(repo: &mut RepoState, scope: &WorktreeDirtyScope, error: Error) {
    let cancelled = matches!(error.kind(), gitcomet_core::error::ErrorKind::Cancelled);
    if let Loadable::Ready(previous) = &repo.worktree_dirty {
        // Cancellation supersedes a request. Only an observed failure changes
        // the availability of the last known rows.
        if !cancelled {
            let mut unknown = (*repo.worktree_status_unknown).clone();
            unknown.extend(
                previous
                    .iter()
                    .filter(|row| scope.includes(&row.path))
                    .map(|row| row.path.clone()),
            );
            repo.set_worktree_observations(repo.worktree_dirty.clone(), unknown);
        }
    } else {
        repo.set_worktree_dirty(if cancelled {
            Loadable::NotLoaded
        } else {
            Loadable::Error(error.to_string())
        });
    }
}

pub(super) fn worktree_dirty_loaded(
    state: &mut AppState,
    repo_id: RepoId,
    scope: WorktreeDirtyScope,
    result: std::result::Result<crate::model::WorktreeDirtyScan, Error>,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    let mut inline_refresh = None;
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        let selected = repo_state.history_state.worktree_selection.clone();
        let was_unknown = selected
            .as_ref()
            .is_some_and(|path| repo_state.worktree_status_unknown.contains(path));
        let succeeded = result.is_ok();
        match result {
            Ok(scan) => apply_worktree_scan(repo_state, &scope, scan),
            Err(error) => worktree_scan_failed(repo_state, &scope, error),
        }
        let unknown = &repo_state.worktree_status_unknown;
        let unavailable = selected.as_ref().is_some_and(|path| unknown.contains(path));
        let selected_gone = succeeded
            && !unavailable
            && selected.as_ref().is_some_and(|path| {
                scope.includes(path)
                    && repo_state
                        .worktree_dirty
                        .ready()
                        .is_some_and(|rows| !rows.iter().any(|row| row.path == *path))
            });
        if selected_gone {
            repo_state.set_worktree_selection(None);
        }
        if succeeded
            && !unavailable
            && !selected_gone
            && repo_state
                .diff_state
                .inline_submodule_diff
                .as_ref()
                .is_some_and(|inline| scope.includes(&inline.submodule_repo_path))
        {
            inline_refresh = refresh_worktree_inline_diff_entries(repo_state);
        }
        let pending = repo_state.loads_in_flight.finish_worktree_dirty();
        let retry = selected.filter(|path| {
            unavailable
                && !was_unknown
                && pending.as_ref().is_none_or(|scope| !scope.includes(path))
        });
        if let Some(scope) = pending {
            // Rebuilt rather than repeated: the selection may have moved while
            // the finished scan was running, and the repeat should carry the
            // file lists of whatever is selected now.
            let scope = if matches!(repo_state.worktree_dirty, Loadable::Ready(_)) {
                scope
            } else {
                // A failed initial scan left no complete snapshot to merge into.
                WorktreeDirtyScope::All
            };
            effects.push(worktree_dirty_effect(repo_state, scope));
        }
        // Retry the first unavailable read for the selected checkout. Further
        // attempts wait for normal watcher, activation or manual refresh triggers.
        if let Some(path) = retry {
            effects.extend(request_worktree_dirty_path_effect(repo_state, path));
        }
        // Recover a missing requested list independently of scan replays.
        append_ensure_worktrees_effect(repo_state, &mut effects);
    }
    // Outside the borrow above.
    match inline_refresh {
        // The file changed sides (staged <-> unstaged): a different target, so
        // the pane must drop what it is showing and load the new one.
        Some(WorktreeInlineRefresh::Reselect(ix)) => {
            effects.extend(super::diff_selection::select_inline_submodule_diff(
                state, repo_id, ix,
            ));
        }
        // The target did not move, but this scan is the only notice we get that
        // the file behind it may have been edited -- nothing else invalidates a
        // linked worktree's patch.
        Some(WorktreeInlineRefresh::Reload) => {
            effects.extend(
                super::diff_selection::refresh_inline_submodule_selected_diff(state, repo_id),
            );
        }
        None => {}
    }
    effects
}

/// What a landed scan asks of the linked-worktree diff that is open over it.
enum WorktreeInlineRefresh {
    /// The selected file now sits at another index, under another target.
    Reselect(usize),
    /// The selected row still points at the same target; only its contents can
    /// have moved.
    Reload,
}

/// Re-resolves an open linked-worktree inline diff against a scan that has just
/// landed.
///
/// The entry list is a snapshot of the worktree's changed files taken when a row
/// was clicked, while the rows themselves are rebuilt from every scan. Left
/// alone, a rescan that adds or removes a file shifts the row indices out from
/// under `selected_ix`: the pane highlights whichever file now sits at that
/// index, and steps to neighbours that may no longer be changed at all. Submodule
/// inline diffs need none of this -- their entries come from a fixed commit.
///
/// Returns what the caller should do with the diff once the borrow ends. `None`
/// when there is nothing open to refresh -- and when the file the diff shows is
/// no longer changed, in which case the diff is closed outright, the same way a
/// vanished row retires one.
fn refresh_worktree_inline_diff_entries(
    repo_state: &mut RepoState,
) -> Option<WorktreeInlineRefresh> {
    let (entries, selected, origin) = {
        let inline = repo_state.diff_state.inline_submodule_diff.as_ref()?;
        if !matches!(inline.origin, ForeignDiffOrigin::Worktree { .. }) {
            return None;
        }
        let Loadable::Ready(dirty) = &repo_state.worktree_dirty else {
            return None;
        };
        let summary = dirty
            .iter()
            .find(|summary| summary.path == inline.submodule_repo_path)?;
        let entries = crate::model::worktree_inline_diff_entries(summary);
        let selected = inline.entries.get(inline.selected_ix).and_then(|shown| {
            // Matched on the whole target, not the path: a file that is staged
            // *and* modified again appears twice, once per half, and a path-only
            // match always resolves to the staged copy -- so the pane silently
            // swapped sides under anyone reading the unstaged one.
            entries
                .iter()
                .position(|entry| entry.target == shown.target)
                // Only once the exact target is gone does the same path in the
                // other half become the best answer: staging what is on screen
                // retires its unstaged entry, and following the file there beats
                // closing the diff.
                .or_else(|| entries.iter().position(|entry| entry.path == shown.path))
        });
        // The chip labelling the diff reads `origin`, which was captured when the
        // row was clicked. A checkout in that worktree moves the branch under it.
        let origin = ForeignDiffOrigin::Worktree {
            branch: summary.branch.clone(),
            detached: summary.detached,
        };
        (entries, selected, origin)
    };

    let Some(selected) = selected else {
        repo_state.diff_state.inline_submodule_diff = None;
        repo_state.bump_diff_state_rev();
        return None;
    };

    let inline = repo_state.diff_state.inline_submodule_diff.as_mut()?;
    let target_moved = entries[selected].target != inline.target;
    let changed = entries[..] != inline.entries[..]
        || selected != inline.selected_ix
        || origin != inline.origin;
    // Only a real change replaces the list: a rescan lands on a timer, and
    // re-wrapping an identical one allocates an entry per changed file.
    if changed {
        inline.entries = entries.into();
        inline.selected_ix = selected;
        inline.origin = origin;
        repo_state.bump_diff_state_rev();
    }
    Some(if target_moved {
        WorktreeInlineRefresh::Reselect(selected)
    } else {
        WorktreeInlineRefresh::Reload
    })
}

pub(super) fn ref_metadata_loaded(
    state: &mut AppState,
    repo_id: RepoId,
    result: std::result::Result<Arc<FxHashMap<String, RefMetadata>>, Error>,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        let ref_metadata = match result {
            Ok(metadata) => Loadable::Ready(metadata),
            // A backend that does not implement this will never implement it,
            // so latch an empty map rather than `Error` — callers retry on
            // `Error`, which would re-schedule a doomed load on every open.
            Err(e) if matches!(e.kind(), gitcomet_core::error::ErrorKind::Unsupported(_)) => {
                Loadable::Ready(Arc::new(FxHashMap::default()))
            }
            // Deliberately no diagnostic: this data only decorates picker rows,
            // which fall back to name-only. A transient failure must not raise
            // an error banner on every picker open.
            Err(e) => Loadable::Error(e.to_string()),
        };
        repo_state.set_ref_metadata(ref_metadata);
        if repo_state.loads_in_flight.finish(LoadKind::RefMetadata) {
            effects.push(Effect::References(ReferenceEffect::LoadRefMetadata {
                repo_id,
            }));
        }
    }
    effects
}

pub(super) fn submodules_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    result: std::result::Result<Vec<Submodule>, Error>,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        let submodules = match result {
            Ok(v) => Loadable::Ready(v),
            Err(e) => {
                if matches!(e.kind(), gitcomet_core::error::ErrorKind::Cancelled) {
                    Loadable::NotLoaded
                } else {
                    error_loadable(inputs, repo_state, &e)
                }
            }
        };
        repo_state.set_submodules(submodules);
        super::submodule_status::apply_inner_changes(repo_state);
        if repo_state.loads_in_flight.finish(LoadKind::Submodules) {
            effects.push(Effect::LoadSubmodules { repo_id });
        }
    }
    effects
}

pub(super) fn select_commit(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    commit_id: CommitId,
) -> Vec<Effect> {
    select_commit_multi(
        inputs,
        state,
        repo_id,
        commit_id,
        CommitSelectMode::Single,
        None,
        None,
    )
}

/// Selects the commit as [`select_commit`] does, and opens the first file it
/// changed inside `folder` rather than the one shown before.
pub(super) fn show_folder_changes(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    commit_id: CommitId,
    folder: PathBuf,
) -> Vec<Effect> {
    let Some(repo) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    let (selection, focus) = CommitMultiSelection::default().select(
        commit_id.clone(),
        CommitSelectMode::Single,
        None,
        None,
        repo.history_state.log_rev,
    );
    let before = repo.main_view_snapshot();
    let owed = super::diff_follow::folder_follow_owes_step(repo, &commit_id);
    let target = DiffFollowTarget::InFolder {
        folder,
        owes_step: false,
    };
    let effects = apply_history_selection(inputs, state, repo_id, selection, focus, target);
    if let Some(repo) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        let unmoved = repo.main_view_snapshot_matches(&before);
        super::diff_follow::set_owes_step(repo, owed.unwrap_or(unmoved));
    }
    effects
}

pub(super) fn select_commit_multi(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    commit_id: CommitId,
    mode: CommitSelectMode,
    clicked_index: Option<usize>,
    visible_order: Option<Vec<CommitId>>,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };

    let current = repo_state.history_state.multi_selection.clone();
    let current = match mode {
        CommitSelectMode::Toggle => current.seeded(repo_state.shown_working_tree_selection()),
        CommitSelectMode::Single
        | CommitSelectMode::Range
        | CommitSelectMode::PreserveIfSelected => current,
    };
    let (sel, focus) = current.select(
        commit_id,
        mode,
        clicked_index,
        visible_order,
        repo_state.history_state.log_rev,
    );
    apply_history_selection(
        inputs,
        state,
        repo_id,
        sel,
        focus,
        DiffFollowTarget::SameFile,
    )
}

pub(super) fn toggle_history_working_tree(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    tree: SelectedWorkingTree,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    let history = &repo_state.history_state;
    let sel = history
        .multi_selection
        .clone()
        .seeded(repo_state.shown_working_tree_selection())
        .toggle_working_tree(tree);
    let focus = history
        .selected_commit
        .clone()
        .filter(|id| sel.contains(id))
        .or_else(|| sel.commits.last().cloned());
    apply_history_selection(
        inputs,
        state,
        repo_id,
        sel,
        focus,
        DiffFollowTarget::SameFile,
    )
}

fn apply_history_selection(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    sel: CommitMultiSelection,
    focus: Option<CommitId>,
    follow: DiffFollowTarget,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    let Some(focus) = focus else {
        repo_state.set_selected_commit(None);
        repo_state.set_commit_details(Loadable::NotLoaded);
        return Vec::new();
    };

    repo_state.set_commit_multi_selection(sel);

    // Two or more rows enter "compare" mode (see `selection_comparison`);
    // any other selection falls back to the single/multi-list behavior below.
    let comparison =
        selection_comparison(repo_state, None, &repo_state.history_state.multi_selection);

    let mut effects = match comparison {
        Some(comparison) => {
            // Keep the focused commit selected (selection-derived UI stays
            // coherent) but don't load its details — the comparison view takes
            // over the details pane, so a single-commit detail load is wasted.
            // Leaving comparison mode is what reconciles the details pane again.
            repo_state.set_selected_commit(Some(focus));
            enter_selection_comparison(state, repo_id, comparison)
        }
        None => {
            let left_comparison = repo_state.clear_range_comparison();
            if follow != DiffFollowTarget::SameFile
                || repo_state.history_state.selected_commit.as_ref() != Some(&focus)
            {
                super::diff_follow::arm(repo_state, &focus, follow);
            }
            let mut effects = select_commit_and_load_details(repo_state, repo_id, focus);
            if left_comparison && effects.is_empty() {
                // `select_commit_and_load_details` no-ops when the focus is
                // already selected — exactly the case when collapsing a
                // comparison back to its focused commit, whose selection was
                // made without a details load. Only comparisons can leave that
                // gap, so re-selecting a commit otherwise stays a no-op.
                effects = reconcile_selected_commit_details(repo_state, repo_id);
            }
            effects.extend(super::diff_follow::settle(inputs, state, repo_id));
            effects
        }
    };
    if state.active_repo == Some(repo_id) && state.git_log_settings.verify_commit_signatures {
        let formats = state.signature_verification_formats();
        if let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) {
            effects.extend(super::util::verify_commit_signatures_effect(
                formats,
                repo,
                repo_id,
                [],
            ));
        }
    }
    effects
}

/// Open `comparison` for the multi-selection, unless it is already open: a
/// right-click keeps the selection, and its loaded comparison stays.
fn enter_selection_comparison(
    state: &mut AppState,
    repo_id: RepoId,
    SelectionComparison { from, to, source }: SelectionComparison,
) -> Vec<Effect> {
    let to_label = match &to {
        Some(to) => range_endpoint_label(to),
        None => UNCOMMITTED_CHANGES_LABEL.to_string(),
    };
    let next = RangeSelection {
        source,
        ..RangeSelection::new(from.clone(), to, range_endpoint_label(&from), to_label)
    };
    let open = state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .and_then(|repo| repo.history_state.range_selection.as_ref())
        .is_some_and(|range| range.same_comparison(&next) && range.source == source);
    if open {
        return Vec::new();
    }
    compare_range(
        state,
        repo_id,
        next.from,
        next.to,
        next.from_label,
        next.to_label,
        source,
    )
}

/// Keeps a restored selection through reloads until a listing names all of it, which
/// the loaded history may do already.
pub(super) fn hold_restored_selection(repo: &mut RepoState) {
    repo.navigation.restored_selection_rev = Some(repo.history_state.selected_commit_rev);
    if let Some(index) = repo.history_state.indexed.index.clone() {
        release_restored_selection(repo, |id| index.position(id.as_ref()).is_some());
    } else if let Loadable::Ready(page) = &repo.history_state.log {
        let page = Arc::clone(page);
        let ids: FxHashSet<&str> = page.commits.iter().map(|c| c.id.as_ref()).collect();
        release_restored_selection(repo, |id| ids.contains(id.as_ref()));
    }
}

/// Ends a restore's hold once `listed` names every selected commit: from then on a
/// listing without one means it is gone. `false` while the hold still keeps them.
fn release_restored_selection(repo: &mut RepoState, listed: impl Fn(&CommitId) -> bool) -> bool {
    if repo.navigation.restored_selection_rev != Some(repo.history_state.selected_commit_rev) {
        return true;
    }
    if !repo
        .history_state
        .multi_selection
        .commits
        .iter()
        .all(listed)
    {
        return false;
    }
    repo.navigation.restored_selection_rev = None;
    true
}

/// The multi-selection without the commits a reloaded log no longer lists.
pub(super) struct PrunedSelection {
    selection: CommitMultiSelection,
    dropped: bool,
    focus_gone: bool,
}

/// Drops the selected commits `listed` rejects. A reveal's target is exempt:
/// it is selected ahead of the page that will contain it. So is an owned
/// reword's target until its continuation settles. `None` for an empty
/// selection: an explicit comparison's, whose stray focus is left alone; and
/// for a restored selection `listed` does not name in full yet, or a previous
/// selection while the reveal is still resolving.
pub(super) fn prune_multi_selection(
    repo: &mut RepoState,
    listed: impl Fn(&CommitId) -> bool,
) -> Option<PrunedSelection> {
    if !release_restored_selection(repo, &listed)
        || repo.history_state.multi_selection.commits.is_empty()
        || (repo.history_state.reveal_target.is_some()
            && repo.history_state.reveal_target != repo.history_state.selected_commit)
    {
        return None;
    }
    let reveal = repo.history_state.reveal_target.as_ref();
    let reword = repo
        .history_state
        .selected_commit
        .as_ref()
        .filter(|id| repo.reword.retains_selected_commit(id));
    let survives = |id: &CommitId| reveal == Some(id) || reword == Some(id) || listed(id);
    let mut selection = repo.history_state.multi_selection.clone();
    let dropped = selection.commits.iter().any(|id| !survives(id));
    if dropped {
        Arc::make_mut(&mut selection.commits).retain(|id| survives(id));
    }
    if selection.commits.is_empty() {
        selection.working_tree = None;
    }
    if selection.anchor.as_ref().is_some_and(|id| !survives(id)) {
        selection.anchor = None;
    }
    // Row indices may have shifted.
    selection.anchor_index = None;
    selection.anchor_log_rev = None;
    Some(PrunedSelection {
        selection,
        dropped,
        focus_gone: repo
            .history_state
            .selected_commit
            .as_ref()
            .is_some_and(|id| !survives(id)),
    })
}

/// Applies `pruned`: the focus moves to a surviving commit, and a selection
/// comparison is re-derived from the survivors, read against `index` when the
/// reload built a new one.
pub(super) fn apply_pruned_selection(
    state: &mut AppState,
    repo_id: RepoId,
    PrunedSelection {
        selection,
        dropped,
        focus_gone,
    }: PrunedSelection,
    index: Option<&gitcomet_core::history_index::HistoryIndexHandle>,
) -> Vec<Effect> {
    let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    let refocus = focus_gone
        .then(|| selection.commits.last().cloned())
        .flatten();
    repo.set_commit_multi_selection(selection);
    let from_selection = match repo
        .history_state
        .range_selection
        .as_ref()
        .map(|r| r.source)
    {
        Some(ComparisonSource::MergedSelection | ComparisonSource::SelectedPair) | None => true,
        Some(ComparisonSource::Explicit) => false,
    };
    let mut left_comparison = false;
    if dropped && from_selection {
        if let Some(comparison) =
            selection_comparison(repo, index, &repo.history_state.multi_selection)
        {
            if let Some(commit_id) = refocus {
                repo.set_selected_commit(Some(commit_id));
            }
            return enter_selection_comparison(state, repo_id, comparison);
        }
        left_comparison = repo.clear_range_comparison();
    }
    if focus_gone {
        let Some(commit_id) = refocus else {
            repo.set_selected_commit(None);
            repo.set_commit_details(Loadable::NotLoaded);
            return Vec::new();
        };
        return select_commit_and_load_details(repo, repo_id, commit_id);
    }
    if left_comparison {
        return reconcile_selected_commit_details(repo, repo_id);
    }
    Vec::new()
}

/// Emit a details load when the loaded commit details don't describe
/// `selected_commit`. Entering comparison mode deliberately moves the selection
/// without loading details, so every path that leaves comparison mode has to
/// reconcile — otherwise the pane keeps rendering the previously loaded commit's
/// message and file list under a different commit's selection.
pub(super) fn reconcile_selected_commit_details(
    repo_state: &mut RepoState,
    repo_id: RepoId,
) -> Vec<Effect> {
    let Some(commit_id) = repo_state.history_state.selected_commit.clone() else {
        return Vec::new();
    };
    if matches!(
        &repo_state.history_state.commit_details,
        Loadable::Ready(details) if details.id == commit_id
    ) {
        return Vec::new();
    }
    repo_state.set_commit_details(Loadable::NotLoaded);
    vec![Effect::LoadCommitDetails { repo_id, commit_id }]
}

struct SelectionComparison {
    from: CommitId,
    to: Option<CommitId>,
    source: ComparisonSource,
}

const UNCOMMITTED_CHANGES_LABEL: &str = "Uncommitted changes";

/// A first-parent chain gets its merged diff: the oldest's parent (or the empty
/// tree for a root) to the newest end, which is the working tree when it is
/// selected and the chain ends at HEAD; with a gap `from..to` would add the
/// commits in between. Any other two rows compare directly, older to newer,
/// like `git diff a b`. `None` otherwise, or when a commit is not in the
/// loaded log.
fn selection_comparison(
    repo_state: &RepoState,
    index: Option<&gitcomet_core::history_index::HistoryIndexHandle>,
    selection: &CommitMultiSelection,
) -> Option<SelectionComparison> {
    if selection.row_count() < 2 {
        return None;
    }
    let shape = selection_shape(repo_state, index, &selection.commits)?;
    shape_comparison(repo_state, selection, shape)
}

fn shape_comparison(
    repo_state: &RepoState,
    selection: &CommitMultiSelection,
    SelectionShape {
        newest,
        oldest,
        oldest_parent,
        count,
        chain,
    }: SelectionShape,
) -> Option<SelectionComparison> {
    let reaches_tip = match &selection.working_tree {
        None => chain,
        Some(SelectedWorkingTree::Own) => {
            chain && repo_state.head_commit_id().as_ref() == Some(&newest)
        }
    };
    let tip = match &selection.working_tree {
        None => Some(newest),
        Some(SelectedWorkingTree::Own) => None,
    };
    if reaches_tip {
        return Some(SelectionComparison {
            from: oldest_parent.or_else(|| empty_tree_id_like(&oldest))?,
            to: tip,
            source: ComparisonSource::MergedSelection,
        });
    }
    (count + usize::from(selection.working_tree.is_some()) == 2).then_some(SelectionComparison {
        from: oldest,
        to: tip,
        source: ComparisonSource::SelectedPair,
    })
}

/// The selection resolved against the log, which lists newest first.
struct SelectionShape {
    newest: CommitId,
    oldest: CommitId,
    oldest_parent: Option<CommitId>,
    count: usize,
    /// Each selected commit is the first parent of the next newer one.
    chain: bool,
}

fn selection_shape(
    repo_state: &RepoState,
    index: Option<&gitcomet_core::history_index::HistoryIndexHandle>,
    selected: &[CommitId],
) -> Option<SelectionShape> {
    let indexed = &repo_state.history_state.indexed;
    if let Some(index) = index
        .or(indexed.displayed_index.as_ref())
        .or(indexed.range_index.as_ref())
    {
        let positions: Option<Vec<usize>> = selected
            .iter()
            .map(|id| index.position(id.as_ref()))
            .collect();
        if let Some(mut positions) = positions {
            positions.sort_unstable();
            positions.dedup();
            let parent_of = |child: usize, parent: usize| {
                index
                    .parent_id_bytes(child, 0)
                    .is_some_and(|id| Some(id) == index.id_bytes(parent))
            };
            let mut chain = positions.windows(2).all(|pair| parent_of(pair[0], pair[1]));
            // Commit-time order can list a parent above its child.
            if !chain && positions.windows(2).all(|pair| parent_of(pair[1], pair[0])) {
                positions.reverse();
                chain = true;
            }
            let oldest = *positions.last()?;
            return Some(SelectionShape {
                newest: index.commit_id(*positions.first()?)?,
                oldest: index.commit_id(oldest)?,
                oldest_parent: index.parent_commit_id(oldest, 0),
                count: positions.len(),
                chain,
            });
        }
    }
    let Loadable::Ready(page) = &repo_state.history_state.log else {
        return None;
    };
    // One pass over the page with the selection hashed, instead of a page
    // scan per selected id: a shift-click over a large selection was
    // quadratic.
    let wanted: FxHashSet<&str> = selected.iter().map(|id| id.as_ref()).collect();
    let mut found = Vec::with_capacity(wanted.len());
    for commit in &page.commits {
        if !wanted.contains(commit.id.as_ref()) {
            continue;
        }
        found.push(commit);
        if found.len() == wanted.len() {
            break;
        }
    }
    if found.len() != wanted.len() {
        return None;
    }
    let parent_of = |child: &Commit, parent: &Commit| child.parent_ids.first() == Some(&parent.id);
    let mut chain = found.windows(2).all(|pair| parent_of(pair[0], pair[1]));
    // Commit-time order can list a parent above its child.
    if !chain && found.windows(2).all(|pair| parent_of(pair[1], pair[0])) {
        found.reverse();
        chain = true;
    }
    let oldest = found.last()?;
    Some(SelectionShape {
        newest: found.first()?.id.clone(),
        oldest: oldest.id.clone(),
        oldest_parent: oldest.parent_ids.first().cloned(),
        count: found.len(),
        chain,
    })
}

/// Label for a comparison endpoint in the UI/menus: an abbreviated commit id,
/// or a name for the empty-tree base, whose sha would be meaningless on screen.
fn range_endpoint_label(id: &CommitId) -> String {
    let full = id.as_ref();
    if is_empty_tree_id(full) {
        return "start of history".to_string();
    }
    full.get(..8).unwrap_or(full).to_string()
}

/// Enter "compare two points" mode: record the ordered `from`/`to` pair and load
/// the changed-file list. A `to` of `None` compares `from` against the live
/// working tree. The diff pane is left empty (any prior selection is cleared) so
/// the comparison presents the file side-selection first — the user opens an
/// individual file's range diff by clicking it, rather than the whole range
/// patch opening automatically. Reused by multi-commit selection, the
/// mark/compare context-menu flow, and the compare-with-working-tree action.
pub(super) fn compare_range(
    state: &mut AppState,
    repo_id: RepoId,
    from: CommitId,
    to: Option<CommitId>,
    from_label: String,
    to_label: String,
    source: ComparisonSource,
) -> Vec<Effect> {
    compare_range_with_options(
        state,
        repo_id,
        from,
        to,
        from_label,
        to_label,
        Default::default(),
        source,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compare_range_with_options(
    state: &mut AppState,
    repo_id: RepoId,
    from: CommitId,
    to: Option<CommitId>,
    from_label: String,
    to_label: String,
    options: gitcomet_core::services::ComparisonOptions,
    source: ComparisonSource,
) -> Vec<Effect> {
    let load = {
        let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
            return Vec::new();
        };
        match source {
            ComparisonSource::Explicit => {
                repo_state.clear_reveal_target();
                repo_state.set_commit_multi_selection(CommitMultiSelection::default());
            }
            ComparisonSource::MergedSelection | ComparisonSource::SelectedPair => {}
        }
        repo_state.set_range_selection(Some(RangeSelection {
            options,
            source,
            ..RangeSelection::new(from.clone(), to.clone(), from_label, to_label)
        }));
        repo_state.set_range_files(Loadable::Loading);
        repo_state.begin_range_files_load()
    };

    let mut effects = super::diff_selection::clear_diff_selection(state, repo_id);
    effects.push(Effect::LoadRangeFiles {
        repo_id,
        from,
        to,
        options,
        load,
    });
    effects
}

/// Dismiss an active range comparison: clear the selection, the file list, and
/// the range diff from the diff pane, then put the details pane back on the
/// commit that stays selected.
pub(super) fn clear_comparison(state: &mut AppState, repo_id: RepoId) -> Vec<Effect> {
    let mut effects = {
        let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
            return Vec::new();
        };
        repo_state.set_commit_multi_selection(CommitMultiSelection::default());
        repo_state.clear_range_comparison();
        // Entering the comparison moved `selected_commit` without loading its
        // details, so the pane would otherwise fall back to whichever commit's
        // details happened to be loaded last.
        reconcile_selected_commit_details(repo_state, repo_id)
    };
    effects.extend(super::diff_selection::clear_diff_selection(state, repo_id));
    effects
}

pub(super) fn mark_for_comparison(
    state: &mut AppState,
    repo_id: RepoId,
    commit_id: CommitId,
    label: String,
) -> Vec<Effect> {
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        repo_state.navigation.comparison_mark =
            Some(crate::model::ComparisonMark { commit_id, label });
    }
    Vec::new()
}

pub(super) fn clear_comparison_mark(state: &mut AppState, repo_id: RepoId) -> Vec<Effect> {
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        repo_state.navigation.comparison_mark = None;
    }
    Vec::new()
}

/// Compare the marked point (base) against `commit_id` (tip). No-op when nothing
/// is marked or the mark equals the target.
pub(super) fn compare_with_marked(
    state: &mut AppState,
    repo_id: RepoId,
    commit_id: CommitId,
    label: String,
) -> Vec<Effect> {
    let mark = {
        let Some(repo_state) = state.repos.iter().find(|r| r.id == repo_id) else {
            return Vec::new();
        };
        match &repo_state.navigation.comparison_mark {
            Some(mark) if mark.commit_id != commit_id => mark.clone(),
            _ => return Vec::new(),
        }
    };
    compare_range(
        state,
        repo_id,
        mark.commit_id,
        Some(commit_id),
        mark.label,
        label,
        ComparisonSource::Explicit,
    )
}

pub(super) fn range_files_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    from: CommitId,
    to: Option<CommitId>,
    request: u64,
    result: std::result::Result<gitcomet_core::services::Comparison, Error>,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    // Only the newest issued load may land. A commit↔working-tree comparison
    // keeps the same `(from, to)` across every refresh, so that pair cannot tell
    // an overtaken reply from a current one — the request id can.
    if request != repo_state.history_state.range_files_request {
        return Vec::new();
    }
    repo_state.history_state.range_files_in_flight = false;

    // Two different guards, both needed. The id above rejects an *overtaken*
    // reply — one this repo did ask for, just not most recently. This one
    // rejects a reply that does not describe the comparison on screen at all,
    // whatever its id, so the list can never be filled from endpoints the user
    // is not looking at. See `range_files_loaded_populates_only_the_current_comparison`.
    let still_current = repo_state
        .history_state
        .range_selection
        .as_ref()
        .is_some_and(|range| range.from == from && range.to == to);
    if !still_current {
        repo_state.history_state.range_files_refresh_queued = false;
        return Vec::new();
    }

    let next = match result {
        Ok(comparison) => {
            if let Some(range) = repo_state.history_state.range_selection.as_ref()
                && range.base.as_ref() != Some(&comparison.base)
            {
                let range = RangeSelection {
                    base: Some(comparison.base),
                    ..range.clone()
                };
                repo_state.set_range_selection(Some(range));
            }
            Loadable::Ready(Arc::new(comparison.files))
        }
        Err(e) => error_loadable(inputs, repo_state, &e),
    };
    repo_state.set_range_files(next);
    let mut effects = super::util::replan_one_sided_change(inputs, repo_state);

    // The worktree moved again while this load was running; run one more so the
    // list ends up describing the final state rather than the state mid-flight.
    if !std::mem::take(&mut repo_state.history_state.range_files_refresh_queued) {
        return effects;
    }
    let options = repo_state
        .history_state
        .range_selection
        .as_ref()
        .map(|range| range.options)
        .unwrap_or_default();
    let load = repo_state.begin_range_files_load();
    effects.push(Effect::LoadRangeFiles {
        repo_id,
        from,
        to,
        options,
        load,
    });
    effects
}

pub(super) fn select_commit_and_load_details(
    repo_state: &mut RepoState,
    repo_id: RepoId,
    commit_id: CommitId,
) -> Vec<Effect> {
    if repo_state.history_state.selected_commit.as_ref() == Some(&commit_id) {
        return Vec::new();
    }

    repo_state.set_selected_commit(Some(commit_id.clone()));
    let already_loaded = matches!(
        &repo_state.history_state.commit_details,
        Loadable::Ready(details) if details.id == commit_id
    );
    if already_loaded {
        return Vec::new();
    }

    if matches!(
        repo_state.history_state.commit_details,
        Loadable::Error(_) | Loadable::NotLoaded
    ) {
        repo_state.set_commit_details(Loadable::NotLoaded);
    }
    vec![Effect::LoadCommitDetails { repo_id, commit_id }]
}

pub(super) fn select_worktree_uncommitted(
    state: &mut AppState,
    repo_id: RepoId,
    path: PathBuf,
) -> Vec<Effect> {
    if let Some(target_id) = state
        .repos
        .iter()
        .find(|repo| repo.spec.workdir == path)
        .map(|repo| repo.id)
        && super::refuse_bare_worktree_action(state, target_id)
    {
        return Vec::new();
    }
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    // Idempotent on purpose. A pending history reveal re-drives on every render
    // of the history panel, so this message arrives once per frame for as long
    // as pagination takes to reach the target. Re-running the body each time
    // would bump `commit_details_rev` -- which the details pane hashes, so the
    // repaint drives the next render -- and re-arm a full `git status` walk
    // across every linked worktree.
    if repo_state.history_state.worktree_selection.as_deref() == Some(path.as_path()) {
        return Vec::new();
    }
    // Whatever this displaces -- another worktree's open diff, say -- is retired
    // by `retire_orphaned_worktree_diffs` once the reducer settles.
    repo_state.set_worktree_selection(Some(path.clone()));
    repo_state.set_commit_details(Loadable::NotLoaded);

    // Only the selected worktree's changed files are carried in state, so the row
    // that was just selected needs a scan to fetch its own. The counts are already
    // on screen and stay there while it runs.
    request_worktree_dirty_path_effect(repo_state, path)
        .into_iter()
        .collect()
}

/// Retires an inline diff belonging to a linked worktree that is no longer the
/// selected one.
///
/// The diff pane renders an inline foreign diff in preference to the diff target,
/// so one whose worktree row is gone keeps another checkout's file -- and its
/// origin chip -- on screen with no row left to deselect it. A worktree selection
/// ends in more ways than it begins: switching worktrees, selecting any commit
/// (`set_selected_commit` clears it as a side effect), clearing the selection, and
/// a scan that no longer lists the worktree. Rather than remember all four, this
/// runs once after every message and states the invariant directly.
///
/// Submodule-origin inline diffs are untouched: they never had a worktree row.
pub(super) fn retire_orphaned_worktree_diffs(state: &mut AppState) {
    for repo_state in &mut state.repos {
        let selected = repo_state.history_state.worktree_selection.as_deref();
        let orphaned = repo_state
            .diff_state
            .inline_submodule_diff
            .as_ref()
            .is_some_and(|inline| {
                matches!(inline.origin, ForeignDiffOrigin::Worktree { .. })
                    && Some(inline.submodule_repo_path.as_path()) != selected
            });
        if !orphaned {
            continue;
        }

        // Exactly what `CloseInlineSubmoduleDiff` clears, and no more. The inline
        // diff carries its own `diff`/`diff_file`/`diff_file_image` inside
        // `InlineSubmoduleDiffState`, so dropping it drops every loadable it ever
        // owned. `diff_target` and the diff-state loadables beside it belong to
        // the commit or working-tree file selected *behind* the inline diff --
        // opening one never touched them -- and the pane falls back to that file
        // once the inline diff is gone. Clearing them here blanked the pane
        // instead.
        repo_state.diff_state.inline_submodule_diff = None;
        repo_state.bump_diff_state_rev();
    }
}

pub(super) fn clear_commit_selection(
    state: &mut AppState,
    repo_id: RepoId,
    close_diff: bool,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };

    repo_state.set_selected_commit(None);
    repo_state.set_commit_details(Loadable::NotLoaded);
    if close_diff {
        let follows_preview = state.file_browser_settings.follow_selected_commit
            && state.sidebar_mode == SidebarMode::Files
            && repo_state.file_browser.active
            && repo_state.diff_state.content_preview;
        if !follows_preview {
            repo_state.close_diff();
        }
    }
    Vec::new()
}

fn append_ensure_worktrees_effect(
    repo_state: &mut RepoState,
    effects: &mut impl EffectAccumulator,
) {
    if matches!(repo_state.open, Loadable::Ready(()))
        && repo_state.sidebar_data_request.worktrees
        && matches!(repo_state.worktrees, Loadable::NotLoaded)
    {
        // Scans may be queued behind an inaccessible checkout. The list's
        // foreground lane must remain usable even while a full scan is running.
        if let Some(effect) = request_worktrees_effect(repo_state) {
            effects.push_effect(effect);
        }
    }
}

pub(super) fn append_ensure_sidebar_data_effects(
    repo_state: &mut RepoState,
    effects: &mut impl EffectAccumulator,
) {
    if !matches!(repo_state.open, Loadable::Ready(())) {
        return;
    }

    append_ensure_worktrees_effect(repo_state, effects);
    let repo_id = repo_state.id;
    let request = repo_state.sidebar_data_request;

    if request.submodules && matches!(repo_state.submodules, Loadable::NotLoaded) {
        repo_state.set_submodules(Loadable::Loading);
        if repo_state.loads_in_flight.request(LoadKind::Submodules) {
            effects.push_effect(Effect::LoadSubmodules { repo_id });
        }
    }

    if request.stashes && matches!(repo_state.stashes, Loadable::NotLoaded) {
        repo_state.set_stashes(Loadable::Loading);
        if repo_state.loads_in_flight.request(LoadKind::Stashes) {
            effects.push_effect(Effect::LoadStashes {
                repo_id,
                limit: STASH_LIST_LIMIT,
            });
        }
    }

    if request.tags && matches!(repo_state.tags, Loadable::NotLoaded) {
        repo_state.set_tags(Loadable::Loading);
        if repo_state.loads_in_flight.request(LoadKind::Tags) {
            effects.push_effect(Effect::References(ReferenceEffect::LoadTags { repo_id }));
        }
    }
}

pub(super) fn ensure_sidebar_data(
    state: &mut AppState,
    repo_id: RepoId,
    request: SidebarDataRequest,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };

    repo_state.set_sidebar_data_request(request);
    let mut effects = Vec::new();
    append_ensure_sidebar_data_effects(repo_state, &mut effects);
    effects
}

/// Stash entries the stash list loads.
const STASH_LIST_LIMIT: usize = 50;
/// Reflog entries the reflog view loads.
const REFLOG_LIMIT: usize = 200;

/// Marks a lane loading and requests its load, once the repository is open.
fn request_open_repo_lane<T>(
    state: &mut AppState,
    repo_id: RepoId,
    kind: LoadKind,
    set_lane: fn(&mut RepoState, Loadable<T>),
    effect: Effect,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    if !matches!(repo_state.open, Loadable::Ready(())) {
        return Vec::new();
    }
    set_lane(repo_state, Loadable::Loading);
    if repo_state.loads_in_flight.request(kind) {
        vec![effect]
    } else {
        Vec::new()
    }
}

pub(super) fn load_stashes(state: &mut AppState, repo_id: RepoId) -> Vec<Effect> {
    request_open_repo_lane(
        state,
        repo_id,
        LoadKind::Stashes,
        RepoState::set_stashes,
        Effect::LoadStashes {
            repo_id,
            limit: STASH_LIST_LIMIT,
        },
    )
}

pub(super) fn refresh_branches(state: &mut AppState, repo_id: RepoId) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };

    if repo_state.loads_in_flight.request(LoadKind::Branches) {
        vec![Effect::References(ReferenceEffect::LoadBranches {
            repo_id,
        })]
    } else {
        Vec::new()
    }
}

pub(super) fn load_tags(state: &mut AppState, repo_id: RepoId) -> Vec<Effect> {
    request_open_repo_lane(
        state,
        repo_id,
        LoadKind::Tags,
        RepoState::set_tags,
        Effect::References(ReferenceEffect::LoadTags { repo_id }),
    )
}

pub(super) fn load_remote_tags(state: &mut AppState, repo_id: RepoId) -> Vec<Effect> {
    request_open_repo_lane(
        state,
        repo_id,
        LoadKind::RemoteTags,
        RepoState::set_remote_tags,
        Effect::References(ReferenceEffect::LoadRemoteTags { repo_id }),
    )
}

pub(super) fn load_reflog(state: &mut AppState, repo_id: RepoId) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    repo_state.set_reflog(Loadable::Loading);
    if repo_state.loads_in_flight.request(LoadKind::Reflog) {
        vec![Effect::LoadReflog {
            repo_id,
            limit: REFLOG_LIMIT,
        }]
    } else {
        Vec::new()
    }
}

pub(super) fn load_hover_commit_message(
    state: &mut AppState,
    repo_id: RepoId,
    commit_id: CommitId,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    if !matches!(repo_state.open, Loadable::Ready(())) {
        return Vec::new();
    }
    // Already showing or fetching this commit: hovering the same row again must
    // not re-issue the read.
    if repo_state
        .hover_commit_message
        .as_ref()
        .is_some_and(|(id, state)| *id == commit_id && !matches!(state, Loadable::Error(_)))
    {
        return Vec::new();
    }
    repo_state.set_hover_commit_message(commit_id.clone(), Loadable::Loading);
    vec![Effect::LoadHoverCommitMessage { repo_id, commit_id }]
}

pub(super) fn hover_commit_message_loaded(
    state: &mut AppState,
    repo_id: RepoId,
    commit_id: CommitId,
    result: std::result::Result<String, Error>,
) -> Vec<Effect> {
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id)
        // A result for a commit the pointer has already left is stale.
        && repo_state
            .hover_commit_message
            .as_ref()
            .is_some_and(|(id, _)| *id == commit_id)
    {
        let value = match result {
            Ok(message) => Loadable::Ready(Arc::from(message.as_str())),
            // Deliberately not a diagnostic: a hover that loses its race with a
            // background fetch is not something to tell the user about.
            Err(e) => Loadable::Error(e.to_string()),
        };
        repo_state.set_hover_commit_message(commit_id, value);
    }
    Vec::new()
}

pub(super) fn load_recent_commit_messages(
    state: &mut AppState,
    repo_id: RepoId,
    limit: usize,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    if !matches!(repo_state.open, Loadable::Ready(()))
        || matches!(repo_state.recent_commit_messages, Loadable::Loading)
    {
        return Vec::new();
    }
    repo_state.set_recent_commit_messages(Loadable::Loading);
    let request_rev = repo_state.recent_commit_messages_rev;
    vec![Effect::LoadRecentCommitMessages {
        repo_id,
        limit,
        request_rev,
    }]
}

pub(super) fn recent_commit_messages_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    request_rev: u64,
    result: std::result::Result<Vec<RecentCommitMessage>, Error>,
) -> Vec<Effect> {
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id)
        && repo_state.recent_commit_messages_rev == request_rev
    {
        let value = match result {
            Ok(v) => Loadable::Ready(v),
            Err(e) => error_loadable(inputs, repo_state, &e),
        };
        repo_state.set_recent_commit_messages(value);
    }
    Vec::new()
}

pub(super) fn load_blame(
    state: &mut AppState,
    repo_id: RepoId,
    path: PathBuf,
    source: gitcomet_core::domain::BlameSource,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    // The view dispatches this from `MainPaneView::render` against an
    // asynchronously pushed `AppState` snapshot, and `AppStore::dispatch` is a
    // channel send, so several frames can ask for the same blame before the
    // `Loading` snapshot reaches the view. Without this guard each of those
    // frames forks another `git blame --line-porcelain` for the same file.
    // `blame_path` + `blame_source` identify the request exactly, which a
    // repo-wide `RepoLoadsInFlight` bit could not.
    let same_target = repo_state.diff_state.blame_path.as_ref() == Some(&path)
        && repo_state.diff_state.blame_source.as_ref() == Some(&source);
    if same_target && repo_state.diff_state.blame.is_loading() {
        return Vec::new();
    }
    if same_target {
        // Reloading the same file: keep the current annotations painted until
        // the new ones land.
        repo_state.retain_blame_while_loading();
    } else {
        // Re-targeting: anything held over describes a different file.
        repo_state.clear_retained_blame();
    }
    repo_state.diff_state.blame_path = Some(path.clone());
    repo_state.diff_state.blame_source = Some(source.clone());
    repo_state.diff_state.blame = Loadable::Loading;
    vec![Effect::LoadBlame {
        repo_id,
        path,
        source,
    }]
}

pub(super) fn load_worktrees(state: &mut AppState, repo_id: RepoId) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    if !matches!(repo_state.open, Loadable::Ready(())) {
        return Vec::new();
    }
    request_worktrees_effect(repo_state).into_iter().collect()
}

pub(super) fn request_worktrees_effect(repo_state: &mut RepoState) -> Option<Effect> {
    // Keep branch badges visible while refreshing after a checkout.
    if !matches!(repo_state.worktrees, Loadable::Ready(_)) {
        repo_state.set_worktrees(Loadable::Loading);
    }
    repo_state
        .loads_in_flight
        .request(LoadKind::Worktrees)
        .then_some(Effect::LoadWorktrees {
            repo_id: repo_state.id,
        })
}

pub(super) fn load_worktree_dirty(state: &mut AppState, repo_id: RepoId) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    // Unlike the other loaders this one does not flip to `Loading`: the counts
    // stay on screen while a rescan runs, so a window-focus refresh does not
    // blank the rows it is about to redraw identically.
    request_worktree_dirty_effect(repo_state)
        .into_iter()
        .collect()
}

/// Queues a rescan of the other worktrees' uncommitted changes, if one is not
/// already running. Returns `None` when a scan is in flight, so callers can
/// fire this from several triggers without stacking up repeated full scans.
///
/// At most one scan runs with one queued, so an event storm ends in one
/// trailing scan. This checkout's own index never triggers it
/// (repo_monitor/policy.rs), and this reducer has no clock to throttle by.
pub(super) fn request_worktree_dirty_effect(repo_state: &mut RepoState) -> Option<Effect> {
    if !matches!(repo_state.open, Loadable::Ready(())) {
        return None;
    }
    repo_state
        .loads_in_flight
        .request_worktree_dirty(WorktreeDirtyScope::All)
        .then(|| worktree_dirty_effect(repo_state, WorktreeDirtyScope::All))
}

/// Selection and checkout-specific watches need only that checkout's status.
/// Establish a full snapshot first if no completed or running scan exists.
pub(super) fn request_worktree_dirty_path_effect(
    repo_state: &mut RepoState,
    path: PathBuf,
) -> Option<Effect> {
    if !matches!(repo_state.open, Loadable::Ready(())) {
        return None;
    }
    let scope = if !matches!(repo_state.worktree_dirty, Loadable::Ready(_))
        && !repo_state.loads_in_flight.worktree_dirty_in_flight()
    {
        WorktreeDirtyScope::All
    } else {
        WorktreeDirtyScope::Paths(vec![gitcomet_core::domain::normalize_worktree_path(&path)])
    };
    repo_state
        .loads_in_flight
        .request_worktree_dirty(scope.clone())
        .then(|| worktree_dirty_effect(repo_state, scope))
}

/// The scan effect, aimed at whichever worktree row is selected.
///
/// Built in one place so every trigger -- watcher flush, window focus, selecting
/// a row -- asks for the file lists of the worktree that is actually on screen,
/// and for counts alone everywhere else.
pub(super) fn worktree_dirty_effect(repo_state: &RepoState, scope: WorktreeDirtyScope) -> Effect {
    Effect::LoadWorktreeDirty {
        repo_id: repo_state.id,
        workdir: repo_state.spec.workdir.clone(),
        scope,
        files_for: repo_state.history_state.worktree_selection.clone(),
    }
}

pub(super) fn load_ref_metadata(state: &mut AppState, repo_id: RepoId) -> Vec<Effect> {
    request_open_repo_lane(
        state,
        repo_id,
        LoadKind::RefMetadata,
        RepoState::set_ref_metadata,
        Effect::References(ReferenceEffect::LoadRefMetadata { repo_id }),
    )
}

pub(super) fn load_submodules(state: &mut AppState, repo_id: RepoId) -> Vec<Effect> {
    request_open_repo_lane(
        state,
        repo_id,
        LoadKind::Submodules,
        RepoState::set_submodules,
        Effect::LoadSubmodules { repo_id },
    )
}

pub(super) fn load_file_browser(
    state: &mut AppState,
    repo_id: RepoId,
    source: FileSource,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    if !matches!(repo_state.open, Loadable::Ready(())) || repo_state.file_browser.source != source {
        return Vec::new();
    }
    // A refresh can come from an older sidebar snapshot after browsing has
    // moved or exited. Only explicit browsing actions may change the source.
    if !matches!(repo_state.file_browser.entries, Loadable::Ready(_)) {
        repo_state.file_browser.entries = Loadable::Loading;
    }
    repo_state.file_browser.bump_rev();
    request_file_browser_load(repo_state).into_iter().collect()
}

/// Expand every directory on the way to `path` so the file explorer can show it.
///
/// Also clears the search query so the revealed row is visible. The filtered
/// tree has its own temporary folds and ignores `expanded_dirs` entirely.
pub(super) fn reveal_file_browser_path(
    state: &mut AppState,
    repo_id: RepoId,
    path: PathBuf,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    // `ancestors()` yields the path itself first — skip it, a file is not a
    // directory to expand — and stops before the empty root component.
    repo_state.file_browser.revealed_paths.insert(path.clone());
    repo_state
        .file_browser
        .selection
        .click(path.clone(), &[], false, false, false);
    for ancestor in path.ancestors().skip(1) {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        repo_state
            .file_browser
            .expanded_dirs
            .insert(Arc::new(ancestor.to_path_buf()));
    }
    if !repo_state.file_browser.search_query.is_empty() {
        repo_state.file_browser.search_query.clear();
    }
    repo_state.file_browser.bump_rev();
    if repo_state.file_browser.source == gitcomet_core::domain::FileSource::WorkingDirectory
        && !matches!(&repo_state.file_browser.entries, Loadable::Ready(entries) if entries.iter().any(|entry| entry.path.as_ref() == &path))
    {
        repo_state.file_browser.stale = true;
        request_file_browser_load(repo_state).into_iter().collect()
    } else {
        Vec::new()
    }
}

/// Whether the query makes the file tree use the pane's temporary folds.
///
/// The search input is multiline and stores what was typed verbatim, so a lone
/// space is a non-empty query that filters nothing. Mirrors the view's
/// `file_browser_search_is_active`.
fn file_browser_query_filters(query: &str) -> bool {
    query.lines().any(|line| !line.trim().is_empty())
}

fn file_browser_is_filtered(repo_state: &RepoState) -> bool {
    file_browser_query_filters(&repo_state.file_browser.search_query)
}

#[cfg(test)]
mod file_browser_filter_tests;

pub(super) fn toggle_file_browser_dir(
    state: &mut AppState,
    repo_id: RepoId,
    path: PathBuf,
) -> Vec<Effect> {
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        // The pane handles temporary folds in search results. Leave the saved
        // tree as it was when the search began.
        if file_browser_is_filtered(repo_state) {
            return Vec::new();
        }
        let path = Arc::new(path);
        if repo_state.file_browser.expanded_dirs.contains(&path) {
            repo_state.file_browser.expanded_dirs.remove(&path);
            repo_state.file_browser.cancel_pending_expansions(&path);
        } else {
            repo_state.file_browser.expanded_dirs.insert(path);
        }
        repo_state.file_browser.bump_rev();
        if repo_state.file_browser.show_ignored {
            repo_state.file_browser.stale = true;
            return request_file_browser_load(repo_state).into_iter().collect();
        }
    }
    Vec::new()
}

/// Expand or collapse `path` and every directory under it.
///
/// Tracked descendants are already listed; ignored subtrees need another walk.
pub(super) fn set_file_browser_dir_expanded_recursive(
    state: &mut AppState,
    repo_id: RepoId,
    path: PathBuf,
    expanded: bool,
) -> Vec<Effect> {
    // `Path::starts_with("")` is true of every path, so an empty path would
    // reach the whole tree and a collapse would wipe `expanded_dirs` outright.
    // The branch-group sibling guards this the same way.
    if path.as_os_str().is_empty() {
        return Vec::new();
    }
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    // Frozen while a search filters the tree, for the same reason a single
    // toggle is.
    if file_browser_is_filtered(repo_state) {
        return Vec::new();
    }
    let Loadable::Ready(entries) = &repo_state.file_browser.entries else {
        return Vec::new();
    };
    if !entries.iter().any(|entry| {
        entry.kind == gitcomet_core::domain::FileEntryKind::Directory
            && entry.path.as_ref() == &path
    }) {
        return Vec::new();
    }

    let previous_len = repo_state.file_browser.expanded_dirs.len();
    if expanded {
        repo_state.file_browser.expanded_dirs.extend(
            entries
                .iter()
                .filter(|entry| {
                    entry.kind == gitcomet_core::domain::FileEntryKind::Directory
                        && entry.path.starts_with(&path)
                })
                .map(|entry| Arc::clone(&entry.path)),
        );
        if repo_state.file_browser.show_ignored
            && repo_state.file_browser.source == FileSource::WorkingDirectory
        {
            repo_state
                .file_browser
                .pending_recursive_expansions
                .insert(path);
            repo_state.file_browser.stale = true;
            repo_state.file_browser.bump_rev();
            return request_file_browser_load(repo_state).into_iter().collect();
        }
    } else {
        // Include remembered descendants that a lazy listing no longer contains.
        repo_state
            .file_browser
            .expanded_dirs
            .retain(|p| !p.starts_with(&path));
        repo_state.file_browser.cancel_pending_expansions(&path);
    }

    if repo_state.file_browser.expanded_dirs.len() != previous_len {
        repo_state.file_browser.bump_rev();
    }
    Vec::new()
}

pub(super) fn set_file_browser_search(
    state: &mut AppState,
    repo_id: RepoId,
    query: String,
) -> Vec<Effect> {
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id)
        && repo_state.file_browser.search_query != query
    {
        repo_state.file_browser.search_query = query;
        repo_state.file_browser.bump_rev();
        if repo_state.file_browser.show_ignored {
            repo_state.file_browser.stale = true;
            return request_file_browser_load(repo_state).into_iter().collect();
        }
    }
    Vec::new()
}

pub(super) fn request_file_browser_load(repo_state: &mut RepoState) -> Option<Effect> {
    // Opening repos have no backend handle yet. Claiming the lane here would
    // block the first real load when RepoOpenedOk installs the handle.
    if !matches!(repo_state.open, Loadable::Ready(())) {
        return None;
    }
    if repo_state.is_bare() && repo_state.file_browser.source == FileSource::WorkingDirectory {
        let Some(source) = repo_state.live_file_source() else {
            repo_state.file_browser.entries = Loadable::Ready(Arc::new(Vec::new()));
            repo_state.file_browser.stale = false;
            repo_state.file_browser.bump_rev();
            return None;
        };
        retarget_file_browser(repo_state, source);
    }
    repo_state
        .loads_in_flight
        .request(LoadKind::FileBrowser)
        .then(|| Effect::LoadFileBrowser {
            repo_id: repo_state.id,
            source: repo_state.file_browser.source.clone(),
        })
}

/// Point the file browser at `source` without touching the tree's shape.
///
/// Rows already on screen stay up (marked `stale`, so `needs_load()` still asks
/// for the walk) and `expanded_dirs`/`search_query` survive: a browse point that
/// moves with the history selection must not collapse the tree on every step.
/// The open content preview is remembered for `file_browser_loaded` to
/// re-target, or close, once the listing says whether the file exists there.
/// Returns whether the source actually changed.
pub(super) fn retarget_file_browser(repo_state: &mut RepoState, source: FileSource) -> bool {
    if repo_state.file_browser.source == source {
        return false;
    }
    repo_state.file_browser.pending_reopen = browse_open_content_path(repo_state);
    repo_state.file_browser.source = source;
    repo_state.file_browser.pending_recursive_expansions.clear();
    if matches!(repo_state.file_browser.entries, Loadable::Ready(_)) {
        repo_state.file_browser.stale = true;
    } else {
        repo_state.file_browser.entries = Loadable::NotLoaded;
        repo_state.file_browser.stale = false;
    }
    repo_state.file_browser.bump_rev();
    true
}

pub(super) fn set_file_browser_source(
    state: &mut AppState,
    repo_id: RepoId,
    source: FileSource,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    let browsing = matches!(source, FileSource::Commit(_));
    let source = if repo_state.is_bare() && source == FileSource::WorkingDirectory {
        let Some(source) = repo_state.live_file_source() else {
            repo_state.file_browser.entries = Loadable::Ready(Arc::new(Vec::new()));
            repo_state.file_browser.stale = false;
            repo_state.file_browser.bump_rev();
            return Vec::new();
        };
        source
    } else {
        source
    };
    // An explicit choice of browse point acknowledges the current selection:
    // following must not undo it until the selection next moves.
    repo_state.file_browser.set_active(browsing);
    repo_state.file_browser.followed_selection_rev =
        Some(repo_state.history_state.selected_commit_rev);
    if !retarget_file_browser(repo_state, source) {
        return Vec::new();
    }
    request_file_browser_load(repo_state).into_iter().collect()
}

/// Move the browse point to the history selection while the Files tab shows.
///
/// Keyed on `selected_commit_rev`, so starting at another commit sticks until
/// the selection next moves. Exited browsing stays live. A hidden tab records
/// nothing and catches up when it is shown. Returns whether the source changed.
pub(super) fn sync_file_browser_to_selection(
    repo_state: &mut RepoState,
    follow: bool,
    sidebar_mode: SidebarMode,
) -> bool {
    if (!repo_state.file_browser.active && !repo_state.is_bare())
        || !follow
        || sidebar_mode != SidebarMode::Files
    {
        return false;
    }
    let rev = repo_state.history_state.selected_commit_rev;
    if repo_state.file_browser.followed_selection_rev == Some(rev) {
        return false;
    }
    repo_state.file_browser.followed_selection_rev = Some(rev);
    let want = repo_state
        .history_state
        .selected_commit
        .clone()
        .map(FileSource::Commit)
        .or_else(|| repo_state.live_file_source());
    let Some(want) = want else {
        return false;
    };
    retarget_file_browser(repo_state, want)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct WorkingTreeComparisonInputs {
    head: Option<CommitId>,
    log_rev: u64,
    index_rev: u64,
}

fn working_tree_comparison_inputs(repo: &RepoState) -> WorkingTreeComparisonInputs {
    WorkingTreeComparisonInputs {
        head: repo.head_commit_id(),
        log_rev: repo.history_state.log_rev,
        index_rev: repo.history_state.indexed.rev,
    }
}

pub(super) fn working_tree_selection_inputs(
    state: &AppState,
) -> Vec<(RepoId, WorkingTreeComparisonInputs)> {
    state
        .repos
        .iter()
        .filter(|repo| repo.history_state.multi_selection.working_tree.is_some())
        .map(|repo| (repo.id, working_tree_comparison_inputs(repo)))
        .collect()
}

pub(super) fn follow_head_in_working_tree_selections(
    state: &mut AppState,
    before: Vec<(RepoId, WorkingTreeComparisonInputs)>,
    effects: &mut Vec<Effect>,
) {
    for (repo_id, inputs) in before {
        let Some(repo) = state.repos.iter().find(|repo| repo.id == repo_id) else {
            continue;
        };
        let history = &repo.history_state;
        if history.multi_selection.working_tree.is_none()
            || repo.head_commit_id().is_none()
            || working_tree_comparison_inputs(repo) == inputs
            || history
                .range_selection
                .as_ref()
                .is_some_and(|range| range.source == ComparisonSource::Explicit)
        {
            continue;
        }
        let Some(shape) = selection_shape(repo, None, &history.multi_selection.commits) else {
            continue;
        };
        let next = shape_comparison(repo, &history.multi_selection, shape);
        let unchanged = match (&next, history.range_selection.as_ref()) {
            (Some(next), Some(current)) => {
                next.from == current.from && next.to == current.to && next.source == current.source
            }
            (None, None) => true,
            (Some(_), None) | (None, Some(_)) => false,
        };
        if unchanged {
            continue;
        }
        match next {
            Some(comparison) => {
                effects.extend(enter_selection_comparison(state, repo_id, comparison))
            }
            None => {
                if let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) {
                    repo.clear_range_comparison();
                    effects.extend(reconcile_selected_commit_details(repo, repo_id));
                }
            }
        }
    }
}

/// Runs after every reduced message: keeps the active repo's Files tab on the
/// selected history row. The lane coalescing in `request_file_browser_load`
/// turns an arrow-key burst into one walk plus one queued re-walk.
pub(super) fn follow_history_selection(state: &mut AppState, effects: &mut impl EffectAccumulator) {
    let follow = state.file_browser_settings.follow_selected_commit;
    let sidebar_mode = state.sidebar_mode;
    if !follow || sidebar_mode != SidebarMode::Files {
        return;
    }
    let Some(repo_id) = state.active_repo else {
        return;
    };
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return;
    };
    if !matches!(repo_state.open, Loadable::Ready(())) {
        return;
    }
    if sync_file_browser_to_selection(repo_state, follow, sidebar_mode)
        && let Some(effect) = request_file_browser_load(repo_state)
    {
        effects.push_effect(effect);
    }
}

pub(super) fn set_file_browser_settings(
    state: &mut AppState,
    settings: FileBrowserSettings,
) -> Vec<Effect> {
    let turned_on =
        settings.follow_selected_commit && !state.file_browser_settings.follow_selected_commit;
    state.file_browser_settings = settings;
    if turned_on {
        // Forget what was followed so the post-reduce hook syncs right away.
        for repo in &mut state.repos {
            repo.file_browser.followed_selection_rev = None;
        }
    }
    Vec::new()
}

pub(super) fn set_sidebar_mode(state: &mut AppState, mode: SidebarMode) -> Vec<Effect> {
    if state.sidebar_mode != mode {
        state.sidebar_mode = mode;
        let follow = state.file_browser_settings.follow_selected_commit;

        if mode == SidebarMode::Files
            && let Some(repo_id) = state.active_repo
            && let Some(repo) = state.repos.iter_mut().find(|r| r.id == repo_id)
        {
            // Retarget first, so the one load below carries the selection's
            // source instead of walking the old one and then walking again.
            sync_file_browser_to_selection(repo, follow, mode);
            if repo.file_browser.needs_load() {
                return request_file_browser_load(repo).into_iter().collect();
            }
        }
    }
    Vec::new()
}

pub(super) fn browse_repository_at_commit(
    state: &mut AppState,
    repo_id: RepoId,
    commit_id: CommitId,
) -> Vec<Effect> {
    const BROWSE_HISTORY_CAP: usize = 32;
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id)
        && !repo_state.navigation.browse_history.contains(&commit_id)
    {
        repo_state.navigation.browse_history.push(commit_id.clone());
        if repo_state.navigation.browse_history.len() > BROWSE_HISTORY_CAP {
            repo_state.navigation.browse_history.remove(0);
        }
    }
    state.sidebar_mode = SidebarMode::Files;
    set_file_browser_source(state, repo_id, FileSource::Commit(commit_id))
}

pub(super) fn reset_browse_to_live(state: &mut AppState, repo_id: RepoId) -> Vec<Effect> {
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        repo_state.navigation.browse_history.clear();
    }
    set_file_browser_source(state, repo_id, FileSource::WorkingDirectory)
}

/// The file shown as full content (if any), so a browse-point change can show
/// the same file at the new point. Never the editor: yanking an edit buffer
/// out from under the user is worse than a preview that lags the tree.
fn browse_open_content_path(repo: &RepoState) -> Option<PendingFileBrowserReopen> {
    if !repo.diff_state.content_preview || repo.diff_state.edit_mode {
        return None;
    }
    let path = match &repo.diff_state.diff_target {
        Some(gitcomet_core::domain::DiffTarget::Commit { path: p, .. }) => p.clone(),
        Some(gitcomet_core::domain::DiffTarget::WorkingTree { path, .. }) => path.clone(),
        _ => return None,
    };
    Some(PendingFileBrowserReopen {
        path,
        diff_target_rev: repo.diff_state.diff_target_rev,
    })
}

pub(super) enum ReopenDecision {
    Skip,
    Open,
    Close,
}

pub(super) fn reopen_decision(
    repo: &RepoState,
    source: &FileSource,
    entries: &[FileEntry],
    reopen: &PendingFileBrowserReopen,
) -> ReopenDecision {
    if repo.diff_state.diff_target_rev != reopen.diff_target_rev
        || repo.diff_state.edit_mode
        || !repo.diff_state.content_preview
    {
        ReopenDecision::Skip
    } else if !entries.iter().any(|entry| {
        entry.kind == gitcomet_core::domain::FileEntryKind::File
            && entry.path.as_path() == reopen.path.as_path()
    }) {
        ReopenDecision::Close
    } else if super::diff_selection::content_view_target(source.clone(), reopen.path.clone(), None)
        == repo.diff_state.diff_target
    {
        ReopenDecision::Skip
    } else {
        ReopenDecision::Open
    }
}

/// Settle the preview captured at retarget time now that the listing for
/// `source` is in: show the same file there, or close the view when the file
/// does not exist at that point.
fn reopen_after_retarget(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    source: FileSource,
    entries: &[FileEntry],
    reopen: PendingFileBrowserReopen,
) -> Vec<Effect> {
    let Some(repo) = state.repos.iter().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    let decision = reopen_decision(repo, &source, entries, &reopen);
    match decision {
        ReopenDecision::Skip => Vec::new(),
        ReopenDecision::Close => super::diff_selection::clear_diff_selection(state, repo_id),
        ReopenDecision::Open => {
            super::diff_selection::open_file_content(inputs, state, repo_id, source, reopen.path)
        }
    }
}

pub(super) fn file_browser_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    source: FileSource,
    result: std::result::Result<Vec<FileEntry>, gitcomet_core::error::Error>,
) -> Vec<Effect> {
    let (has_pending, reopen) = {
        let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
            return Vec::new();
        };

        // Release the lane before the stale-source guard: a reply for a source the
        // user has already navigated away from still ends the walk that was running,
        // and the request queued behind it is the one that matters now.
        let has_pending = repo_state.loads_in_flight.finish(LoadKind::FileBrowser);

        let mut reopen = None;
        if repo_state.file_browser.source == source {
            // A queued walk will include the latest expansion requests. An
            // earlier, partial listing must not consume them.
            let expansions = if has_pending {
                Default::default()
            } else {
                std::mem::take(&mut repo_state.file_browser.pending_recursive_expansions)
            };
            let pending = repo_state.file_browser.pending_reopen.take();
            repo_state.file_browser.entries = match result {
                Ok(v) => {
                    repo_state.file_browser.expanded_dirs.extend(
                        v.iter()
                            .filter(|entry| {
                                entry.kind == gitcomet_core::domain::FileEntryKind::Directory
                                    && expansions.iter().any(|root| entry.path.starts_with(root))
                            })
                            .map(|entry| Arc::clone(&entry.path)),
                    );
                    // A complete listing drops selected paths that are gone; a
                    // partial one (a newer walk is queued) may predate them.
                    if !has_pending {
                        let present: FxHashSet<&std::path::Path> =
                            v.iter().map(|entry| entry.path.as_path()).collect();
                        repo_state
                            .file_browser
                            .selection
                            .retain(|path| present.contains(path));
                    }
                    let entries = Arc::new(v);
                    reopen = pending.map(|pending| (Arc::clone(&entries), pending));
                    Loadable::Ready(entries)
                }
                Err(e) => error_loadable(inputs, repo_state, &e),
            };
            repo_state.file_browser.stale = false;
            repo_state.file_browser.bump_rev();
        }
        (has_pending, reopen)
    };

    let mut effects = Vec::new();
    if let Some((entries, pending)) = reopen {
        effects.extend(reopen_after_retarget(
            inputs, state, repo_id, source, &entries, pending,
        ));
    }

    if has_pending && let Some(repo_state) = state.repos.iter().find(|r| r.id == repo_id) {
        effects.push(Effect::LoadFileBrowser {
            repo_id,
            source: repo_state.file_browser.source.clone(),
        });
    }
    effects
}

pub(super) fn branches_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    result: std::result::Result<Vec<Branch>, Error>,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        let background = repo_state.loads_in_flight.is_background(LoadKind::Branches);
        if !super::auto_fetch::has_quiet_failure(inputs, repo_state, background, &result) {
            let branches = match result {
                Ok(v) => Loadable::Ready(v),
                Err(e) => error_loadable(inputs, repo_state, &e),
            };
            repo_state.set_branches(branches);
        }
        if repo_state.loads_in_flight.finish(LoadKind::Branches) {
            effects.push(Effect::References(ReferenceEffect::LoadBranches {
                repo_id,
            }));
        }
    }
    effects.extend(super::history_filter::clear_missing_history_focus(
        state,
        repo_id,
        super::history_filter::FocusRefList::LocalBranches,
    ));
    effects
}

pub(super) fn remotes_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    result: std::result::Result<crate::msg::LoadedRemotes, Error>,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        let background = repo_state.loads_in_flight.is_background(LoadKind::Remotes);
        if !super::auto_fetch::has_quiet_failure(inputs, repo_state, background, &result) {
            if let Ok(loaded) = &result {
                effects.extend(forget_hidden_remotes_that_were_removed(
                    repo_state,
                    &loaded.remotes,
                ));
            }
            let remotes = match result {
                Ok(loaded) => {
                    repo_state.set_ssh_config(loaded.ssh_config);
                    repo_state.set_push_destinations(loaded.push_destinations);
                    Loadable::Ready(loaded.remotes)
                }
                Err(e) => error_loadable(inputs, repo_state, &e),
            };
            repo_state.set_remotes(remotes);
        }
        if repo_state.loads_in_flight.finish(LoadKind::Remotes) {
            effects.push(Effect::References(ReferenceEffect::LoadRemotes { repo_id }));
        }
    }
    effects.extend(super::history_filter::clear_missing_history_focus(
        state,
        repo_id,
        super::history_filter::FocusRefList::Remotes,
    ));
    effects
}

/// A remote added back under a removed one's name starts out shown. Only a
/// remote the replaced listing held counts as removed, since another window
/// may have added and hidden one this load predates; a Reload or a failed
/// load starts the comparison over.
fn forget_hidden_remotes_that_were_removed(repo: &RepoState, loaded: &[Remote]) -> Vec<Effect> {
    let Loadable::Ready(previous) = &repo.remotes else {
        return Vec::new();
    };
    let listed = |remotes: &[Remote], name: &str| remotes.iter().any(|remote| remote.name == name);
    repo.history_hidden_remotes()
        .iter()
        .filter(|hidden| listed(previous, hidden) && !listed(loaded, hidden))
        .filter_map(|gone| {
            super::repository_preferences::update_effect(
                repo,
                crate::model::RepositoryPreferenceUpdate::RemoteHistoryVisibility {
                    remote: gone.clone(),
                    hidden: false,
                },
            )
        })
        .collect()
}

pub(super) fn remote_branches_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    result: std::result::Result<Vec<RemoteBranch>, Error>,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        let background = repo_state
            .loads_in_flight
            .is_background(LoadKind::RemoteBranches);
        let refresh_pending = repo_state.loads_in_flight.finish(LoadKind::RemoteBranches);
        let remote_mutation_in_flight =
            repo_state.pull_in_flight > 0 || repo_state.push_in_flight > 0;

        // Fetch/pull/prune watcher events can complete against a transient ref
        // namespace, and a coalesced request means this reply was superseded.
        // Keep the last complete snapshot until a post-command/latest load can
        // replace it atomically instead of flashing an intermediate list.
        if remote_mutation_in_flight || refresh_pending {
            if refresh_pending {
                effects.push(Effect::References(ReferenceEffect::LoadRemoteBranches {
                    repo_id,
                }));
            }
            return effects;
        }

        if !super::auto_fetch::has_quiet_failure(inputs, repo_state, background, &result) {
            let branches = match result {
                Ok(v) => Loadable::Ready(v),
                Err(e) => error_loadable(inputs, repo_state, &e),
            };
            repo_state.set_remote_branches(branches);
        }
    }
    effects.extend(super::history_filter::clear_missing_history_focus(
        state,
        repo_id,
        super::history_filter::FocusRefList::RemoteBranches,
    ));
    effects
}

pub(super) fn status_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    result: std::result::Result<RepoStatus, Error>,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        let moved_before = super::submodule_status::status_shows_moved_checkout(repo_state);
        let loaded = result.is_ok();
        match result {
            Ok(next) => {
                // Also restore individual lanes after a partial-load error.
                // The setter preserves revisions for unchanged payloads.
                repo_state.set_status(Loadable::Ready(Arc::new(next)));
                clear_resolved_conflict_context(repo_state);
            }
            Err(e) => {
                let failed = error_loadable(inputs, repo_state, &e);
                repo_state.set_status(failed);
            }
        }
        StatusLane::Worktree.finish(repo_state, &mut effects);
        StatusLane::Staged.finish(repo_state, &mut effects);
        effects.extend(super::util::replan_one_sided_change(inputs, repo_state));
        if loaded {
            super::submodule_status::status_refreshed(repo_state, moved_before, &mut effects);
        }
    }
    effects
}

pub(super) fn worktree_status_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    result: std::result::Result<Vec<gitcomet_core::domain::FileStatus>, Error>,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        let moved_before = super::submodule_status::status_shows_moved_checkout(repo_state);
        let loaded = result.is_ok();
        match result {
            Ok(next) => {
                let status_unchanged = matches!(&repo_state.worktree_status, Loadable::Ready(prev) if prev.as_slice() == next.as_slice());
                if !status_unchanged {
                    repo_state.set_worktree_status(Loadable::Ready(next));
                }
                clear_resolved_conflict_context(repo_state);
            }
            Err(e) => {
                let failed = error_loadable(inputs, repo_state, &e);
                repo_state.set_worktree_status(failed);
            }
        }
        StatusLane::Worktree.finish(repo_state, &mut effects);
        effects.extend(super::util::replan_one_sided_change(inputs, repo_state));
        if loaded {
            super::submodule_status::status_refreshed(repo_state, moved_before, &mut effects);
        }
    }
    effects
}

pub(super) fn uncommitted_line_stats_loaded(
    state: &mut AppState,
    repo_id: RepoId,
    generation: crate::model::LineStatsGeneration,
    result: std::result::Result<gitcomet_core::domain::UncommittedLineStats, Error>,
    large_files: Option<
        std::result::Result<gitcomet_core::large_files::UncommittedLargeFiles, Error>,
    >,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        // Previous numbers stand: a cosmetic column that re-fires on every fs
        // event should not raise a banner.
        let current = repo_state.loads_in_flight.finish_line_stats(generation);
        crate::store::repo_load_trace::trace!(
            "line_stats_finish repo_id={:?} generation={} current={} success={}",
            repo_id,
            generation,
            current,
            result.is_ok()
        );
        if current && let Ok(next) = result {
            repo_state.set_uncommitted_line_stats(Loadable::Ready(std::sync::Arc::new(next)));
        }
        // Like the numbers, previous chips stand on failure.
        if current
            && repo_state.large_file_support_active()
            && let Some(Ok(next)) = large_files
        {
            repo_state.set_uncommitted_large_files(std::sync::Arc::new(next));
        }
        super::util::append_ready_line_stats_effect(repo_state, &mut effects);
    }
    effects
}

pub(super) fn large_file_support_changes_content(
    repo: &RepoState,
    support: &gitcomet_core::large_files::LargeFileSupport,
) -> bool {
    repo.large_file_support
        .ready()
        .is_none_or(|old| old.lfs != support.lfs || old.annex.in_use() != support.annex.in_use())
}

pub(super) fn large_file_support_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    result: std::result::Result<gitcomet_core::large_files::LargeFileSupport, Error>,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    let hide_preference = state.large_file_settings.hide_annex_refs;
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return effects;
    };
    let was_active = repo_state.large_file_support_active();
    let support_changed = result
        .as_ref()
        .is_ok_and(|support| large_file_support_changes_content(repo_state, support));
    match result {
        Ok(support) => {
            repo_state.set_large_file_support(Loadable::Ready(support));
            repo_state.sync_annex_refs_hidden(hide_preference);
        }
        // Detection is advisory: keep what was known, never raise a banner.
        Err(e) if matches!(e.kind(), gitcomet_core::error::ErrorKind::Cancelled) => {}
        Err(e) => {
            if !matches!(repo_state.large_file_support, Loadable::Ready(_)) {
                repo_state.set_large_file_support(Loadable::Error(e.to_string()));
            }
        }
    }
    let replay = repo_state
        .loads_in_flight
        .finish(LoadKind::LargeFileSupport);
    if replay {
        effects.push(Effect::LoadLargeFileSupport { repo_id });
    }
    let lockable = matches!(
        &repo_state.large_file_support,
        Loadable::Ready(support) if support.lfs.has_lockable_patterns
    );
    if lockable
        && matches!(repo_state.lfs_locks, Loadable::NotLoaded)
        && let Some(effect) = request_lfs_locks_effect(repo_state)
    {
        effects.push(effect);
    }
    // Rows and diffs may have used the previous backend support snapshot.
    // Re-resolve them after capabilities/storage change, including when a
    // formerly managed pointer becomes ordinary text. Invalidating the scan's
    // generation also discards an old result that arrives after this refresh.
    if support_changed && (was_active || repo_state.large_file_support_active()) {
        repo_state.loads_in_flight.invalidate_line_stats();
        super::util::append_ready_line_stats_effect(repo_state, &mut effects);
        if let Some(target) = repo_state.diff_state.diff_target.clone() {
            let plan = super::util::selected_diff_load_plan(inputs, repo_state, &target);
            super::util::apply_selected_diff_load_plan_state_with_reload_mode(
                repo_state,
                plan,
                super::util::DiffReloadMode::KeepLoaded,
            );
            repo_state.bump_diff_state_rev();
            effects.extend(super::util::diff_reload_effects(
                inputs, repo_state, repo_id, target,
            ));
        }
        if let Some(commit_id) = repo_state.history_state.selected_commit.clone() {
            effects.push(Effect::LoadCommitDetails { repo_id, commit_id });
        }
    }
    effects
}

/// Ask for the Git LFS lock list, coalescing with a running load.
pub(super) fn request_lfs_locks_effect(repo_state: &mut RepoState) -> Option<Effect> {
    if matches!(
        repo_state.lfs_locks,
        Loadable::NotLoaded | Loadable::Error(_)
    ) {
        repo_state.set_lfs_locks(Loadable::Loading);
    }
    repo_state
        .loads_in_flight
        .request(LoadKind::LfsLocks)
        .then_some(Effect::LoadLfsLocks {
            repo_id: repo_state.id,
        })
}

pub(super) fn lfs_locks_loaded(
    state: &mut AppState,
    repo_id: RepoId,
    result: std::result::Result<Vec<gitcomet_core::large_files::LfsLock>, Error>,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return effects;
    };
    match result {
        Ok(locks) => repo_state.set_lfs_locks(Loadable::Ready(locks)),
        Err(e) if matches!(e.kind(), gitcomet_core::error::ErrorKind::Cancelled) => {}
        // Many LFS servers have no lock API; say so on the rows, no banner.
        Err(e) => repo_state.set_lfs_locks(Loadable::Error(e.to_string())),
    }
    if repo_state.loads_in_flight.finish(LoadKind::LfsLocks) {
        effects.push(Effect::LoadLfsLocks { repo_id });
    }
    effects
}

/// Starts a `git annex unused` scan, or queues one replay behind a running scan.
pub(super) fn request_annex_unused_effect(repo_state: &mut RepoState) -> Option<Effect> {
    repo_state.set_annex_unused(Loadable::Loading);
    repo_state
        .loads_in_flight
        .request(LoadKind::AnnexUnused)
        .then_some(Effect::LoadAnnexUnused {
            repo_id: repo_state.id,
        })
}

pub(super) fn annex_unused_loaded(
    state: &mut AppState,
    repo_id: RepoId,
    result: std::result::Result<gitcomet_core::large_files::AnnexUnused, Error>,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    // A queued rescan supersedes this result; stay Loading until it lands.
    if repo_state.loads_in_flight.finish(LoadKind::AnnexUnused) {
        return vec![Effect::LoadAnnexUnused { repo_id }];
    }
    repo_state.set_annex_unused(match result {
        Ok(unused) => Loadable::Ready(Arc::new(unused)),
        Err(error) => Loadable::Error(error.to_string()),
    });
    Vec::new()
}

/// Ask for repository-level LFS/annex facts, coalescing with a running load.
pub(super) fn request_large_file_support_effect(repo_state: &mut RepoState) -> Option<Effect> {
    repo_state
        .loads_in_flight
        .request(LoadKind::LargeFileSupport)
        .then_some(Effect::LoadLargeFileSupport {
            repo_id: repo_state.id,
        })
}

pub(super) fn staged_status_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    result: std::result::Result<Vec<gitcomet_core::domain::FileStatus>, Error>,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        match result {
            Ok(next) => {
                let status_unchanged = matches!(&repo_state.staged_status, Loadable::Ready(prev) if prev.as_slice() == next.as_slice());
                if !status_unchanged {
                    repo_state.set_staged_status(Loadable::Ready(next));
                }
            }
            Err(e) => {
                let failed = error_loadable(inputs, repo_state, &e);
                repo_state.set_staged_status(failed);
            }
        }
        StatusLane::Staged.finish(repo_state, &mut effects);
        effects.extend(super::util::replan_one_sided_change(inputs, repo_state));
    }
    effects
}

enum StatusLane {
    Worktree,
    Staged,
}

impl StatusLane {
    fn finish(self, repo_state: &mut RepoState, effects: &mut Vec<Effect>) {
        let kind = match self {
            Self::Worktree => LoadKind::WorktreeStatus,
            Self::Staged => LoadKind::StagedStatus,
        };
        // A pending request means a refresh was coalesced while this load was in flight — a genuine
        // external change or a just-completed action. Always replay it, even when the loaded payload
        // matches what is currently displayed: the in-flight load may have read the working tree or
        // index just *before* the change landed, so the coalesced refresh is the only chance to
        // observe it. Suppressing it on an unchanged payload (as a previous revision did) drops real
        // external changes and leaves stale entries in the uncommitted view.
        //
        // This cannot self-sustain a refresh loop: status reads are read-only (the gix backend's
        // `maybe_persist_*` helpers never rewrite `.git/index`, and worktree reads emit only ignored
        // `Access` events), so a completed status load never manufactures the filesystem event that
        // would set `pending` again.
        if repo_state.loads_in_flight.finish(kind) {
            let repo_id = repo_state.id;
            effects.push(match self {
                Self::Worktree => Effect::Status(StatusEffect::LoadWorktreeStatus { repo_id }),
                Self::Staged => Effect::Status(StatusEffect::LoadStagedStatus { repo_id }),
            });
        }
        super::util::append_ready_line_stats_effect(repo_state, effects);
    }
}

/// Clear conflict-file/session state when the tracked conflict path is no longer
/// present as an unresolved conflict in status.
pub(super) fn clear_resolved_conflict_context(repo_state: &mut crate::model::RepoState) {
    use crate::model::ResolutionReload;
    let Some(conflict_path) = repo_state.conflict_state.conflict_file_path.as_ref() else {
        return;
    };
    let still_conflicted = repo_state.worktree_status_entries().is_none_or(|status| {
        status
            .iter()
            .any(|entry| entry.path == *conflict_path && entry.kind == FileStatusKind::Conflicted)
    });
    if still_conflicted {
        return;
    }
    match &repo_state.conflict_state.resolution_reload {
        Some(ResolutionReload::Pending(_)) => return,
        Some(ResolutionReload::Loaded(id, _)) => {
            repo_state.conflict_state.resolution_reload = Some(ResolutionReload::Resolved(*id));
        }
        _ => {}
    }

    repo_state.set_conflict_file_path(None);
    repo_state.set_conflict_file_load_mode(ConflictFileLoadMode::CurrentOnly);
    repo_state.set_conflict_file(Loadable::NotLoaded);
    repo_state.conflict_state.session_pending_restore = None;
    repo_state.set_conflict_session(None);
    repo_state.set_conflict_hide_resolved(false);
}

pub(super) fn head_branch_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    result: std::result::Result<String, Error>,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        let head_branch = match result {
            Ok(v) => {
                if v == "HEAD" {
                    if repo_state.detached_head_commit.is_none()
                        && let Some(page) = repo_state
                            .history_state
                            .head_first_page(repo_state.history_state.history_scope)
                    {
                        repo_state
                            .set_detached_head_commit(page.commits.first().map(|c| c.id.clone()));
                    }
                } else {
                    repo_state.set_detached_head_commit(None);
                }
                Loadable::Ready(v)
            }
            Err(e) => error_loadable(inputs, repo_state, &e),
        };
        // Another branch can track other LFS patterns or be an annex adjusted
        // branch, whether a GitComet checkout or a terminal moved HEAD.
        let moved = matches!(
            (&repo_state.head_branch, &head_branch),
            (Loadable::Ready(before), Loadable::Ready(after)) if before != after
        );
        repo_state.set_head_branch(head_branch);
        if repo_state.loads_in_flight.finish(LoadKind::HeadBranch) {
            effects.push(Effect::References(ReferenceEffect::LoadHeadBranch {
                repo_id,
            }));
        }
        if moved && let Some(effect) = request_large_file_support_effect(repo_state) {
            effects.push(effect);
        }
        effects.extend(super::commit_authors::request(
            repo_state,
            state.commit_identity_resolver_installed,
        ));
    }
    effects
}

pub(super) fn head_tracking_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    result: std::result::Result<gitcomet_core::domain::HeadTracking, Error>,
) -> Vec<Effect> {
    let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    let background = repo
        .loads_in_flight
        .is_background(LoadKind::UpstreamDivergence);
    if let Some(effect) = finish_upstream_refresh(repo, repo_id) {
        return vec![effect];
    }
    match result {
        Ok(tracking) => set_head_tracking(repo, tracking, inputs.now(), TrackingSource::Handle),
        Err(error) => {
            repo.tracking.mark_stale();
            apply_upstream_divergence_result(inputs, repo, background, Err(error));
        }
    }
    Vec::new()
}

pub(super) enum TrackingSource {
    Handle,
    Sweep,
}

/// A read counts as last-known while the fetch that would confirm it runs,
/// failed, or left out the remote it follows.
pub(super) fn set_head_tracking(
    repo: &mut crate::model::RepoState,
    tracking: gitcomet_core::domain::HeadTracking,
    checked_at: std::time::SystemTime,
    source: TrackingSource,
) {
    use crate::model::{RepoTrackingSnapshot, RepoTrackingState};
    repo.set_missing_on_disk(false);
    let divergence = tracking.divergence();
    let snapshot = RepoTrackingSnapshot {
        tracking,
        checked_at,
    };
    let next = if matches!(
        repo.auto_fetch.status,
        crate::model::AutoFetchStatus::Running | crate::model::AutoFetchStatus::Failed { .. }
    ) || super::auto_fetch::skipped_upstream(repo, &snapshot.tracking)
    {
        RepoTrackingState::Stale(snapshot)
    } else {
        RepoTrackingState::Current(snapshot)
    };
    // Handle reads always invalidate an outstanding sweep, even at the
    // same count. A sweep that only refreshed the timestamp need not.
    let unchanged = matches!(source, TrackingSource::Sweep)
        && matches!((&repo.tracking, &next),
            (RepoTrackingState::Current(old), RepoTrackingState::Current(new))
                if old.tracking == new.tracking)
        && repo.upstream_divergence == Loadable::Ready(divergence);
    repo.tracking = next;
    if !unchanged {
        repo.set_upstream_divergence(Loadable::Ready(divergence));
    }
}

pub(super) fn upstream_divergence_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    result: std::result::Result<Option<UpstreamDivergence>, Error>,
) -> Vec<Effect> {
    let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    let background = repo
        .loads_in_flight
        .is_background(LoadKind::UpstreamDivergence);
    if let Some(effect) = finish_upstream_refresh(repo, repo_id) {
        return vec![effect];
    }
    repo.tracking = crate::model::RepoTrackingState::Unknown;
    apply_upstream_divergence_result(inputs, repo, background, result);
    Vec::new()
}

fn finish_upstream_refresh(repo: &mut crate::model::RepoState, repo_id: RepoId) -> Option<Effect> {
    repo.loads_in_flight
        .finish(LoadKind::UpstreamDivergence)
        .then(|| {
            repo.tracking.mark_stale();
            Effect::References(ReferenceEffect::LoadUpstreamDivergence { repo_id })
        })
}

fn apply_upstream_divergence_result(
    inputs: &ReducerInputs,
    repo: &mut crate::model::RepoState,
    background: bool,
    result: std::result::Result<Option<UpstreamDivergence>, Error>,
) {
    if super::auto_fetch::has_quiet_failure(inputs, repo, background, &result) {
        return;
    }
    let value = match result {
        Ok(value) => Loadable::Ready(value),
        Err(error) => error_loadable(inputs, repo, &error),
    };
    repo.set_upstream_divergence(value);
}

pub(super) fn tags_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    result: std::result::Result<Vec<Tag>, Error>,
) -> Vec<Effect> {
    let result = match result {
        Err(error)
            if matches!(
                error.kind(),
                gitcomet_core::error::ErrorKind::Unsupported(_)
            ) =>
        {
            Ok(Vec::new())
        }
        result => result,
    };
    let mut effects = Vec::new();
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        let background = repo_state.loads_in_flight.is_background(LoadKind::Tags);
        if !super::auto_fetch::has_quiet_failure(inputs, repo_state, background, &result) {
            let tags = match result {
                Ok(v) => Loadable::Ready(v),
                Err(e) => {
                    if matches!(e.kind(), gitcomet_core::error::ErrorKind::Cancelled) {
                        Loadable::NotLoaded
                    } else {
                        error_loadable(inputs, repo_state, &e)
                    }
                }
            };
            repo_state.set_tags(tags);
        }
        if repo_state.loads_in_flight.finish(LoadKind::Tags) {
            effects.push(Effect::References(ReferenceEffect::LoadTags { repo_id }));
        }
    }
    effects.extend(super::history_filter::clear_missing_history_focus(
        state,
        repo_id,
        super::history_filter::FocusRefList::Tags,
    ));
    effects
}

pub(super) fn remote_tags_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    result: std::result::Result<Vec<RemoteTag>, Error>,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        let remote_tags = match result {
            Ok(v) => Loadable::Ready(v),
            Err(e) => {
                if matches!(e.kind(), gitcomet_core::error::ErrorKind::Unsupported(_)) {
                    Loadable::Ready(Vec::new())
                } else if matches!(e.kind(), gitcomet_core::error::ErrorKind::Cancelled) {
                    Loadable::NotLoaded
                } else {
                    error_loadable(inputs, repo_state, &e)
                }
            }
        };
        repo_state.set_remote_tags(remote_tags);
        if repo_state.loads_in_flight.finish(LoadKind::RemoteTags) {
            effects.push(Effect::References(ReferenceEffect::LoadRemoteTags {
                repo_id,
            }));
        }
    }
    effects
}

pub(super) fn stashes_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    result: std::result::Result<crate::model::LoadedStashes, Error>,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        let stashes = match result {
            Ok(v) => Loadable::Ready(v),
            Err(e) => error_loadable(inputs, repo_state, &e),
        };
        repo_state.set_stashes(stashes);
        if repo_state.loads_in_flight.finish(LoadKind::Stashes) {
            effects.push(Effect::LoadStashes {
                repo_id,
                limit: STASH_LIST_LIMIT,
            });
        }
    }
    effects
}

pub(super) fn reflog_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    result: std::result::Result<Vec<ReflogEntry>, Error>,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        let next = match result {
            Ok(v) => Loadable::Ready(v),
            Err(e) => error_loadable(inputs, repo_state, &e),
        };
        repo_state.set_reflog(next);
        if repo_state.loads_in_flight.finish(LoadKind::Reflog) {
            effects.push(Effect::LoadReflog {
                repo_id,
                limit: REFLOG_LIMIT,
            });
        }
    }
    effects
}

/// Validates the current multi-selection against the loaded log and HEAD.
/// This is the single reducer-side gate for every squash entry point.
pub(super) fn squash_plan_for_repo(
    repo_state: &RepoState,
) -> Option<gitcomet_core::squash::SquashPlan> {
    repo_state.history_squash_plan()
}

pub(super) fn prepare_squash(state: &mut AppState, repo_id: RepoId) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    let Some(plan) = squash_plan_for_repo(repo_state) else {
        repo_state.history_state.squash_preview_pending = None;
        repo_state.set_squash_preview(Loadable::NotLoaded);
        return Vec::new();
    };

    repo_state.history_state.squash_preview_pending =
        Some((plan.oldest.clone(), plan.head.clone()));
    repo_state.set_squash_preview(Loadable::Loading);
    vec![Effect::LoadSquashMessagePreview {
        repo_id,
        oldest: plan.oldest,
        head: plan.head,
    }]
}

pub(super) fn squash_message_preview_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    oldest: CommitId,
    head: CommitId,
    result: std::result::Result<String, Error>,
) -> Vec<Effect> {
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        // Accept the result only if it still matches the range we last asked
        // for. Keying off the recorded request (not the live plan) means a
        // transiently-invalid plan — e.g. HEAD momentarily unresolved during a
        // concurrent reload — does not drop the result and strand the preview
        // on Loading forever.
        let matches_request = repo_state.history_state.squash_preview_pending.as_ref()
            == Some(&(oldest.clone(), head.clone()));
        if matches_request {
            repo_state.history_state.squash_preview_pending = None;
            let value = match result {
                Ok(message) => {
                    let gitcomet_core::commit_message::CommitMessageParts {
                        summary: subject,
                        body,
                    } = gitcomet_core::commit_message::split(&message);
                    Loadable::Ready(crate::model::SquashPreview {
                        oldest,
                        head,
                        subject,
                        body,
                    })
                }
                Err(e) => error_loadable(inputs, repo_state, &e),
            };
            repo_state.set_squash_preview(value);
        }
    }
    Vec::new()
}

pub(super) struct SquashRebaseSetup {
    pub base: String,
    pub actual_head: CommitId,
    pub selected_ids: Vec<CommitId>,
    pub reword_id: CommitId,
    pub message: String,
    pub count: usize,
}

pub(super) fn squash_rebase_setup_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    setup: SquashRebaseSetup,
    result: std::result::Result<Vec<InteractiveRebaseEntry>, Error>,
) -> Vec<Effect> {
    let SquashRebaseSetup {
        base,
        actual_head,
        selected_ids,
        reword_id,
        message,
        count,
    } = setup;
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };

    let entries = match result {
        Ok(entries) => entries,
        Err(e) => {
            push_diagnostic(inputs, repo_state, DiagnosticKind::Error, e.to_string());
            push_notification(
                inputs,
                state,
                AppNotificationKind::Error,
                format!("Failed to load commits for squash rebase: {e}"),
            );
            return Vec::new();
        }
    };

    let selected_strs: FxHashSet<&str> = selected_ids.iter().map(|id| id.as_ref()).collect();

    // The list loaded asynchronously, so re-validate it against the plan the
    // user confirmed before rewriting history. `git log --reverse base..HEAD`
    // yields commits oldest-first, so the last entry is the live HEAD.
    let head_unchanged = entries
        .last()
        .is_some_and(|e| e.commit_id == actual_head.as_ref());

    let mut matched = 0usize;
    let mut reword_found = false;
    let todo: Vec<InteractiveRebaseEntry> = entries
        .into_iter()
        .map(|mut entry| {
            if entry.commit_id == reword_id.as_ref() {
                entry.action = InteractiveRebaseAction::Reword;
                entry.new_message = Some(message.clone());
                reword_found = true;
                matched += 1;
            } else if selected_strs.contains(entry.commit_id.as_str()) {
                entry.action = InteractiveRebaseAction::Fixup;
                matched += 1;
            }
            entry
        })
        .collect();

    // Every selected commit must appear exactly once in the live range and the
    // oldest must have become the reword anchor; otherwise HEAD moved or the
    // range drifted between confirmation and now, and rewriting would either be
    // a silent no-op or touch the wrong commits. `matched == count` also
    // catches a selection count that disagrees with what was actually planned.
    if !head_unchanged || !reword_found || matched != count {
        push_notification(
            inputs,
            state,
            AppNotificationKind::Warning,
            "Squash cancelled: the selected commits are no longer squashable.".to_string(),
        );
        return Vec::new();
    }

    super::begin_local_action(state, repo_id);
    vec![Effect::RepoCommand(RepoCommandEffect::InteractiveRebase {
        repo_id,
        base,
        entries: todo,
        // Automated squash rebase — no editor window; reports as "Rebase".
        interactive: false,
    })]
}

/// Start revealing a commit referenced from elsewhere.
///
/// The reference is remembered and resolved off-thread. Selecting only happens
/// once it resolves, so a reference that turns out to be a build id or a Gerrit
/// change id never sends the log walking.
pub(super) fn reveal_commit(
    state: &mut AppState,
    repo_id: RepoId,
    reference: CommitId,
    request: u64,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    repo_state.begin_reveal(reference.clone(), request);
    vec![Effect::ResolveCommitForReveal { repo_id, reference }]
}

/// History found no row for the commit the reveal resolved to: its details
/// stay open, held through reloads, and a note says why no row is selected.
pub(super) fn commit_outside_log(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    commit_id: CommitId,
) -> Vec<Effect> {
    let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    // A report about any other commit belongs to a reveal already replaced.
    if repo.history_state.revealed_commit() != Some(&commit_id) {
        return Vec::new();
    }
    repo.clear_reveal_target();
    hold_restored_selection(repo);
    let short = commit_id.short();
    push_notification(
        inputs,
        state,
        AppNotificationKind::Info,
        format!(
            "Showing details for {short}. Commits outside the visible refs or filters have no graph row."
        ),
    );
    Vec::new()
}

pub(super) fn finish_commit_reveal(state: &mut AppState, repo_id: RepoId) -> Vec<Effect> {
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        repo_state.clear_reveal_target();
    }
    Vec::new()
}

/// Ask what commit `reference` names, for the Reveal Commit dialog's preview.
///
/// Nothing is selected here — that is `reveal_commit`'s job. A failure is left
/// in the lookup for the dialog to render inline rather than raised as a
/// notification, because a half-typed reference not resolving is the normal
/// case while the user is still typing.
pub(super) fn resolve_commit_lookup(
    state: &mut AppState,
    repo_id: RepoId,
    reference: CommitId,
    purpose: crate::model::CommitLookupPurpose,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    let request = repo_state.begin_commit_lookup(purpose, reference.clone());
    vec![Effect::ResolveCommitLookup {
        repo_id,
        reference,
        purpose,
        request,
    }]
}

pub(super) fn commit_lookup_resolved(
    state: &mut AppState,
    repo_id: RepoId,
    reference: CommitId,
    request: u64,
    purpose: crate::model::CommitLookupPurpose,
    result: std::result::Result<Commit, Error>,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    // A reply for a reference the user has already typed past.
    if repo_state.commit_lookup_mut(purpose).reference.as_ref() != Some(&reference) {
        return Vec::new();
    }
    let value = match result {
        Ok(commit) => Loadable::Ready(commit),
        Err(e) => Loadable::Error(e.to_string()),
    };
    repo_state.finish_commit_lookup(purpose, request, value);
    Vec::new()
}

pub(super) fn commit_reveal_resolved(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    reference: CommitId,
    result: std::result::Result<CommitDetails, Error>,
) -> Vec<Effect> {
    let signature_formats = if state.active_repo == Some(repo_id) {
        state.signature_verification_formats()
    } else {
        gitcomet_core::domain::SignatureFormats::NONE
    };
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    // A reply for a reveal the user has already left behind.
    if repo_state.history_state.reveal_target.as_ref() != Some(&reference) {
        return Vec::new();
    }

    let details = match result {
        Ok(details) => details,
        Err(e) => {
            repo_state.clear_reveal_target();
            push_notification(
                inputs,
                state,
                crate::model::AppNotificationKind::Warning,
                format!("Could not find commit {reference}: {e}"),
            );
            return Vec::new();
        }
    };

    // Publish the details before selecting: the selection path then sees them
    // already loaded and does not ask git for the same commit twice.
    let commit_id = details.id.clone();
    repo_state.resolve_reveal(commit_id.clone());
    repo_state.set_commit_details(Loadable::Ready(Arc::new(details)));
    let signature_effect = super::util::verify_commit_signatures_effect(
        signature_formats,
        repo_state,
        repo_id,
        [commit_id.clone()],
    );
    let mut effects = select_commit(inputs, state, repo_id, commit_id);
    effects.extend(signature_effect);
    effects
}

pub(super) fn commit_details_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    commit_id: CommitId,
    result: std::result::Result<CommitDetails, Error>,
) -> Vec<Effect> {
    let signature_formats = if state.active_repo == Some(repo_id) {
        state.signature_verification_formats()
    } else {
        gitcomet_core::domain::SignatureFormats::NONE
    };
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id)
        && repo_state.history_state.selected_commit.as_ref() == Some(&commit_id)
    {
        let selected_target = repo_state.diff_state.diff_target.clone();
        let previous_plan = selected_target
            .as_ref()
            .map(|target| selected_diff_load_plan(inputs, repo_state, target));
        let value = match result {
            Ok(v) => Loadable::Ready(Arc::new(v)),
            Err(e) => error_loadable(inputs, repo_state, &e),
        };
        repo_state.set_commit_details(value);
        super::diff_selection::resume_restored_stream(inputs, repo_state);
        let session_effects = super::diff_session::record_one_sided_sides(repo_state);

        // The selected commit is usually a log row, but a reveal or a link menu
        // can select one the loaded page does not contain.
        let signature_effect = super::util::verify_commit_signatures_effect(
            signature_formats,
            repo_state,
            repo_id,
            [commit_id.clone()],
        );

        let mut effects = session_effects;
        let follow = super::diff_follow::settle_loaded(repo_state);
        // Only the diff's own commit lists how to load it; another commit's
        // details would plan it as an unknown file.
        if follow.is_none()
            && let Some(target @ gitcomet_core::domain::DiffTarget::Commit { .. }) = selected_target
            && repo_state.history_state.listed_files(&target).is_some()
        {
            let next_plan = selected_diff_load_plan(inputs, repo_state, &target);
            if previous_plan != Some(next_plan) {
                apply_selected_diff_load_plan_state(repo_state, next_plan);
                repo_state.bump_diff_state_rev();
                effects.extend(diff_reload_effects(inputs, repo_state, repo_id, target));
            }
        }
        effects.extend(signature_effect);
        if let Some(target) = follow {
            effects.extend(super::diff_selection::select_diff(
                inputs, state, repo_id, target,
            ));
        }
        return effects;
    }
    Vec::new()
}

pub(super) fn commit_signatures_verified(
    state: &mut AppState,
    repo_id: RepoId,
    epoch: u64,
    batch: u64,
    result: std::result::Result<Vec<(CommitId, CommitSignature)>, Error>,
) -> Vec<Effect> {
    let signature_formats = state.signature_verification_formats();
    if signature_formats.is_empty() {
        return Vec::new();
    }
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    if repo_state.history_state.commit_signatures_epoch != epoch
        || !repo_state.history_state.commit_signatures_in_flight
        || repo_state.history_state.commit_signatures_batch != batch
    {
        return Vec::new();
    }
    repo_state.history_state.commit_signatures_in_flight = false;
    // A failure here is a missing badge, not something worth a diagnostic
    // toast: signing is optional and gpg may simply be unavailable.
    if let Ok(verified) = result {
        repo_state.merge_commit_signatures(verified);
    }
    if state.active_repo != Some(repo_id) {
        return Vec::new();
    }
    super::util::verify_commit_signatures_effect(signature_formats, repo_state, repo_id, [])
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests;
