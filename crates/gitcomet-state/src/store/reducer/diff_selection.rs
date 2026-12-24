use super::actions_emit_effects::invalidate_loaded_blame;
use super::conflict_load::{
    start_conflict_target_reload, start_conflict_target_reload_with_mode,
    start_current_conflict_target_reload,
};
use super::util::{
    SelectedConflictTarget, SelectedDiffLoadPlan, apply_selected_diff_load_plan_state,
    diff_target_is_submodule, diff_target_preview_flags, error_loadable, selected_conflict_target,
    selected_diff_load_plan,
};
use crate::model::{
    AppState, ComparisonSource, ConflictFileLoadMode, DiagnosticKind, DiffSelectionMode,
    FileEditReturnView, InlineSubmoduleDiffEntry, InlineSubmoduleDiffState, Loadable,
    RangeSelection, RepoId, RepoState, ViewHistoryEntry, submodule_inline_diff_entries,
};
use crate::msg::Effect;
use crate::msg::RepoCommandEffect;
use crate::store::reducer::prepared::ReducerInputs;
use gitcomet_core::domain::{
    Diff, DiffArea, DiffPreviewTextFile, DiffPreviewTextSide, DiffTarget, FileDiffImage,
    FileDiffText, FileSource, SubmoduleDiffSummary,
};
use gitcomet_core::error::Error;
use smallvec::SmallVec;
use std::sync::Arc;

pub(crate) const SELECT_DIFF_INLINE_EFFECT_CAPACITY: usize = 3;
pub(crate) type SelectDiffEffects = SmallVec<[Effect; SELECT_DIFF_INLINE_EFFECT_CAPACITY]>;

fn clear_inline_submodule_diff_state(
    repo_state: &mut RepoState,
) -> Option<InlineSubmoduleDiffState> {
    repo_state.diff_state.inline_submodule_diff.take()
}

fn next_inline_submodule_diff_rev(repo_state: &mut RepoState) -> u64 {
    let rev = repo_state
        .diff_state
        .inline_submodule_diff_rev
        .wrapping_add(1);
    repo_state.diff_state.inline_submodule_diff_rev = rev;
    rev
}

fn inline_submodule_entry_index(
    entries: &[InlineSubmoduleDiffEntry],
    target: &DiffTarget,
) -> Option<usize> {
    entries.iter().position(|entry| &entry.target == target)
}

fn inline_submodule_selected_diff_load_plan(target: &DiffTarget) -> SelectedDiffLoadPlan {
    let supports_file = matches!(
        target,
        DiffTarget::WorkingTree { .. }
            | DiffTarget::Commit { .. }
            | DiffTarget::CommitRange { path: Some(_), .. }
    );
    let preview = diff_target_preview_flags(target);

    SelectedDiffLoadPlan {
        load_patch_diff: supports_file,
        load_file_text: supports_file && preview.reads_text(),
        preview_text_side: None,
        one_sided_side: None,
        load_submodule_summary: false,
        load_file_image: supports_file && preview.wants_image,
    }
}

fn apply_inline_submodule_diff_load_plan_state(
    inline: &mut InlineSubmoduleDiffState,
    load_plan: SelectedDiffLoadPlan,
) {
    inline.diff_rev = 0;
    inline.diff = if load_plan.load_patch_diff {
        Loadable::Loading
    } else {
        Loadable::NotLoaded
    };
    inline.diff_file_rev = 0;
    inline.diff_file = if load_plan.load_file_text {
        Loadable::Loading
    } else {
        Loadable::NotLoaded
    };
    inline.diff_file_image = if load_plan.load_file_image {
        Loadable::Loading
    } else {
        Loadable::NotLoaded
    };
}

fn push_inline_submodule_diff_load_effects(
    repo_id: RepoId,
    inline_rev: u64,
    load_plan: SelectedDiffLoadPlan,
    effects: &mut SelectDiffEffects,
) {
    if load_plan.load_patch_diff {
        effects.push(Effect::LoadInlineSubmoduleSelectedDiff {
            repo_id,
            inline_rev,
        });
    }
    if load_plan.load_file_text {
        effects.push(Effect::LoadInlineSubmoduleSelectedDiffFile {
            repo_id,
            inline_rev,
        });
    }
    if load_plan.load_file_image {
        effects.push(Effect::LoadInlineSubmoduleSelectedDiffFileImage {
            repo_id,
            inline_rev,
        });
    }
}

/// What the main content pane shows for a freshly selected target. Passed
/// through every selection path so no route can leave the two view flags on
/// `DiffState` disagreeing — in particular so a plain diff selection always
/// leaves edit mode behind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ContentViewMode {
    /// A diff of the target (or the conflict resolver, when it is conflicted).
    Diff,
    /// The whole file, syntax highlighted, read-only.
    Preview,
    /// The whole file, editable. Only reachable for `WorkingTree` targets.
    Edit,
}

impl ContentViewMode {
    /// Both file-content modes render the file rather than a patch.
    fn is_content_view(self) -> bool {
        matches!(self, Self::Preview | Self::Edit)
    }
}

/// Who put a target on screen: the user asking for it, or the diff stream
/// reporting the file being viewed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SelectionOrigin {
    Request,
    /// `request` is the selection request the reporting frame had seen.
    StreamViewed {
        request: u64,
    },
}

pub(super) fn select_diff(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    target: DiffTarget,
) -> Vec<Effect> {
    let mut effects = SelectDiffEffects::new();
    fill_select_diff_inline(
        inputs,
        state,
        repo_id,
        target,
        ContentViewMode::Diff,
        &mut effects,
    );
    effects.into_vec()
}

/// Selects the stream's viewed file without a history step or a scroll request.
/// A file the stream shows as a card (a conflict, a submodule) is not
/// selected, so scrolling past one never opens the resolver; it leaves the
/// stream with no selected file instead, so no file action reaches the file
/// viewed before it. A report from before the latest request is dropped.
pub(super) fn stream_viewed_changed(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    target: DiffTarget,
    request: u64,
) -> Vec<Effect> {
    let mut effects = SelectDiffEffects::new();
    admit_selection(
        inputs,
        state,
        repo_id,
        target,
        ContentViewMode::Diff,
        SelectionOrigin::StreamViewed { request },
        &mut effects,
    );
    effects.into_vec()
}

fn enter_stream(repo: &mut RepoState, scope: crate::model::StreamScope) {
    repo.diff_state.selection_request_rev = repo.diff_state.selection_request_rev.wrapping_add(1);
    repo.diff_state.release_selected_content();
    repo.diff_state.set_stream_scope(Some(scope));
}

fn awaiting_stream_list(repo: &RepoState, target: &DiffTarget) -> bool {
    let history = &repo.history_state;
    match target {
        DiffTarget::WorkingTree {
            area,
            worktree: None,
            ..
        } => {
            let lane = match area {
                DiffArea::Staged => &repo.staged_status,
                DiffArea::Unstaged => &repo.worktree_status,
            };
            repo.status_entries_for_area(*area).is_none()
                && !matches!(lane, Loadable::Error(_))
                && !matches!(repo.status, Loadable::Error(_))
        }
        DiffTarget::Commit { commit_id, .. } => {
            history.selected_commit.as_ref() == Some(commit_id)
                && !matches!(history.commit_details, Loadable::Error(_))
                && history.listed_files(target).is_none()
        }
        DiffTarget::CommitRange {
            to_commit_id,
            path: Some(_),
            ..
        } => {
            history
                .range_selection
                .as_ref()
                .is_some_and(|range| &range.to == to_commit_id)
                && matches!(history.range_files, Loadable::NotLoaded | Loadable::Loading)
        }
        _ => false,
    }
}

fn wait_for_stream_list(repo: &mut RepoState) {
    if !repo.diff_state.content_preview
        && repo.diff_state.stream_scope.is_none()
        && let Some(target) = &repo.diff_state.diff_target
        && awaiting_stream_list(repo, target)
    {
        repo.navigation.restoring_stream = repo.navigation.history_entry();
    }
}

pub(super) fn resume_restored_stream(inputs: &ReducerInputs, repo: &mut RepoState) {
    let Some(entry) = repo.navigation.restoring_stream else {
        return;
    };
    let Some(target) = &repo.diff_state.diff_target else {
        return;
    };
    if awaiting_stream_list(repo, target) {
        return;
    }
    repo.navigation.restoring_stream = None;
    if repo.navigation.history_entry() == Some(entry)
        && !repo.diff_state.content_preview
        && repo.diff_state.inline_submodule_diff.is_none()
        && let Some(scope) = repo.stream_scope(target)
        && !diff_target_is_submodule(inputs, repo, target)
    {
        enter_stream(repo, scope);
    }
}

/// Switches between one file at a time and the stream. Entering hands each
/// selection the stream owns to it; leaving loads the active selection again,
/// and other tabs reload theirs when activated.
pub(super) fn set_diff_selection_mode(
    inputs: &ReducerInputs,
    state: &mut AppState,
    mode: DiffSelectionMode,
) -> Vec<Effect> {
    if state.diff_selection_mode == mode {
        return Vec::new();
    }
    state.diff_selection_mode = mode;
    let mut reload = None;
    for repo in &mut state.repos {
        repo.navigation.restoring_stream = None;
        match mode {
            DiffSelectionMode::Stream => {
                // A summary on screen is a submodule's, including one only
                // its `.git` marker revealed when it was selected.
                let summarized = !matches!(repo.diff_state.submodule_summary, Loadable::NotLoaded);
                let scope = repo
                    .diff_state
                    .diff_target
                    .as_ref()
                    .filter(|_| !repo.diff_state.content_preview && !summarized)
                    .and_then(|target| repo.stream_scope(target));
                if let Some(scope) = scope {
                    enter_stream(repo, scope);
                } else {
                    repo.diff_state.set_stream_scope(None);
                    wait_for_stream_list(repo);
                }
            }
            DiffSelectionMode::Single => {
                if repo.diff_state.stream_scope.is_none() {
                    continue;
                }
                repo.diff_state.set_stream_scope(None);
                if state.active_repo == Some(repo.id) {
                    reload = repo
                        .diff_state
                        .diff_target
                        .clone()
                        .map(|target| (repo.id, target));
                }
            }
        }
    }
    let Some((repo_id, target)) = reload else {
        return Vec::new();
    };
    select_diff(inputs, state, repo_id, target)
}

/// Open `source`/`path` as a full-content file preview in the main pane,
/// reusing the added/removed-file preview renderer (no diff, no green/red).
pub(super) fn open_file_content(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    source: FileSource,
    path: std::path::PathBuf,
) -> Vec<Effect> {
    let Some(target) = content_view_target(source.clone(), path.clone(), None) else {
        return Vec::new();
    };
    remember_file_content(state, repo_id, source, path);
    let mut effects = SelectDiffEffects::new();
    fill_select_diff_inline(
        inputs,
        state,
        repo_id,
        target,
        ContentViewMode::Preview,
        &mut effects,
    );
    effects.into_vec()
}

pub(super) fn remember_file_content(
    state: &mut AppState,
    repo_id: RepoId,
    source: FileSource,
    path: std::path::PathBuf,
) {
    if let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) {
        repo.navigation.view_history.record(ViewHistoryEntry {
            source,
            path,
            old_path: None,
        });
    }
}

/// Open `path` as an editable buffer over the file on disk.
///
/// `source` only decides which file-version history entry is recorded — the
/// target is always the working tree, because the editor edits the workspace
/// copy even when the action was invoked from a commit's file list. Returns no
/// effects for sources that have no working-tree file.
pub(super) fn open_file_editor(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    path: std::path::PathBuf,
) -> Vec<Effect> {
    let return_view = state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .and_then(|repo| {
            if repo.diff_state.edit_mode {
                return repo.diff_state.edit_return_view.clone();
            }
            repo.diff_state
                .diff_target
                .clone()
                .map(|target| FileEditReturnView {
                    target,
                    content_preview: repo.diff_state.content_preview,
                })
        });
    let target = DiffTarget::working_tree(path.clone(), DiffArea::Unstaged);
    remember_file_content(state, repo_id, FileSource::WorkingDirectory, path);
    let mut effects = SelectDiffEffects::new();
    fill_select_diff_inline(
        inputs,
        state,
        repo_id,
        target,
        ContentViewMode::Edit,
        &mut effects,
    );
    if let Some(repo_state) = state.repos.iter_mut().find(|repo| repo.id == repo_id) {
        repo_state.diff_state.edit_return_view = return_view;
    }
    effects.into_vec()
}

pub(super) fn editor_return_target(repo: &RepoState) -> Option<(&DiffTarget, bool)> {
    if !repo.diff_state.edit_mode {
        return None;
    }
    match &repo.diff_state.edit_return_view {
        Some(view) => Some((&view.target, view.content_preview)),
        None if repo.navigation.removed_live_editor => None,
        None => repo
            .diff_state
            .diff_target
            .as_ref()
            .map(|target| (target, true)),
    }
}

/// Leave the editor and reload the view that was behind it.
///
/// Restores the diff or read-only content preview that opened the editor. When
/// there is no recorded origin (for example a restored legacy session), it
/// falls back to the read-only working-tree preview of the edited file.
pub(super) fn exit_diff_edit_mode(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    if !repo_state.diff_state.edit_mode {
        return Vec::new();
    }
    let (target, mode) = editor_return_target(repo_state)
        .map(|(target, preview)| {
            (
                Some(target.clone()),
                if preview {
                    ContentViewMode::Preview
                } else {
                    ContentViewMode::Diff
                },
            )
        })
        .unwrap_or((None, ContentViewMode::Preview));
    repo_state.diff_state.edit_return_view = None;

    let Some(target) = target else {
        repo_state.close_diff();
        return Vec::new();
    };

    if mode == ContentViewMode::Preview
        && let Some(entry) = view_history_entry_for_target(&target)
        && let Some(repo_state) = state.repos.iter_mut().find(|repo| repo.id == repo_id)
    {
        repo_state.navigation.view_history.seek_or_record(entry);
    }

    let mut effects = SelectDiffEffects::new();
    fill_select_diff_inline(inputs, state, repo_id, target, mode, &mut effects);
    effects.into_vec()
}

/// Map a `(source, path)` content view to its `DiffTarget`, with the rename
/// or copy source the commit's diff pairs `path` with. Returns `None` for
/// the unwired `Branch` source.
pub(super) fn content_view_target(
    source: gitcomet_core::domain::FileSource,
    path: std::path::PathBuf,
    old_path: Option<std::path::PathBuf>,
) -> Option<DiffTarget> {
    match source {
        gitcomet_core::domain::FileSource::WorkingDirectory => {
            Some(DiffTarget::working_tree(path, DiffArea::Unstaged))
        }
        gitcomet_core::domain::FileSource::Commit(commit_id) => {
            Some(DiffTarget::commit(commit_id, path).with_old_path(old_path))
        }
        // Branch file listing is not wired, so this is unreachable from the UI.
        gitcomet_core::domain::FileSource::Branch(_) => None,
    }
}

/// Reverse of [`content_view_target`]: the [`ViewHistoryEntry`] a file-content
/// `target` corresponds to, or `None` when `target` is not a file-content view
/// (range/full-tree diffs). Used to realign the viewer's file-version history
/// when a global navigation restores a file-content view.
fn view_history_entry_for_target(target: &DiffTarget) -> Option<ViewHistoryEntry> {
    match target {
        DiffTarget::Commit {
            commit_id,
            path,
            old_path,
            ..
        } => Some(ViewHistoryEntry {
            source: gitcomet_core::domain::FileSource::Commit(commit_id.clone()),
            path: path.clone(),
            old_path: old_path.clone(),
        }),
        DiffTarget::WorkingTree {
            path,
            area: DiffArea::Unstaged,
            ..
        } => Some(ViewHistoryEntry {
            source: gitcomet_core::domain::FileSource::WorkingDirectory,
            path: path.clone(),
            old_path: None,
        }),
        _ => None,
    }
}

/// Step the viewer's back/forward history and replay the resulting view without
/// recording it (so navigation doesn't mutate the stack).
pub(super) fn viewer_nav(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    dir: crate::model::ViewNavDir,
) -> Vec<Effect> {
    let target = {
        let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
            return Vec::new();
        };
        let Some(entry) = repo_state.navigation.view_history.step(dir) else {
            return Vec::new();
        };
        content_view_target(entry.source, entry.path, entry.old_path)
    };
    let Some(target) = target else {
        return Vec::new();
    };
    let mut effects = SelectDiffEffects::new();
    fill_select_diff_inline(
        inputs,
        state,
        repo_id,
        target,
        ContentViewMode::Preview,
        &mut effects,
    );
    effects.into_vec()
}

/// Shows what `snapshot` recorded of the main view: diff/file content or the
/// history log, the commit selection, a comparison and a worktree row.
pub(super) fn restore_main_view(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    snapshot: crate::model::MainViewSnapshot,
) -> Vec<Effect> {
    let mut effects: Vec<Effect> = Vec::new();

    let Some(repo) = state.repos.iter().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    // A step within a live comparison keeps its selection: a plain select would
    // collapse the selection that started it.
    let keeps_comparison = snapshot.range_selection.is_some()
        && RangeSelection::same_optional(
            repo.history_state.range_selection.as_ref(),
            snapshot.range_selection.as_ref(),
        )
        && repo.history_state.selected_commit == snapshot.selected_commit;

    // Restore the selected commit (history-log selection / commit details).
    match snapshot.selected_commit {
        Some(_) if keeps_comparison => {}
        Some(commit_id) => {
            effects = super::effects::select_commit(inputs, state, repo_id, commit_id);
            // A stale load for a different commit cannot supply this one's details.
            if effects.is_empty()
                && let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id)
            {
                effects = super::effects::reconcile_selected_commit_details(repo_state, repo_id);
            }
        }
        None => {
            if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
                // The setter also clears a comparison. Preserve it when the
                // commit selection already matches this navigation entry.
                if repo_state.history_state.selected_commit.is_some() {
                    repo_state.set_selected_commit(None);
                }
                repo_state.set_commit_details(Loadable::NotLoaded);
            }
        }
    }

    // Restore (or clear) a linked-worktree row selection. It is mutually
    // exclusive with the commit selection -- each setter clears the other -- so
    // it runs after the commit restore and only has the last word when the
    // snapshot actually named a worktree.
    {
        let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
            return effects;
        };
        // The snapshot supplies its own diff after restoring this selection.
        super::diff_follow::cancel(repo_state);
        if repo_state.history_state.worktree_selection != snapshot.worktree_selection {
            repo_state.set_worktree_selection(snapshot.worktree_selection.clone());
            if let Some(path) = snapshot.worktree_selection.clone() {
                repo_state.set_commit_details(Loadable::NotLoaded);
                // Only the selected worktree's changed files are carried in
                // state, so the restored row needs a scan to fetch its own.
                effects.extend(super::effects::request_worktree_dirty_path_effect(
                    repo_state, path,
                ));
            }
        }
    }

    // Restore the two-point comparison. This has to run before the diff-target
    // restore below: entering a comparison clears the diff pane, so doing it
    // afterwards would wipe the very target this step is meant to show.
    //
    // The multi-selection that may have started the comparison is not part of
    // the snapshot, so `compare_range` drops it and the restored view names
    // itself after the endpoints instead of "N commits selected". The files it
    // lists are the same either way — the endpoints are what the comparison is.
    // Measured again: restoring the commit above may have ended the comparison.
    let restore_range = state
        .repos
        .iter()
        .find(|r| r.id == repo_id)
        .is_some_and(|repo| {
            !RangeSelection::same_optional(
                repo.history_state.range_selection.as_ref(),
                snapshot.range_selection.as_ref(),
            )
        });
    if restore_range {
        match snapshot.range_selection {
            Some(range) => effects.extend(super::effects::compare_range_with_options(
                state,
                repo_id,
                range.from,
                range.to,
                range.from_label,
                range.to_label,
                range.options,
                ComparisonSource::Explicit,
            )),
            None => {
                if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
                    repo_state.clear_range_comparison();
                }
            }
        }
    }

    // Restore the main content target: a diff/file view, or the history log.
    match snapshot.diff_target {
        Some(target) => {
            // When this global step lands on a file-content view, realign the
            // viewer's file-version history (a separate stack) onto the file now
            // shown, so its prev/next-version buttons step relative to it instead
            // of a stale cursor left from earlier file opens.
            if snapshot.content_preview
                && let Some(entry) = view_history_entry_for_target(&target)
                && let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id)
            {
                repo_state.navigation.view_history.seek_or_record(entry);
            }
            let mut inline = SelectDiffEffects::new();
            // Edit mode is part of the destination, so a step can land in the
            // editor and a step away can leave it. `edit_mode` is only ever set
            // together with `content_preview`, so it is checked first.
            let mode = if snapshot.edit_mode {
                ContentViewMode::Edit
            } else if snapshot.content_preview {
                ContentViewMode::Preview
            } else {
                ContentViewMode::Diff
            };
            fill_select_diff_inline(inputs, state, repo_id, target, mode, &mut inline);
            if state.diff_selection_mode == DiffSelectionMode::Stream
                && mode == ContentViewMode::Diff
                && let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id)
            {
                wait_for_stream_list(repo);
            }
            effects.extend(inline.into_vec());
        }
        None => {
            effects.extend(clear_diff_selection(state, repo_id));
        }
    }

    effects
}

pub(super) fn fill_select_diff_inline(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    target: DiffTarget,
    mode: ContentViewMode,
    effects: &mut SelectDiffEffects,
) {
    admit_selection(
        inputs,
        state,
        repo_id,
        target,
        mode,
        SelectionOrigin::Request,
        effects,
    );
}

fn admit_selection(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    target: DiffTarget,
    mode: ContentViewMode,
    origin: SelectionOrigin,
    effects: &mut SelectDiffEffects,
) {
    let content_preview = mode.is_content_view();
    let streaming = state.diff_selection_mode == DiffSelectionMode::Stream;
    // A report is the open stream's, drawn since the latest request: one
    // from before the stream was dismissed, or before a click that has since
    // selected another file, selects nothing.
    if let SelectionOrigin::StreamViewed { request } = origin {
        let current = streaming
            && state
                .repos
                .iter()
                .find(|repo| repo.id == repo_id)
                .is_some_and(|repo| {
                    repo.diff_state.stream_scope.is_some()
                        && repo.diff_state.selection_request_rev == request
                });
        if !current {
            return;
        }
    }
    let working_tree = match &target {
        DiffTarget::WorkingTree { worktree: None, .. }
        | DiffTarget::CommitRange {
            to_commit_id: None, ..
        } => Some(repo_id),
        DiffTarget::WorkingTree {
            worktree: Some(path),
            ..
        } => state
            .repos
            .iter()
            .find(|repo| &repo.spec.workdir == path)
            .map(|repo| repo.id),
        DiffTarget::Commit { .. }
        | DiffTarget::CommitRange {
            to_commit_id: Some(_),
            ..
        } => None,
    };
    if working_tree.is_some_and(|repo_id| super::refuse_bare_worktree_action(state, repo_id)) {
        return;
    }
    // Classify before planning, not at the `SelectDiff` message: every route
    // that puts a working-tree path on screen — plain selection, the file
    // content/editor views, viewer and global back/forward — lands here, and
    // `selected_diff_load_plan` below reads the classification for staged
    // deletions. Filling it anywhere upstream leaves the navigation routes
    // rendering a removed submodule as an old-side text preview.
    super::cache_selected_deleted_gitlink(inputs, state, repo_id, &target);
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return;
    };
    // The stream loads what it owns; `withhold_stream_owned_loads` drops the
    // loads this selection plans below. A submodule is the single-file
    // view's: only it loads the summary.
    let stream_scope = (streaming && !content_preview)
        .then(|| {
            repo_state
                .stream_scope(&target)
                .filter(|_| !diff_target_is_submodule(inputs, repo_state, &target))
        })
        .flatten();
    if matches!(origin, SelectionOrigin::StreamViewed { .. })
        && stream_scope != repo_state.diff_state.stream_scope
    {
        // Another list's file selects nothing. A card of this stream has no
        // file to act on: the selection goes and the stream stays.
        if repo_state.stream_list_scope(&target) == repo_state.diff_state.stream_scope
            && repo_state.diff_state.diff_target.is_some()
        {
            repo_state.close_diff_keeping_stream();
        }
        return;
    }

    super::diff_follow::cancel(repo_state);
    clear_inline_submodule_diff_state(repo_state);
    repo_state.diff_state.content_preview = content_preview;
    repo_state.diff_state.edit_mode = mode == ContentViewMode::Edit;
    repo_state.navigation.removed_live_editor = false;
    if mode != ContentViewMode::Edit {
        repo_state.diff_state.edit_return_view = None;
    }
    if origin == SelectionOrigin::Request {
        repo_state.diff_state.selection_request_rev =
            repo_state.diff_state.selection_request_rev.wrapping_add(1);
    }
    if !content_preview && let Some(conflict_target) = selected_conflict_target(repo_state, &target)
    {
        repo_state.set_diff_target(Some(target.clone()));
        repo_state.diff_state.set_stream_scope(stream_scope);
        repo_state.diff_state.clear_loads();
        repo_state.bump_diff_state_rev();
        let conflict_effects = match conflict_target {
            SelectedConflictTarget::Current => start_current_conflict_target_reload(repo_state),
            SelectedConflictTarget::Path(path) => start_conflict_target_reload(repo_state, path),
        };
        debug_assert!(conflict_effects.len() <= SELECT_DIFF_INLINE_EFFECT_CAPACITY);
        effects.extend(conflict_effects);
        effects.extend(super::util::reload_selected_text_attributes(repo_state));
        return;
    }

    repo_state.set_diff_target(Some(target));
    repo_state.diff_state.set_stream_scope(stream_scope);
    adopt_section_text_override(repo_state);
    let load_plan = {
        let target = repo_state
            .diff_state
            .diff_target
            .as_ref()
            .expect("diff target set before load planning");
        selected_diff_load_plan(inputs, repo_state, target)
    };
    apply_selected_diff_load_plan_state(repo_state, load_plan);
    super::util::mark_text_attributes_loading(repo_state);
    repo_state.bump_diff_state_rev();

    effects.push(Effect::LoadSelectedDiff {
        repo_id,
        load_patch_diff: load_plan.load_patch_diff,
        load_file_text: load_plan.load_file_text,
        preview_text_side: load_plan.preview_text_side,
        load_submodule_summary: load_plan.load_submodule_summary,
        load_file_image: load_plan.load_file_image,
    });
    // Without an extension only the bytes say whether a file is an image.
    // The probe's answer is kept only when they do (`diff_file_image_loaded`).
    if let Some(target) = &repo_state.diff_state.diff_target
        && !load_plan.load_file_image
        && !load_plan.load_submodule_summary
        && super::util::probes_image_content(target)
    {
        effects.push(Effect::LoadDiffFileImage {
            repo_id,
            target: target.clone(),
        });
    }
}

/// A stream's section keeps reading its file with the user's override after
/// the selection moves off it. Selecting the file again takes that override
/// back, so the pane names the encoding the section shows.
fn adopt_section_text_override(repo_state: &mut RepoState) {
    if repo_state.diff_state.stream_scope.is_none() || repo_state.diff_state.text_override.is_some()
    {
        return;
    }
    let Some(path) = repo_state
        .diff_state
        .diff_target
        .as_ref()
        .and_then(DiffTarget::file_path)
    else {
        return;
    };
    let Some(open) = repo_state.diff_state.stream_override_for(path) else {
        return;
    };
    repo_state.diff_state.text_override = Some(open);
    repo_state.bump_text_override_rev();
}

pub(super) fn select_conflict_diff(
    state: &mut AppState,
    repo_id: RepoId,
    path: std::path::PathBuf,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };

    clear_inline_submodule_diff_state(repo_state);
    repo_state.diff_state.content_preview = false;
    repo_state.diff_state.edit_mode = false;
    repo_state.diff_state.edit_return_view = None;
    // The merge tool takes a conflict: no stream owns it or withholds its loads.
    repo_state.diff_state.set_stream_scope(None);

    let target = DiffTarget::working_tree(path.clone(), DiffArea::Unstaged);
    repo_state.set_diff_target(Some(target));
    repo_state.diff_state.clear_loads();
    repo_state.bump_diff_state_rev();

    let mut effects = start_conflict_target_reload_with_mode(
        repo_state,
        &path,
        ConflictFileLoadMode::CurrentOnly,
    );
    effects.extend(super::util::reload_selected_text_attributes(repo_state));
    effects
}

pub(super) fn action_clears_selected_target(
    repo: &RepoState,
    action: crate::msg::RepoActionKind,
    paths: &[std::path::PathBuf],
) -> bool {
    use crate::msg::RepoActionKind;
    if repo.diff_state.content_preview {
        return false;
    }
    let Some(target) = &repo.diff_state.diff_target else {
        return false;
    };
    if matches!(
        action,
        RepoActionKind::DiscardWorktreeChangesPath | RepoActionKind::DiscardWorktreeChangesPaths(_)
    ) {
        if paths.is_empty() {
            return false;
        }
        return status_action_matches_target(target, DiffArea::Unstaged, paths)
            || matches!(target, DiffTarget::WorkingTree { path, area: DiffArea::Staged, .. }
                if discarded_staged_path_is_removed(repo, path, paths));
    }
    action
        .status_diff_area()
        .is_some_and(|area| status_action_matches_target(target, area, paths))
}

fn status_action_matches_target(
    target: &DiffTarget,
    area: DiffArea,
    paths: &[std::path::PathBuf],
) -> bool {
    matches!(target, DiffTarget::WorkingTree { path, area: selected_area, .. }
        if *selected_area == area && (paths.is_empty() || paths.contains(path)))
}

fn discarded_staged_path_is_removed(
    repo: &RepoState,
    path: &std::path::PathBuf,
    paths: &[std::path::PathBuf],
) -> bool {
    paths.contains(path)
        && repo
            .status_entry_for_path(DiffArea::Staged, path)
            .is_some_and(|entry| entry.kind == gitcomet_core::domain::FileStatusKind::Added)
        && repo
            .status_entry_for_path(DiffArea::Unstaged, path)
            .is_none()
}

pub(super) fn clear_diff_selection_after_discard(
    state: &mut AppState,
    repo_id: RepoId,
    paths: &[std::path::PathBuf],
) {
    // Discard treats an empty list as a no-op. A staged addition without
    // worktree changes is removed from both the index and disk; otherwise
    // discarding only removes the worktree changes and retains the staged diff.
    if paths.is_empty() {
        return;
    }
    let Some(repo) = state.repos.iter().find(|repo| repo.id == repo_id) else {
        return;
    };
    // Classify at most the two viewed targets, rather than scanning the status
    // lists again for every path in a potentially large discard selection.
    let removed_staged_paths: Vec<_> = [
        repo.diff_state.diff_target.as_ref(),
        repo.diff_state
            .edit_return_view
            .as_ref()
            .map(|view| &view.target),
    ]
    .into_iter()
    .flatten()
    .filter_map(|target| {
        let DiffTarget::WorkingTree {
            path,
            area: DiffArea::Staged,
            ..
        } = target
        else {
            return None;
        };
        discarded_staged_path_is_removed(repo, path, paths).then(|| path.clone())
    })
    .collect();
    clear_diff_selection_for_status_action(state, repo_id, DiffArea::Unstaged, paths);
    if !removed_staged_paths.is_empty() {
        clear_diff_selection_for_status_action(
            state,
            repo_id,
            DiffArea::Staged,
            &removed_staged_paths,
        );
    }
}

pub(super) fn clear_diff_selection_for_status_action(
    state: &mut AppState,
    repo_id: RepoId,
    area: DiffArea,
    paths: &[std::path::PathBuf],
) {
    let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) else {
        return;
    };
    let matches_target = |target: &DiffTarget| status_action_matches_target(target, area, paths);
    // Keep the editor buffer, but do not return to a diff that was staged away.
    // Without an origin, exiting the editor falls back to its content preview.
    if repo
        .diff_state
        .edit_return_view
        .as_ref()
        .is_some_and(|view| !view.content_preview && matches_target(&view.target))
    {
        repo.diff_state.edit_return_view = None;
        repo.bump_diff_state_rev();
    }
    // An inline submodule diff belongs to its parent status entry. Retiring
    // that entry must also retire the inline view and its now-empty summary.
    let should_close = !repo.diff_state.content_preview
        && repo
            .diff_state
            .diff_target
            .as_ref()
            .is_some_and(matches_target);
    if should_close {
        // A stream keeps its scope and selects the file that moves to its top.
        repo.close_diff_keeping_stream();
    }
}

/// Closes the selected diff and ends any stream showing it.
pub(super) fn clear_diff_selection(state: &mut AppState, repo_id: RepoId) -> Vec<Effect> {
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        repo_state.close_diff();
    }
    Vec::new()
}

pub(super) fn open_inline_submodule_diff(
    state: &mut AppState,
    repo_id: RepoId,
    origin: crate::model::ForeignDiffOrigin,
    submodule_repo_path: std::path::PathBuf,
    parent_submodule_path: std::path::PathBuf,
    entries: Arc<[InlineSubmoduleDiffEntry]>,
    selected_ix: usize,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    if selected_ix >= entries.len() {
        return Vec::new();
    }

    // It covers the diff a follow would open, without a new target.
    super::diff_follow::cancel(repo_state);
    let target = entries[selected_ix].target.clone();
    let load_plan = inline_submodule_selected_diff_load_plan(&target);
    let rev = next_inline_submodule_diff_rev(repo_state);
    repo_state.diff_state.inline_submodule_diff = Some(InlineSubmoduleDiffState {
        origin,
        submodule_repo_path,
        parent_submodule_path,
        entries,
        selected_ix,
        target,
        rev,
        diff_rev: 0,
        diff: if load_plan.load_patch_diff {
            Loadable::Loading
        } else {
            Loadable::NotLoaded
        },
        diff_file_rev: 0,
        diff_file: if load_plan.load_file_text {
            Loadable::Loading
        } else {
            Loadable::NotLoaded
        },
        diff_file_image: if load_plan.load_file_image {
            Loadable::Loading
        } else {
            Loadable::NotLoaded
        },
    });
    repo_state.bump_diff_state_rev();

    let mut effects = SelectDiffEffects::new();
    push_inline_submodule_diff_load_effects(repo_id, rev, load_plan, &mut effects);
    effects.into_vec()
}

pub(super) fn select_inline_submodule_diff(
    state: &mut AppState,
    repo_id: RepoId,
    selected_ix: usize,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    let next_target = {
        let Some(inline) = repo_state.diff_state.inline_submodule_diff.as_ref() else {
            return Vec::new();
        };
        if selected_ix >= inline.entries.len() {
            return Vec::new();
        }

        let next_target = inline.entries[selected_ix].target.clone();
        if inline.selected_ix == selected_ix && inline.target == next_target {
            return Vec::new();
        }
        next_target
    };

    let inline_rev = next_inline_submodule_diff_rev(repo_state);
    let load_plan = {
        let Some(inline) = repo_state.diff_state.inline_submodule_diff.as_mut() else {
            return Vec::new();
        };
        inline.selected_ix = selected_ix;
        inline.target = next_target;
        inline.rev = inline_rev;
        let next_load_plan = inline_submodule_selected_diff_load_plan(&inline.target);
        apply_inline_submodule_diff_load_plan_state(inline, next_load_plan);
        next_load_plan
    };
    repo_state.bump_diff_state_rev();

    let mut effects = SelectDiffEffects::new();
    push_inline_submodule_diff_load_effects(repo_id, inline_rev, load_plan, &mut effects);
    effects.into_vec()
}

/// Re-issues the loads for the inline diff already on screen, without moving the
/// selection.
///
/// `select_inline_submodule_diff` is a no-op once its target is selected, which
/// is right for a click and wrong for a rescan: a linked worktree's file can
/// change contents without changing which entry it is, and no other trigger
/// invalidates that patch -- the filesystem watcher covers the repo the user has
/// open, not the other worktrees.
///
/// The load-plan state is deliberately left alone. Resetting `diff` to `Loading`
/// would flash the pane empty on every scan; the reply is gated on `inline.rev`,
/// so bumping it is enough to make the in-flight load stale and let the new one
/// replace the contents when it lands.
pub(super) fn refresh_inline_submodule_selected_diff(
    state: &mut AppState,
    repo_id: RepoId,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    let inline_rev = next_inline_submodule_diff_rev(repo_state);
    let load_plan = {
        let Some(inline) = repo_state.diff_state.inline_submodule_diff.as_mut() else {
            return Vec::new();
        };
        inline.rev = inline_rev;
        inline_submodule_selected_diff_load_plan(&inline.target)
    };

    let mut effects = SelectDiffEffects::new();
    push_inline_submodule_diff_load_effects(repo_id, inline_rev, load_plan, &mut effects);
    effects.into_vec()
}

pub(super) fn close_inline_submodule_diff(state: &mut AppState, repo_id: RepoId) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    if clear_inline_submodule_diff_state(repo_state).is_some() {
        repo_state.bump_diff_state_rev();
    }
    Vec::new()
}

pub(super) fn stage_hunk(repo_id: RepoId, patch: crate::msg::ContentBytes) -> Vec<Effect> {
    vec![Effect::RepoCommand(RepoCommandEffect::StageHunk {
        repo_id,
        patch,
    })]
}

pub(super) fn unstage_hunk(repo_id: RepoId, patch: crate::msg::ContentBytes) -> Vec<Effect> {
    vec![Effect::RepoCommand(RepoCommandEffect::UnstageHunk {
        repo_id,
        patch,
    })]
}

pub(super) fn apply_worktree_patch(
    repo_id: RepoId,
    patch: crate::msg::ContentBytes,
    reverse: bool,
) -> Vec<Effect> {
    vec![Effect::RepoCommand(RepoCommandEffect::ApplyWorktreePatch {
        repo_id,
        patch,
        reverse,
    })]
}

pub(super) fn diff_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    target: DiffTarget,
    result: std::result::Result<Diff, Error>,
) -> Vec<Effect> {
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id)
        && repo_state.diff_state.loads_selected(&target)
    {
        // The reload this was waiting for has arrived, whatever it carries and
        // whichever branch below claims it: the rows on screen are about to stop
        // being a generation behind the index.
        repo_state.diff_state.diff_reload_in_flight = false;

        if selected_conflict_target(repo_state, &target).is_some() {
            return Vec::new();
        }
        let current_plan = selected_diff_load_plan(inputs, repo_state, &target);
        if !current_plan.load_patch_diff {
            return Vec::new();
        }
        match result {
            // A refresh that found no change must not churn the UI: keep the
            // existing `Arc` so pointer-identity fingerprints stay put, leave
            // the revs alone, and leave blame painted. `Loading`/`Error`/
            // `NotLoaded` → `Ready` always falls through to the bump below, so
            // a freshly selected diff is unaffected.
            Ok(v) if matches!(&repo_state.diff_state.diff, Loadable::Ready(cur) if **cur == v) => {}
            Ok(v) => {
                repo_state.diff_state.diff_rev = repo_state.diff_state.diff_rev.wrapping_add(1);
                repo_state.diff_state.diff = Loadable::Ready(Arc::new(v));
                repo_state.bump_diff_state_rev();
                // The annotation column is derived from the content the diff
                // shows, so blame is stale exactly when that content changed.
                invalidate_loaded_blame(repo_state);
            }
            Err(e) => {
                repo_state.diff_state.diff = super::util::error_loadable(inputs, repo_state, &e);
                repo_state.diff_state.diff_rev = repo_state.diff_state.diff_rev.wrapping_add(1);
                repo_state.bump_diff_state_rev();
            }
        }
    }
    Vec::new()
}

pub(super) fn text_attributes_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    target: DiffTarget,
    result: std::result::Result<gitcomet_core::text_format::TextAttributes, Error>,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    let same_file = repo_state
        .diff_state
        .diff_target
        .as_ref()
        .and_then(DiffTarget::file_path)
        .is_some_and(|path| target.file_path() == Some(path));
    if !same_file || repo_state.diff_state.stream_scope.is_some() {
        return Vec::new();
    }
    let next = match result {
        Ok(attributes) => Loadable::Ready(Arc::new(attributes)),
        Err(e) => Loadable::Error(e.to_string()),
    };
    let unchanged = match (&repo_state.diff_state.text_attributes, &next) {
        (Loadable::Ready(current), Loadable::Ready(new)) => current == new,
        _ => false,
    };
    // Initial loads already request content. A refresh of an open file must
    // replace decoded content when its encoding changes, including immutable
    // commit and staged views. Tab/EOL metadata and label aliases alone do not
    // change decoding.
    let decoding_changed = matches!(
        (&repo_state.diff_state.text_attributes, &next),
        (Loadable::Ready(current), Loadable::Ready(new)) if current.changes_file_preview(new)
    );
    if !unchanged {
        repo_state.diff_state.text_attributes = next;
        repo_state.diff_state.text_attributes_rev =
            repo_state.diff_state.text_attributes_rev.wrapping_add(1);
        repo_state.bump_diff_state_rev();
    }
    if decoding_changed && let Some(target) = repo_state.diff_state.diff_target.clone() {
        return super::util::reload_selected_file_text(inputs, repo_state, &target);
    }
    Vec::new()
}

/// Store the user's choice for the open file. A new encoding re-reads it
/// (keeping the current content on screen); line ending and tab size are
/// the views' own business.
pub(super) fn set_text_override(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    path: std::path::PathBuf,
    value: gitcomet_core::text_format::TextOverride,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    let Some(target) = repo_state.diff_state.diff_target.clone() else {
        return Vec::new();
    };
    if target.file_path() != Some(path.as_path()) {
        return Vec::new();
    }
    let previous = repo_state.diff_state.text_override_for(&path);
    if previous.unwrap_or_default() == value {
        return Vec::new();
    }
    repo_state.record_file_text_override(&path, value);
    if previous.and_then(|previous| previous.encoding) == value.encoding {
        return Vec::new();
    }
    super::util::reload_selected_file_text(inputs, repo_state, &target)
}

pub(super) fn diff_file_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    target: DiffTarget,
    result: std::result::Result<Option<FileDiffText>, Error>,
) -> Vec<Effect> {
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id)
        && repo_state.diff_state.loads_selected(&target)
    {
        if selected_conflict_target(repo_state, &target).is_some() {
            return Vec::new();
        }
        let current_plan = selected_diff_load_plan(inputs, repo_state, &target);
        if !current_plan.load_file_text {
            return Vec::new();
        }
        // Same content-driven guard as `diff_loaded`. Required, not merely
        // symmetric: in content-preview mode `load_patch_diff` is false and
        // `diff_loaded` returns early above, so `diff_file` is the only signal
        // that the shown content changed.
        match result {
            Ok(v)
                if matches!(&repo_state.diff_state.diff_file, Loadable::Ready(cur)
                    if cur.as_deref() == v.as_ref()) => {}
            Ok(v) => {
                repo_state.diff_state.diff_file_rev =
                    repo_state.diff_state.diff_file_rev.wrapping_add(1);
                repo_state.diff_state.diff_file = Loadable::Ready(v.map(Arc::new));
                repo_state.bump_diff_state_rev();
                invalidate_loaded_blame(repo_state);
            }
            Err(e) => {
                repo_state.diff_state.diff_file =
                    super::util::error_loadable(inputs, repo_state, &e);
                repo_state.diff_state.diff_file_rev =
                    repo_state.diff_state.diff_file_rev.wrapping_add(1);
                repo_state.bump_diff_state_rev();
            }
        }
    }
    Vec::new()
}

pub(super) fn diff_file_image_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    target: DiffTarget,
    result: std::result::Result<Option<FileDiffImage>, Error>,
) -> Vec<Effect> {
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id)
        && repo_state.diff_state.loads_selected(&target)
    {
        if selected_conflict_target(repo_state, &target).is_some() {
            return Vec::new();
        }
        let current_plan = selected_diff_load_plan(inputs, repo_state, &target);
        if !current_plan.load_file_image {
            // The probe of a file whose name does not say it is an image.
            let shows_image =
                super::util::probes_image_content(&target) && super::util::probed_image(&result);
            if !shows_image {
                return Vec::new();
            }
            repo_state.diff_state.content_image_target = Some(target.clone());
        }
        let content_preview = repo_state.diff_state.content_preview;
        repo_state.diff_state.diff_file_rev = repo_state.diff_state.diff_file_rev.wrapping_add(1);
        repo_state.diff_state.diff_file_image = match result {
            Ok(v) => {
                let v = v.map(|mut image| {
                    // The content view shows the file itself, not a before/after
                    // diff — drop the old side so it renders as a single image.
                    if content_preview {
                        image.old = None;
                    }
                    image
                });
                Loadable::Ready(v.map(Arc::new))
            }
            Err(e) => error_loadable(inputs, repo_state, &e),
        };
        repo_state.bump_diff_state_rev();
    }
    Vec::new()
}

pub(super) fn diff_preview_text_file_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    target: DiffTarget,
    side: DiffPreviewTextSide,
    result: std::result::Result<Option<DiffPreviewTextFile>, Error>,
) -> Vec<Effect> {
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id)
        && repo_state.diff_state.loads_selected(&target)
    {
        let current_plan = selected_diff_load_plan(inputs, repo_state, &target);
        if current_plan.preview_text_side != Some(side) {
            return Vec::new();
        }

        repo_state.diff_state.diff_preview_text_file_rev = repo_state
            .diff_state
            .diff_preview_text_file_rev
            .wrapping_add(1);
        repo_state.diff_state.diff_preview_text_file = match result {
            Ok(preview) => Loadable::Ready(preview.map(Arc::new)),
            Err(e) => error_loadable(inputs, repo_state, &e),
        };
        repo_state.bump_diff_state_rev();
    }
    Vec::new()
}

pub(super) fn submodule_summary_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    target: DiffTarget,
    result: std::result::Result<SubmoduleDiffSummary, Error>,
) -> Vec<Effect> {
    let mut effects = SelectDiffEffects::new();
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        if repo_state.diff_state.diff_target.as_ref() != Some(&target) {
            return Vec::new();
        }

        let current_plan = repo_state
            .diff_state
            .diff_target
            .as_ref()
            .map(|target| selected_diff_load_plan(inputs, repo_state, target))
            .unwrap_or_default();
        if !current_plan.load_submodule_summary {
            return Vec::new();
        }

        match result {
            Ok(summary) => {
                // An identical reload keeps the same `Arc`, revision and entry
                // list: the UI caches a row per changed file against them.
                //
                // The open patch is another matter -- editing an inner file in
                // place moves no numstat, so this poll is the only notice we
                // get. A range entry is two fixed commits and needs none.
                if matches!(
                    &repo_state.diff_state.submodule_summary,
                    Loadable::Ready(existing) if **existing == summary
                ) {
                    let live_inline = repo_state
                        .diff_state
                        .inline_submodule_diff
                        .as_ref()
                        .is_some_and(|inline| {
                            matches!(inline.target, DiffTarget::WorkingTree { .. })
                        });
                    return if live_inline {
                        refresh_inline_submodule_selected_diff(state, repo_id)
                    } else {
                        Vec::new()
                    };
                }
                let had_inline = repo_state.diff_state.inline_submodule_diff.is_some();
                let next_entries = if had_inline {
                    submodule_inline_diff_entries(&summary)
                } else {
                    Vec::new()
                };
                let selected_inline = repo_state
                    .diff_state
                    .inline_submodule_diff
                    .as_ref()
                    .and_then(|inline| {
                        inline_submodule_entry_index(next_entries.as_slice(), &inline.target)
                            .map(|selected_ix| (selected_ix, inline.target.clone()))
                    });

                if let Some((selected_ix, inline_target)) = selected_inline {
                    let load_plan = inline_submodule_selected_diff_load_plan(&inline_target);
                    let inline_rev = next_inline_submodule_diff_rev(repo_state);
                    if let Some(inline) = repo_state.diff_state.inline_submodule_diff.as_mut() {
                        inline.entries = next_entries.into();
                        inline.selected_ix = selected_ix;
                        inline.target = inline_target;
                        inline.rev = inline_rev;
                        apply_inline_submodule_diff_load_plan_state(inline, load_plan);
                    }
                    push_inline_submodule_diff_load_effects(
                        repo_id,
                        inline_rev,
                        load_plan,
                        &mut effects,
                    );
                } else if had_inline {
                    repo_state.diff_state.inline_submodule_diff = None;
                }
                repo_state.diff_state.submodule_summary_rev =
                    repo_state.diff_state.submodule_summary_rev.wrapping_add(1);
                repo_state.diff_state.submodule_summary = Loadable::Ready(Arc::new(summary));
            }
            Err(e) => {
                repo_state.diff_state.submodule_summary_rev =
                    repo_state.diff_state.submodule_summary_rev.wrapping_add(1);
                repo_state.diff_state.submodule_summary =
                    super::util::error_loadable(inputs, repo_state, &e);
            }
        }
        repo_state.bump_diff_state_rev();
    }
    effects.into_vec()
}

/// Stores an inline submodule diff load in the slot `slot` picks (its rev
/// counter and value), unless the inline view moved on since the request.
pub(super) fn inline_submodule_load_finished<V>(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    inline_rev: u64,
    target: DiffTarget,
    result: std::result::Result<V, Error>,
    slot: impl FnOnce(&mut InlineSubmoduleDiffState) -> (&mut u64, &mut Loadable<V>),
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    let Some(inline) = repo_state.diff_state.inline_submodule_diff.as_mut() else {
        return Vec::new();
    };
    if inline.rev != inline_rev || inline.target != target {
        return Vec::new();
    }
    let (rev, value) = slot(inline);
    *rev = rev.wrapping_add(1);
    match result {
        Ok(loaded) => *value = Loadable::Ready(loaded),
        Err(e) => {
            let message = e.to_string();
            *value = Loadable::Error(message.clone());
            super::util::push_diagnostic(inputs, repo_state, DiagnosticKind::Error, message);
        }
    }
    repo_state.bump_diff_state_rev();
    Vec::new()
}
