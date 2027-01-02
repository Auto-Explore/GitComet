use super::conflict_load::{
    append_start_conflict_target_reload, append_start_current_conflict_target_reload,
};
use super::effects::append_ensure_sidebar_data_effects;
use super::navigation::Destination;
use super::util::{
    EffectAccumulator, SelectedConflictTarget, append_auto_background_metadata_effects,
    append_refresh_full_effects, append_refresh_primary_effects,
    background_metadata_effect_capacity, failure_details, format_failure_summary, push_diagnostic,
    push_notification, refresh_full_effect_capacity, refresh_full_effects,
    refresh_primary_effect_capacity, selected_conflict_target, selected_diff_load_plan,
};
use crate::model::{
    AppNotificationKind, AppState, CloneOpState, CloneOpStatus, CloneProgressMeter,
    CloneProgressStage, CloneRequest, DiagnosticKind, GitLogSettings, LoadKind, Loadable,
    NavigationTarget, RepoId, RepoState, SidebarMode,
};
use crate::msg::Effect;
use crate::msg::{ControlEffect, PersistenceEffect, ReferenceEffect};
use crate::session::{self, RecentRepoChange};
use crate::store::reducer::prepared::ReducerInputs;
use crate::store::repo_load_trace;
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::domain::RepoSpec;
use gitcomet_core::error::{Error, ErrorKind, GitFailureId};
use gitcomet_core::git_flow::plan::WorktreeCleanup;
use gitcomet_core::services::{CommandOutput, GitRepository};
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

mod reset;
mod retire;

pub(super) use reset::reset_repository_reads;

const HOT_REPO_SWITCH_SECONDARY_REFRESH_WINDOW: Duration = Duration::from_secs(5);
const REACTIVATED_FILE_HISTORY_LIMIT: usize = 200;
pub(crate) const SET_ACTIVE_REPO_INLINE_EFFECT_CAPACITY: usize = 32;
pub(crate) type SetActiveRepoEffects = SmallVec<Effect, SET_ACTIVE_REPO_INLINE_EFFECT_CAPACITY>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OpenRepoMode {
    Standard,
    DocumentBackground,
    ProvisionalExternalDrop,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FailedOpenActivation {
    AdjacentTab,
    PreviousActive(Option<RepoId>),
}

fn repo_switch_secondary_metadata_ready(
    repo_state: &RepoState,
    git_log_settings: GitLogSettings,
) -> bool {
    matches!(repo_state.branches, Loadable::Ready(_))
        && (!git_log_settings.show_history_tags || matches!(repo_state.tags, Loadable::Ready(_)))
        && matches!(repo_state.remotes, Loadable::Ready(_))
        && matches!(repo_state.remote_branches, Loadable::Ready(_))
        && matches!(repo_state.stashes, Loadable::Ready(_))
        && matches!(repo_state.rebase_in_progress, Loadable::Ready(_))
        && matches!(repo_state.merge_commit_message, Loadable::Ready(_))
}

fn repo_switch_can_use_primary_refresh(
    repo_state: &RepoState,
    git_log_settings: GitLogSettings,
    now: SystemTime,
) -> bool {
    repo_switch_secondary_metadata_ready(repo_state, git_log_settings)
        && repo_state
            .last_active_at
            .and_then(|last_active_at| now.duration_since(last_active_at).ok())
            .is_some_and(|elapsed| elapsed <= HOT_REPO_SWITCH_SECONDARY_REFRESH_WINDOW)
}

pub(super) fn is_missing_repo_error(error: &Error) -> bool {
    matches!(
        error.kind(),
        gitcomet_core::error::ErrorKind::Io(std::io::ErrorKind::NotFound)
    )
}

pub(super) fn persist_session_effect(
    recent: Vec<RecentRepoChange>,
    repo_id: Option<RepoId>,
    action: &'static str,
) -> Effect {
    Effect::Persistence(PersistenceEffect::PersistSession {
        repo_id,
        action,
        recent,
    })
}

fn persist_recent_repo_effect(repo_id: Option<RepoId>, workdir: PathBuf) -> Effect {
    Effect::Persistence(PersistenceEffect::PersistRecentRepo {
        repo_id,
        workdir,
        action: "updating recent repositories",
    })
}

fn persist_repo_history_mode_effect(
    repo_id: Option<RepoId>,
    workdir: PathBuf,
    mode: gitcomet_core::domain::HistoryMode,
) -> Effect {
    Effect::Persistence(PersistenceEffect::PersistRepoHistoryMode {
        repo_id,
        workdir,
        mode,
        action: "updating history mode",
    })
}

fn append_repo_switch_worktree_refresh_effect(
    repo_state: &mut RepoState,
    effects: &mut SetActiveRepoEffects,
) {
    // Keep list loading independent of the serial scan worker: a checkout on
    // an unavailable filesystem can block that worker across repo switches.
    if let Some(effect) = super::effects::request_worktrees_effect(repo_state) {
        effects.push(effect);
    }
    if let Some(effect) = super::effects::request_worktree_dirty_effect(repo_state) {
        effects.push(effect);
    }
}

fn clear_loading<T>(loadable: &mut Loadable<T>) -> bool {
    if matches!(loadable, Loadable::Loading) {
        *loadable = Loadable::NotLoaded;
        true
    } else {
        false
    }
}

fn clear_cancelled_repo_loading(repo_state: &mut RepoState) {
    repo_state.pending.git_flow_reload |=
        repo_state.loads_in_flight.is_in_flight(LoadKind::GitFlow);
    if repo_state
        .loads_in_flight
        .is_in_flight(LoadKind::UpstreamDivergence)
    {
        repo_state.tracking.mark_stale();
    }
    repo_state.loads_in_flight.clear();
    // A dropped reply would otherwise leave a dialog waiting on it forever.
    for lookup in [
        &mut repo_state.history_state.commit_lookup,
        &mut repo_state.history_state.mainline_lookup,
    ] {
        if lookup.result.is_loading() {
            lookup.result = Loadable::NotLoaded;
        }
    }
    // The cancelled walk's reply is dropped by the repo-load guard, so nothing
    // downstream will ever clear the count it left on screen.
    repo_state.set_log_scan_progress(None);
    if matches!(repo_state.open, Loadable::Loading) {
        repo_state.set_open(Loadable::NotLoaded);
    }
    if repo_state.head_branch.is_loading() {
        repo_state.set_head_branch(Loadable::NotLoaded);
    }
    if repo_state.upstream_divergence.is_loading() {
        repo_state.set_upstream_divergence(Loadable::NotLoaded);
    }
    if repo_state.branches.is_loading() {
        repo_state.set_branches(Loadable::NotLoaded);
    }
    if repo_state.tags.is_loading() {
        repo_state.set_tags(Loadable::NotLoaded);
    }
    if repo_state.remote_tags.is_loading() {
        repo_state.set_remote_tags(Loadable::NotLoaded);
    }
    if repo_state.remotes.is_loading() {
        repo_state.set_remotes(Loadable::NotLoaded);
    }
    if repo_state.remote_branches.is_loading() {
        repo_state.set_remote_branches(Loadable::NotLoaded);
    }
    if repo_state.worktree_status.is_loading() {
        repo_state.set_worktree_status(Loadable::NotLoaded);
    }
    if repo_state.staged_status.is_loading() {
        repo_state.set_staged_status(Loadable::NotLoaded);
    }
    if repo_state.status.is_loading() {
        repo_state.set_status(Loadable::NotLoaded);
    }
    if repo_state.history_state.log.is_loading() {
        repo_state.set_log(Loadable::NotLoaded);
    }
    repo_state.set_log_loading_more(false);
    if repo_state.stashes.is_loading() {
        repo_state.set_stashes(Loadable::NotLoaded);
    }
    // `clear_loading` cannot be used here: it mutates the field in place, which
    // would leave `reflog_rev` stale for the panel that keys its row cache on it.
    if repo_state.reflog.is_loading() {
        repo_state.set_reflog(Loadable::NotLoaded);
    }
    if repo_state.rebase_in_progress.is_loading() {
        repo_state.set_rebase_in_progress(Loadable::NotLoaded);
    }
    if repo_state.sequencer_state.is_loading() {
        repo_state.set_sequencer_state(Loadable::NotLoaded);
    }
    if repo_state.merge_commit_message.is_loading() {
        repo_state.set_merge_commit_message(Loadable::NotLoaded);
    }
    if repo_state.worktrees.is_loading() {
        repo_state.set_worktrees(Loadable::NotLoaded);
    }
    if repo_state.submodules.is_loading() {
        repo_state.set_submodules(Loadable::NotLoaded);
    }
    repo_state.history_state.clear_incomplete_file_history();
    if repo_state.history_state.range_files_in_flight {
        repo_state.release_range_files();
    }
    clear_loading(&mut repo_state.diff_state.blame);
    if repo_state.history_state.commit_details.is_loading() {
        repo_state.set_commit_details(Loadable::NotLoaded);
    }

    let mut diff_changed = false;
    diff_changed |= clear_loading(&mut repo_state.diff_state.diff);
    diff_changed |= clear_loading(&mut repo_state.diff_state.diff_file);
    diff_changed |= clear_loading(&mut repo_state.diff_state.diff_preview_text_file);
    diff_changed |= clear_loading(&mut repo_state.diff_state.submodule_summary);
    diff_changed |= clear_loading(&mut repo_state.diff_state.diff_file_image);
    if let Some(inline) = repo_state.diff_state.inline_submodule_diff.as_mut() {
        let mut inline_changed = false;
        inline_changed |= clear_loading(&mut inline.diff);
        inline_changed |= clear_loading(&mut inline.diff_file);
        inline_changed |= clear_loading(&mut inline.diff_file_image);
        if inline_changed {
            inline.diff_rev = inline.diff_rev.wrapping_add(1);
            inline.diff_file_rev = inline.diff_file_rev.wrapping_add(1);
            repo_state.diff_state.inline_submodule_diff_rev = repo_state
                .diff_state
                .inline_submodule_diff_rev
                .wrapping_add(1);
            diff_changed = true;
        }
    }
    if diff_changed {
        repo_state.bump_diff_state_rev();
    }
    if repo_state.conflict_state.conflict_file.is_loading() {
        repo_state.set_conflict_file(Loadable::NotLoaded);
    }
}

pub(in crate::store::reducer) fn append_cancel_repo_loads_effect_for_repo(
    state: &mut AppState,
    repo_id: Option<RepoId>,
    effects: &mut impl Extend<Effect>,
) {
    let Some(repo_id) = repo_id else {
        return;
    };
    if let Some(index) = state.repos.iter().position(|repo| repo.id == repo_id) {
        append_cancel_repo_loads_at(state, index, effects);
    }
}

fn append_cancel_repo_loads_at(
    state: &mut AppState,
    index: usize,
    effects: &mut impl Extend<Effect>,
) {
    let repo_state = &mut state.repos[index];
    let repo_id = repo_state.id;
    let load_epoch = repo_state.bump_load_epoch();
    repo_load_trace::trace!(
        "reducer_cancel_repo_loads repo_id={:?} cancel_epoch={} next_epoch={} workdir={}",
        repo_id,
        load_epoch,
        repo_state.load_epoch,
        repo_state.spec.workdir.display()
    );
    let opening = repo_state.open.is_loading();
    clear_cancelled_repo_loading(repo_state);
    effects.extend(std::iter::once(Effect::Control(
        ControlEffect::CancelRepoLoads {
            repo_id,
            load_epoch,
        },
    )));
    if opening {
        effects.extend(super::diff_session::settle_awaiting_backend(
            state,
            repo_id,
            &Error::new(ErrorKind::Cancelled),
        ));
    }
}

/// Keep an open running when it validates a dropped folder or a confirmed
/// Finish depends on it. Cancelling would defer that work until activation.
fn append_cancel_loads_for_deactivated_repo(
    state: &mut AppState,
    repo_id: Option<RepoId>,
    effects: &mut impl Extend<Effect>,
) {
    let open_required = repo_id.is_some_and(|repo_id| {
        state.repos.iter().any(|repo| {
            repo.id == repo_id
                && repo.open.is_loading()
                && (repo.is_provisional_external_drop_open()
                    || repo.pending.git_flow_finish.is_some())
        })
    });
    if !open_required {
        append_cancel_repo_loads_effect_for_repo(state, repo_id, effects);
        if let Some(repo) = repo_id.and_then(|id| state.repos.iter_mut().find(|r| r.id == id)) {
            // Search, rail popovers and shared folds can change while away.
            // Only worktree badges are independent of section visibility.
            repo.set_sidebar_data_request(crate::model::SidebarDataRequest {
                worktrees: repo.sidebar_data_request.worktrees,
                ..Default::default()
            });
            // Leaving cut its open or its tracking read short, or it never
            // had one: the tab sweep reads it once another tab is selected.
            if !matches!(repo.tracking, crate::model::RepoTrackingState::Current(_)) {
                repo.tab_read = crate::model::TabRead::Queued;
            }
        }
    }
}

pub(super) fn append_open_repo_effect_if_not_loaded(
    repo_state: &mut RepoState,
    effects: &mut impl Extend<Effect>,
) {
    if matches!(repo_state.open, Loadable::NotLoaded)
        || (repo_state.backend_parked && !repo_state.open.is_loading())
    {
        repo_state.set_open(Loadable::Loading);
        effects.extend(std::iter::once(Effect::OpenRepo {
            repo_id: repo_state.id,
            path: repo_state.spec.workdir.clone(),
        }));
    }
}

/// Release reloadable state without closing the tab or changing its lifetime.
/// Editable documents and mutations must be excluded by the caller.
pub(in crate::store) fn park_repository(repo: &mut RepoState, repos: &mut RepositoryRuntimes) {
    // These are shared payloads and bounded index-range maps. Hold them until
    // outside the state lock, including the last owner of index buffers.
    repos.defer_data_release((
        repo.history_state.indexed.clone(),
        repo.history_state.find.clone(),
        repo.history_state.commit_signatures.clone(),
        repo.history_state.log.clone(),
        repo.history_state.retained_log_while_loading.clone(),
        repo.history_state.file_history.clone(),
        repo.history_state.commit_details.clone(),
        repo.history_state.range_files.clone(),
        repo.diff_state.clone(),
        repo.file_browser.entries.clone(),
        repo.status.clone(),
        repo.worktree_status.clone(),
        repo.staged_status.clone(),
        repo.branches.clone(),
        repo.tags.clone(),
        repo.remote_tags.clone(),
        repo.remote_branches.clone(),
        repo.stashes.clone(),
        repo.reflog.clone(),
        repo.ref_metadata.clone(),
        repo.uncommitted_line_stats.clone(),
    ));
    repo.bump_load_epoch();
    clear_cancelled_repo_loading(repo);
    repo.backend_parked = repo.repository_mode.is_some() || repos.has_repository(&repo.id);
    repo.history_state.indexed.reset_query();
    repo.history_state.find.close();
    repo.clear_commit_signatures();
    repo.set_log(Loadable::NotLoaded);
    repo.history_state.retained_log_while_loading = None;
    repo.history_state.file_history = Loadable::NotLoaded;
    repo.set_commit_details(Loadable::NotLoaded);
    if repo.history_state.range_selection.is_some() || repo.history_state.range_files_in_flight {
        repo.release_range_files();
    }
    repo.diff_state.blame = Loadable::NotLoaded;
    repo.clear_retained_blame();
    repo.diff_state.clear_loads();
    if let Some(inline) = repo.diff_state.inline_submodule_diff.as_mut() {
        inline.diff = Loadable::NotLoaded;
        inline.diff_file = Loadable::NotLoaded;
        inline.diff_file_image = Loadable::NotLoaded;
        inline.diff_rev = inline.diff_rev.wrapping_add(1);
        inline.diff_file_rev = inline.diff_file_rev.wrapping_add(1);
        repo.diff_state.inline_submodule_diff_rev =
            repo.diff_state.inline_submodule_diff_rev.wrapping_add(1);
    }
    repo.bump_diff_state_rev();
    repo.file_browser.entries = Loadable::NotLoaded;
    repo.file_browser.stale = true;
    repo.file_browser.file_browser_rev = repo.file_browser.file_browser_rev.wrapping_add(1);
    repo.set_status(Loadable::NotLoaded);
    repo.set_worktree_status(Loadable::NotLoaded);
    repo.set_staged_status(Loadable::NotLoaded);
    repo.set_uncommitted_line_stats(Loadable::NotLoaded);
    repo.set_branches(Loadable::NotLoaded);
    repo.set_tags(Loadable::NotLoaded);
    repo.set_remote_tags(Loadable::NotLoaded);
    repo.set_remote_branches(Loadable::NotLoaded);
    repo.set_stashes(Loadable::NotLoaded);
    repo.set_reflog(Loadable::NotLoaded);
    repo.set_ref_metadata(Loadable::NotLoaded);
    repos.retire(&repo.id);
    repo_load_trace::trace!(
        "park_repository repo_id={:?} load_epoch={}",
        repo.id,
        repo.load_epoch
    );
}

/// The resumed refresh reloads what parking released. A streamed log is
/// accepted only while the log is loading.
fn mark_parked_reads_loading(repo: &mut RepoState) {
    if matches!(repo.history_state.log, Loadable::NotLoaded) {
        repo.set_log(Loadable::Loading);
    }
    if matches!(repo.status, Loadable::NotLoaded) {
        repo.set_status(Loadable::Loading);
    }
    if matches!(repo.branches, Loadable::NotLoaded) {
        repo.set_branches(Loadable::Loading);
    }
    if matches!(repo.remote_branches, Loadable::NotLoaded) {
        repo.set_remote_branches(Loadable::Loading);
    }
}

/// A read failure may discard idle resources and reopen once. The shared
/// cooldown also covers the retry's replies, so persistent EMFILE reaches the
/// existing error UI rather than recursively starting more refreshes.
pub(super) fn recover_descriptor_exhaustion(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
) -> Option<Vec<Effect>> {
    let now = inputs.now();
    if !state
        .repos
        .iter()
        .any(|repo| repo.id == repo_id && repo.descriptor_retry_epoch != Some(repo.load_epoch))
        || !repos.begin_descriptor_recovery(now)
    {
        return None;
    }
    super::super::repository_budget::park_inactive(state, repos, now);
    let active = state.active_repo == Some(repo_id);
    if state
        .repos
        .iter()
        .any(|repo| repo.id == repo_id && super::super::repository_budget::is_pinned(state, repo))
    {
        return None;
    }
    let repo = state.repos.iter_mut().find(|repo| repo.id == repo_id)?;
    // An inactive repository may already have been parked by the sweep.
    if !repo.backend_parked || repos.has_repository(&repo_id) {
        park_repository(repo, repos);
    }
    repo.descriptor_retry_epoch = Some(repo.load_epoch);
    repo_load_trace::trace!(
        "descriptor_recovery repo_id={:?} active={} load_epoch={}",
        repo_id,
        active,
        repo.load_epoch
    );
    if !active {
        if repo.open.is_loading() {
            repo.set_open(Loadable::NotLoaded);
        }
        return Some(Vec::new());
    }
    repo.set_open(Loadable::Loading);
    Some(vec![Effect::OpenRepo {
        repo_id,
        path: repo.spec.workdir.clone(),
    }])
}

pub(in crate::store::reducer) enum SelectedHistoryReload {
    FileHistory(PathBuf),
    Blame {
        path: PathBuf,
        source: gitcomet_core::domain::BlameSource,
    },
    CommitDetails(gitcomet_core::domain::CommitId),
}

pub(in crate::store::reducer) fn selected_history_reloads_for_activation(
    repo_state: &RepoState,
    reload_commit: bool,
) -> SmallVec<SelectedHistoryReload, 3> {
    let mut reloads = SmallVec::new();

    if matches!(repo_state.history_state.file_history, Loadable::NotLoaded)
        && let Some(path) = repo_state.history_state.file_history_path.clone()
    {
        reloads.push(SelectedHistoryReload::FileHistory(path));
    }

    if matches!(repo_state.diff_state.blame, Loadable::NotLoaded)
        && let Some(path) = repo_state.diff_state.blame_path.clone()
        && let Some(source) = repo_state.diff_state.blame_source.clone()
    {
        reloads.push(SelectedHistoryReload::Blame { path, source });
    }

    if reload_commit
        && !matches!(
            repo_state.history_state.commit_details,
            Loadable::Loading | Loadable::Error(_)
        )
        && let Some(commit_id) = repo_state.history_state.selected_commit.clone()
        && !matches!(&repo_state.history_state.commit_details, Loadable::Ready(details) if details.id == commit_id)
    {
        reloads.push(SelectedHistoryReload::CommitDetails(commit_id));
    }

    reloads
}

pub(in crate::store::reducer) fn append_selected_history_reload_effects(
    repo_id: RepoId,
    repo_state: &mut RepoState,
    reloads: SmallVec<SelectedHistoryReload, 3>,
    effects: &mut impl EffectAccumulator,
) {
    for reload in reloads {
        match reload {
            SelectedHistoryReload::FileHistory(path) => {
                let opening = repo_state.history_state.file_history_cancellation.clone();
                if !opening.is_cancelled() {
                    effects.push_effect(super::file_history::begin_read(
                        repo_state,
                        path,
                        REACTIVATED_FILE_HISTORY_LIMIT,
                        opening,
                    ));
                }
            }
            SelectedHistoryReload::Blame { path, source } => {
                repo_state.diff_state.blame = Loadable::Loading;
                effects.push_effect(Effect::LoadBlame {
                    repo_id,
                    path,
                    source,
                });
            }
            SelectedHistoryReload::CommitDetails(commit_id) => {
                repo_state.set_commit_details(Loadable::Loading);
                effects.push_effect(Effect::LoadCommitDetails { repo_id, commit_id });
            }
        }
    }
    if matches!(repo_state.history_state.range_files, Loadable::NotLoaded)
        && let Some(range) = repo_state.history_state.range_selection.clone()
    {
        repo_state.set_range_files(Loadable::Loading);
        effects.push_effect(Effect::LoadRangeFiles {
            repo_id,
            from: range.from,
            to: range.to,
            options: range.options,
            load: repo_state.begin_range_files_load(),
        });
    }
}

pub(super) fn open_repo(
    inputs: &ReducerInputs,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    path: PathBuf,
) -> Vec<Effect> {
    open_repo_with_mode(inputs, id_alloc, state, path, OpenRepoMode::Standard)
}

/// A tab may already hold the path, such as a folder deleted and cloned
/// again or one opened while the clone ran. Where that repository is open
/// the update starts at once; otherwise it starts when the repository opens,
/// which for a parked tab is the reopening `open_repo` has just asked for.
pub(super) fn open_repo_then_update_submodules(
    inputs: &ReducerInputs,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    path: PathBuf,
) -> Vec<Effect> {
    let mut effects = open_repo(inputs, id_alloc, state, path.clone());
    let Some(repo) = state
        .repos
        .iter_mut()
        .find(|repo| repo.spec.workdir == path)
    else {
        return effects;
    };
    if matches!(repo.open, Loadable::Ready(())) {
        let repo_id = repo.id;
        effects.extend(super::submodule_trust::update_submodules(state, repo_id));
    } else {
        repo.pending.update_submodules = true;
    }
    effects
}

pub(super) fn open_worktree_after_command(
    inputs: &ReducerInputs,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    path: PathBuf,
) -> Vec<Effect> {
    let before = state.active_repo;
    let effects = open_repo(inputs, id_alloc, state, path);
    if state.active_repo != before {
        super::reconcile_active_nav_history(state, None, false);
        state.record_nav_visit(crate::model::NavigationVisitKind::RepositoryActivated);
    }
    effects
}

pub(super) fn open_document_repository(
    inputs: &ReducerInputs,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    path: PathBuf,
    activate: bool,
) -> Vec<Effect> {
    open_repo_with_mode(
        inputs,
        id_alloc,
        state,
        path,
        if activate {
            OpenRepoMode::Standard
        } else {
            OpenRepoMode::DocumentBackground
        },
    )
}

pub(super) fn open_repo_from_external_drop(
    inputs: &ReducerInputs,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    path: PathBuf,
) -> Vec<Effect> {
    open_repo_with_mode(
        inputs,
        id_alloc,
        state,
        path,
        OpenRepoMode::ProvisionalExternalDrop,
    )
}

fn open_repo_with_mode(
    inputs: &ReducerInputs,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    path: PathBuf,
    mode: OpenRepoMode,
) -> Vec<Effect> {
    let now = inputs.now();
    state.repository_open_failures.remove(&path);
    if let Some((repo_id, existing_is_provisional_drop)) = state
        .repos
        .iter()
        .find(|r| r.spec.workdir == path)
        .map(|r| (r.id, r.is_provisional_external_drop_open()))
    {
        if mode == OpenRepoMode::DocumentBackground {
            let mut effects = vec![];
            if let Some(repo) = state.repos.iter_mut().find(|r| r.id == repo_id) {
                // A document request is use too. Keep the handle warm until
                // its presenter can acquire the document's watch lease.
                repo.last_background_use_at = Some(now);
                append_open_repo_effect_if_not_loaded(repo, &mut effects);
            }
            return effects;
        }
        // Re-opening an already open repository should still refresh primary state, so stale
        // status/diff data gets reconciled immediately.
        let mut effects = set_active_repo(inputs, state, repo_id);
        if mode == OpenRepoMode::Standard || !existing_is_provisional_drop {
            if let Some(recent) = effects.iter_mut().find_map(|effect| match effect {
                Effect::Persistence(PersistenceEffect::PersistSession { recent, .. }) => {
                    Some(recent)
                }
                _ => None,
            }) {
                recent.push(RecentRepoChange::Promote(path));
            } else {
                effects.push(persist_recent_repo_effect(Some(repo_id), path));
            }
        }
        return effects;
    }

    let previous_active = state.active_repo;
    let repo_id = RepoId(id_alloc.fetch_add(1, Ordering::Relaxed));
    let spec = RepoSpec { workdir: path };
    let session_preferences = inputs.session_preferences();
    let workdir_key = session::path_storage_key(&spec.workdir);
    let saved_history_mode = session_preferences
        .repo_history_modes
        .get(&workdir_key)
        .copied();
    let history_mode = saved_history_mode
        .or_else(|| {
            session_preferences
                .repo_history_scopes
                .get(&workdir_key)
                .copied()
        })
        .or(session_preferences.default_history_mode)
        .unwrap_or_default();

    state.repos.push({
        let mut repo_state = match mode {
            OpenRepoMode::Standard | OpenRepoMode::DocumentBackground => {
                RepoState::new_opening(repo_id, spec.clone())
            }
            OpenRepoMode::ProvisionalExternalDrop => {
                RepoState::new_external_drop_opening(repo_id, spec.clone(), previous_active)
            }
        };
        super::repo_tabs::attach_listed_submodule(&mut repo_state, &state.repos);
        repo_state.history_state.history_scope = history_mode;
        repo_state.history_state.hidden_refs = state.history_hidden_refs.clone();
        repo_state.history_state.history_author_filter = session_preferences
            .repo_history_author_filters
            .get(&workdir_key)
            .cloned()
            .flatten();
        repo_state.history_state.history_focus = session_preferences
            .repo_history_focus
            .get(&workdir_key)
            .cloned()
            .unwrap_or_default();
        repo_state.last_active_at = Some(now);
        repo_state
    });
    let mut effects = Vec::new();
    state.bump_repo_tabs_rev();
    if mode != OpenRepoMode::DocumentBackground {
        state.active_repo = Some(repo_id);
        append_cancel_loads_for_deactivated_repo(state, previous_active, &mut effects);
        effects.extend(super::repo_tabs::start_sweep(state));
    }
    effects.push(Effect::OpenRepo {
        repo_id,
        path: spec.workdir.clone(),
    });
    if mode != OpenRepoMode::ProvisionalExternalDrop {
        effects.push(persist_session_effect(
            vec![RecentRepoChange::Promote(spec.workdir.clone())],
            Some(repo_id),
            "opening a repository",
        ));
        if saved_history_mode.is_none() {
            effects.push(persist_repo_history_mode_effect(
                Some(repo_id),
                spec.workdir,
                history_mode,
            ));
        }
    }
    effects
}

pub(super) fn restore_session(
    inputs: &ReducerInputs,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    open_repos: Vec<PathBuf>,
    active_repo: Option<PathBuf>,
) -> Vec<Effect> {
    let now = inputs.now();
    // Startup may wait for the Git probe while a drop or forwarded open is
    // already loading. Keep those tabs, handles and IDs; their replies are
    // still in flight, and an explicit selection takes precedence over restore.
    let live_active_repo = state.active_repo;

    let session_preferences = inputs.session_preferences();
    let default_history_mode = session_preferences.default_history_mode.unwrap_or_default();

    let mut active_repo_id: Option<RepoId> = None;
    let mut history_mode_persist_updates = Vec::new();

    let mut effects = Vec::with_capacity(4);
    let mut seen_workdirs: FxHashSet<PathBuf> = state
        .repos
        .iter()
        .map(|repo| repo.spec.workdir.clone())
        .collect();
    seen_workdirs.reserve(open_repos.len());

    for path in open_repos {
        if !seen_workdirs.insert(path.clone()) {
            continue;
        }
        let repo_id = RepoId(id_alloc.fetch_add(1, Ordering::Relaxed));
        let spec = RepoSpec { workdir: path };
        if active_repo_id.is_none()
            && active_repo
                .as_ref()
                .is_some_and(|active| active == &spec.workdir)
        {
            active_repo_id = Some(repo_id);
        }
        let workdir_key = session::path_storage_key(&spec.workdir);
        let saved_history_mode = session_preferences
            .repo_history_modes
            .get(&workdir_key)
            .copied();
        let history_mode = saved_history_mode
            .or_else(|| {
                session_preferences
                    .repo_history_scopes
                    .get(&workdir_key)
                    .copied()
            })
            .unwrap_or(default_history_mode);

        let mut repo_state = {
            let mut repo_state = crate::model::RepoState::new_opening(repo_id, spec.clone());
            repo_state.history_state.history_scope = history_mode;
            repo_state.history_state.hidden_refs = state.history_hidden_refs.clone();
            repo_state.history_state.history_author_filter = session_preferences
                .repo_history_author_filters
                .get(&workdir_key)
                .cloned()
                .flatten();
            repo_state.history_state.history_focus = session_preferences
                .repo_history_focus
                .get(&workdir_key)
                .cloned()
                .unwrap_or_default();
            repo_state
        };
        repo_state.set_open(Loadable::NotLoaded);
        // The tab stays unopened: the sweep tells whether its folder is
        // still there and how far its branch is from its upstream.
        repo_state.tab_read = crate::model::TabRead::Queued;
        state.repos.push(repo_state);
        state.bump_repo_tabs_rev();
        if saved_history_mode.is_none() {
            history_mode_persist_updates.push((spec.workdir.clone(), history_mode));
        }
    }

    state.active_repo = live_active_repo
        .or(active_repo_id)
        .or_else(|| state.repos.last().map(|r| r.id));
    if let Some(active_repo_id) = state.active_repo
        && let Some(repo_state) = state
            .repos
            .iter_mut()
            .find(|repo| repo.id == active_repo_id)
    {
        repo_state.last_active_at = Some(now);
        append_open_repo_effect_if_not_loaded(repo_state, &mut effects);
    }
    effects.extend(super::repo_tabs::start_sweep(state));

    if !history_mode_persist_updates.is_empty() {
        effects.push(Effect::Persistence(
            PersistenceEffect::PersistRepoHistoryModesBatch {
                repo_id: state.active_repo,
                updates: history_mode_persist_updates,
                action: "updating history mode",
            },
        ));
    }

    effects.push(persist_session_effect(
        Vec::new(),
        state.active_repo,
        "restoring repository session",
    ));
    effects
}

pub(super) fn apply_worktree_cleanup(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    state: &mut AppState,
    cleanup: WorktreeCleanup,
    effects: &mut Vec<Effect>,
) {
    match cleanup {
        WorktreeCleanup::Removed(path) => {
            super::force_offers::clear_worktree(state, &path);
            let tabs: Vec<_> = state
                .repos
                .iter()
                .filter(|repo| repo.spec.workdir == path)
                .map(|repo| repo.id)
                .collect();
            for repo_id in tabs {
                effects.extend(move_repo_out(inputs, repos, state, repo_id));
            }
        }
        WorktreeCleanup::Detached(path) => {
            for tab in state
                .repos
                .iter_mut()
                .filter(|repo| repo.spec.workdir == path)
            {
                tab.set_head_branch(Loadable::NotLoaded);
                if !tab.backend_parked
                    && matches!(tab.open, Loadable::Ready(()))
                    && tab.loads_in_flight.request(LoadKind::HeadBranch)
                {
                    effects.push(Effect::References(ReferenceEffect::LoadHeadBranch {
                        repo_id: tab.id,
                    }));
                }
            }
        }
    }
}

pub(super) fn close_repo(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
) -> Vec<Effect> {
    remove_repo(inputs, repos, state, repo_id, true)
}

pub(super) fn move_repo_out(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
) -> Vec<Effect> {
    remove_repo(inputs, repos, state, repo_id, false)
}

fn remove_repo(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    record_recent: bool,
) -> Vec<Effect> {
    let mut effects = Vec::with_capacity(3 + SET_ACTIVE_REPO_INLINE_EFFECT_CAPACITY);
    let Some(removed_repo_ix) = state.repos.iter().position(|repo| repo.id == repo_id) else {
        effects.push(persist_session_effect(
            Vec::new(),
            state.active_repo,
            "closing a repository",
        ));
        return effects;
    };

    append_cancel_repo_loads_at(state, removed_repo_ix, &mut effects);
    let was_active = state.active_repo == Some(repo_id);
    let next_active_repo = was_active
        .then(|| state.adjacent_after_close(repo_id))
        .flatten();
    // Recorded here rather than at the affordance that asked for the close, so
    // the Recently Closed list is ordered by when repositories were closed no
    // matter which of them (tab `x`, tab menu, picker row menu, close-others)
    // the user reached for.
    retire::retire_repository(state, repos, repo_id);
    let closed_repo = state.repos.remove(removed_repo_ix);
    state.bump_repo_tabs_rev();
    closed_repo.history_state.cancel_pending_reads();
    let mut recent = Vec::new();
    if record_recent && !closed_repo.is_provisional_external_drop_open() {
        recent.push(RecentRepoChange::Promote(closed_repo.spec.workdir));
    }
    if was_active {
        if let Some(active_repo_id) = next_active_repo {
            let mut activation_effects = SetActiveRepoEffects::new();
            fill_set_active_repo_inline_impl(
                inputs,
                state,
                active_repo_id,
                None,
                &mut activation_effects,
                false,
                false,
            );
            effects.extend(activation_effects);
        } else {
            state.active_repo = None;
        }
    }
    effects.push(persist_session_effect(
        recent,
        state.active_repo,
        "closing a repository",
    ));
    effects
}

pub(super) fn active_after_closing(
    order: &[RepoId],
    active: Option<RepoId>,
    close_ids: &FxHashSet<RepoId>,
    activate_after: Option<RepoId>,
) -> Option<RepoId> {
    let remains = |id: &RepoId| !close_ids.contains(id);
    if let Some(requested) = activate_after.filter(|id| remains(id) && order.contains(id)) {
        return Some(requested);
    }
    if let Some(index) = order.iter().position(|id| Some(*id) == active)
        && let Some(previous) = order[..=index].iter().rev().copied().find(remains)
    {
        return Some(previous);
    }
    order.iter().copied().find(remains)
}

pub(super) fn close_repos(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    state: &mut AppState,
    repo_ids: Vec<RepoId>,
    activate_after: Option<RepoId>,
) -> Vec<Effect> {
    let close_ids: FxHashSet<_> = repo_ids.into_iter().collect();
    let closing: FxHashMap<_, _> = state
        .repos
        .iter()
        .enumerate()
        .filter_map(|(index, repo)| close_ids.contains(&repo.id).then_some((repo.id, index)))
        .collect();
    if closing.is_empty() {
        return Vec::new();
    }

    let original_order = state.repo_tab_order();
    let next_active_repo = active_after_closing(
        &original_order,
        state.active_repo,
        &close_ids,
        activate_after,
    );

    let mut effects =
        Vec::with_capacity(closing.len() + 1 + SET_ACTIVE_REPO_INLINE_EFFECT_CAPACITY);
    let mut recent = Vec::with_capacity(closing.len());
    // Tab order, not `close_ids` iteration order: a `FxHashSet` would leave the
    // Recently Closed entries for one bulk close in an order that varies run to
    // run. Walking left to right puts the rightmost tab at the top of the list.
    for repo_id in original_order {
        let Some(&index) = closing.get(&repo_id) else {
            continue;
        };
        append_cancel_repo_loads_at(state, index, &mut effects);
        let repo = &state.repos[index];
        if !repo.is_provisional_external_drop_open() {
            recent.push(RecentRepoChange::Promote(repo.spec.workdir.clone()));
        }
        retire::retire_repository(state, repos, repo_id);
    }

    state.repos.retain(|repo| {
        let keep = !close_ids.contains(&repo.id);
        if !keep {
            repo.history_state.cancel_pending_reads();
        }
        keep
    });
    state.bump_repo_tabs_rev();

    if let Some(active_repo_id) = next_active_repo {
        if state.active_repo != Some(active_repo_id) {
            let mut activation_effects = SetActiveRepoEffects::new();
            fill_set_active_repo_inline_impl(
                inputs,
                state,
                active_repo_id,
                None,
                &mut activation_effects,
                false,
                false,
            );
            effects.extend(activation_effects);
        } else {
            state.active_repo = Some(active_repo_id);
        }
    } else {
        state.active_repo = None;
    }

    effects.push(persist_session_effect(
        recent,
        state.active_repo,
        "closing repositories",
    ));
    effects
}

pub(super) fn set_active_repo(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
) -> Vec<Effect> {
    let mut effects = SetActiveRepoEffects::new();
    fill_set_active_repo_inline(inputs, state, repo_id, false, &mut effects);
    let mut effects = effects.into_vec();
    // A tab that opened in the background scans once it is first shown.
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        effects.extend(super::nested_repos::automatic_scan_effect(repo_state));
    }
    effects
}

/// With the sidebar in Files mode, activating a repo (or its open completing)
/// must kick the file-browser listing exactly like switching into Files mode
/// does — otherwise the tree sits on "Loading files..." until the user
/// toggles the sidebar tabs.
fn file_browser_load_for_active_files_mode(
    sidebar_mode: SidebarMode,
    repo_state: &mut RepoState,
) -> Option<Effect> {
    if sidebar_mode != SidebarMode::Files || !repo_state.file_browser.needs_load() {
        return None;
    }
    super::effects::request_file_browser_load(repo_state)
}

pub(super) fn fill_set_active_repo_inline(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    unchanged: bool,
    effects: &mut SetActiveRepoEffects,
) {
    fill_set_active_repo_inline_impl(inputs, state, repo_id, None, effects, true, unchanged);
}

pub(super) fn restore_navigation(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    target: Destination<'_>,
    unchanged: bool,
) -> Vec<Effect> {
    let mut effects = SetActiveRepoEffects::new();
    fill_set_active_repo_inline_impl(
        inputs,
        state,
        repo_id,
        Some(target),
        &mut effects,
        true,
        unchanged,
    );
    effects.into_vec()
}

/// What a switch asks for even when it reuses the retained state: linked
/// worktrees and the user's Git configuration, which names the author, live
/// outside this repository's monitor.
fn append_unmonitored_effects(
    repo_state: &mut RepoState,
    commit_identity_resolver_installed: bool,
    effects: &mut SetActiveRepoEffects,
) {
    effects.extend(super::effects::request_worktree_dirty_effect(repo_state));
    effects.extend(super::commit_authors::request(
        repo_state,
        commit_identity_resolver_installed,
    ));
}

/// Everything a switch would reload is loaded, nothing for the repository is
/// in flight and nothing was cancelled when it was left, so its retained state
/// can be shown as is.
fn repo_switch_state_complete(repo_state: &RepoState, git_log_settings: GitLogSettings) -> bool {
    !repo_state.left_mid_refresh
        && repo_switch_secondary_metadata_ready(repo_state, git_log_settings)
        && matches!(repo_state.head_branch, Loadable::Ready(_))
        && matches!(repo_state.upstream_divergence, Loadable::Ready(_))
        && matches!(repo_state.status, Loadable::Ready(_))
        && matches!(repo_state.history_state.log, Loadable::Ready(_))
        && matches!(repo_state.worktrees, Loadable::Ready(_))
        && !repo_state.loads_in_flight.any_in_flight()
}

/// Decide before preparing filesystem inputs: a retained diff that will not
/// reload also needs no fresh HEAD or submodule-marker classification.
pub(super) fn repo_switch_reuses_selected_diff(
    state: &AppState,
    repo_id: RepoId,
    unchanged: bool,
) -> bool {
    unchanged
        && state.active_repo != Some(repo_id)
        && state.repos.iter().any(|repo| {
            repo.id == repo_id
                && matches!(repo.open, Loadable::Ready(()))
                && repo_switch_state_complete(repo, state.git_log_settings)
                && matches!(repo.diff_state.diff, Loadable::Ready(_))
                && !matches!(repo.diff_state.diff_file, Loadable::Loading)
                && repo
                    .diff_state
                    .diff_target
                    .as_ref()
                    .is_some_and(|target| selected_conflict_target(repo, target).is_none())
        })
}

enum RetainedDiffReload {
    Conflict(PathBuf),
    ConflictCurrent,
    Diff(super::util::SelectedDiffLoadPlan),
}

impl RetainedDiffReload {
    fn capture(inputs: &ReducerInputs, repo: &RepoState) -> Option<Self> {
        let target = repo.diff_state.diff_target.as_ref()?;
        let conflict = (!repo.diff_state.content_preview)
            .then(|| selected_conflict_target(repo, target))
            .flatten();
        Some(match conflict {
            Some(SelectedConflictTarget::Current) => Self::ConflictCurrent,
            Some(SelectedConflictTarget::Path(path)) => Self::Conflict(path.to_path_buf()),
            None => Self::Diff(selected_diff_load_plan(inputs, repo, target)),
        })
    }

    fn append(self, repo: &mut RepoState, effects: &mut SetActiveRepoEffects) {
        match self {
            Self::ConflictCurrent => append_start_current_conflict_target_reload(effects, repo),
            Self::Conflict(path) => append_start_conflict_target_reload(effects, repo, &path),
            Self::Diff(plan) => {
                super::util::mark_text_attributes_loading(repo);
                effects.push(Effect::LoadSelectedDiff {
                    repo_id: repo.id,
                    load_patch_diff: plan.load_patch_diff,
                    load_file_text: plan.load_file_text,
                    preview_text_side: plan.preview_text_side,
                    load_submodule_summary: plan.load_submodule_summary,
                    load_file_image: plan.load_file_image,
                });
            }
        }
    }
}

fn restore_on_activation(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_ix: usize,
    snapshot: crate::model::MainViewSnapshot,
    changed: bool,
) -> Vec<Effect> {
    let repo = &state.repos[repo_ix];
    let loads_now = !repo.backend_parked && (!changed || matches!(repo.open, Loadable::Ready(())));
    let effects = super::diff_selection::restore_main_view(inputs, state, repo.id, snapshot);
    if loads_now {
        return effects;
    }
    // The parked backend's open will load the selection restored here.
    state.repos[repo_ix].set_commit_details(Loadable::NotLoaded);
    Vec::new()
}

fn reset_to_workspace(repo_state: &mut RepoState) {
    // A repository tab is a workspace context, not a suspended history
    // selection. Enter it at that workspace's live tip: the history
    // view interprets no explicit commit as the uncommitted row when
    // it exists, and as HEAD when the worktree is clean.
    // `set_selected_commit` also retires multi/range and
    // linked-worktree selections.
    repo_state.set_selected_commit(None);
    repo_state.set_commit_details(Loadable::NotLoaded);
    // The details held the list a commit's stream walks. The retained
    // diff is the single-file view's again, which loads it below.
    if matches!(
        repo_state.diff_state.stream_scope,
        Some(crate::model::StreamScope::Commit { .. })
    ) {
        repo_state.diff_state.set_stream_scope(None);
    }
}

fn fill_set_active_repo_inline_impl(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    at: Option<Destination<'_>>,
    effects: &mut SetActiveRepoEffects,
    persist_on_change: bool,
    unchanged: bool,
) {
    effects.clear();

    let Some(repo_ix) = state.repos.iter().position(|r| r.id == repo_id) else {
        return;
    };
    let restore = match at {
        Some(destination) if destination.history != NavigationTarget::KeepHistory => {
            let Some(snapshot) = destination.seek(&mut state.repos[repo_ix]) else {
                return;
            };
            Some(snapshot)
        }
        _ => None,
    };

    let now = inputs.now();
    let previous_active = state.active_repo;
    let changed = previous_active != Some(repo_id);
    let reuse_selected_diff = repo_switch_reuses_selected_diff(state, repo_id, unchanged);
    if changed {
        // The inactive tab may have observed a HEAD move while no monitor was
        // attached to it. Refresh its retained path before capturing the diff
        // reload plan below.
        if restore.is_none() && !reuse_selected_diff {
            super::refresh_selected_head_gitlink(inputs, state, repo_id);
        }
        // Leaving cancels whatever is in flight, but keeps the values it was
        // about to replace.
        if let Some(previous) = state
            .repos
            .iter_mut()
            .find(|repo| Some(repo.id) == previous_active)
        {
            previous.left_mid_refresh = previous.loads_in_flight.any_in_flight()
                || previous.diff_state.diff_reload_in_flight;
        }
        append_cancel_loads_for_deactivated_repo(state, previous_active, effects);
    }
    if changed && state.git_log_settings.verify_commit_signatures {
        for repo in &mut state.repos {
            repo.history_state.commit_signatures_queue.clear();
            repo.history_state.commit_signatures_visible = Default::default();
        }
    }
    state.active_repo = Some(repo_id);
    effects.extend(super::repo_tabs::start_sweep(state));
    let persist_effect = (changed && persist_on_change)
        .then(|| persist_session_effect(Vec::new(), Some(repo_id), "switching active repository"));
    let git_log_settings = state.git_log_settings;
    let commit_identity_resolver_installed = state.commit_identity_resolver_installed;
    let maintenance_settings = state.maintenance_settings;
    let sidebar_mode = state.sidebar_mode;
    let follow_selection = state.file_browser_settings.follow_selected_commit;

    let restore_effects =
        restore.map(|snapshot| restore_on_activation(inputs, state, repo_ix, snapshot, changed));
    let repo_state = &mut state.repos[repo_ix];
    if !changed && at.is_some() && !repo_state.backend_parked {
        effects.extend(restore_effects.into_iter().flatten());
        return;
    }

    // Capture the retained diff's reload shape before resetting the history
    // selection below. Commit file metadata distinguishes submodules and
    // added/deleted preview-only files, but the selection reset deliberately
    // clears that metadata from the details pane.
    let selected_diff_reload = if changed
        && restore_effects.is_none()
        && !reuse_selected_diff
        && matches!(repo_state.open, Loadable::Ready(()))
    {
        RetainedDiffReload::capture(inputs, repo_state)
    } else {
        None
    };

    if changed {
        if at.is_none() {
            reset_to_workspace(repo_state);
        }
        repo_state.descriptor_retry_epoch = None;
        // Before `file_browser_load_for_active_files_mode` below reads the
        // source, so the one load it emits already carries the live tree.
        super::effects::sync_file_browser_to_selection(repo_state, follow_selection, sidebar_mode);

        if at.is_none() {
            // Entering a tab is a step of its own: the entry the tab was left
            // on stays in its history, where Back finds it again.
            let snapshot = repo_state.main_view_snapshot();
            repo_state
                .navigation
                .main_history
                .reconcile_view(snapshot, true, false);
        }
    }

    // Session-restore placeholders and repos still opening do not have a backend handle yet.
    // Defer handle-dependent refreshes until RepoOpenedOk installs the handle and schedules the
    // initial refresh for the active repo.
    if repo_state.backend_parked || !matches!(repo_state.open, Loadable::Ready(())) {
        repo_state.last_active_at = Some(now);
        append_open_repo_effect_if_not_loaded(repo_state, effects);
        if let Some(effect) = persist_effect {
            effects.push(effect);
        }
        return;
    }

    // A monitor kept running while this tab was inactive saw nothing change:
    // its status, history, refs and worktree list are what the refresh below
    // would load again. The retained diff is current for the same reason.
    let reuse_retained =
        changed && unchanged && repo_switch_state_complete(repo_state, git_log_settings);
    repo_state.left_mid_refresh = false;
    let use_full_refresh = changed
        && !reuse_retained
        && !repo_switch_can_use_primary_refresh(repo_state, git_log_settings, now);
    repo_state.last_active_at = Some(now);
    let selected_history_reloads = if changed {
        selected_history_reloads_for_activation(repo_state, restore_effects.is_none())
    } else {
        Default::default()
    };

    // On focus events the UI can re-send SetActiveRepo for the already-active repo. Avoid
    // re-running the full refresh fan-out in that case: prioritize the minimum set that
    // keeps the UI correct and responsive.
    let file_browser_load = file_browser_load_for_active_files_mode(sidebar_mode, repo_state);
    let extra_effect_capacity = background_metadata_effect_capacity()
        + usize::from(selected_diff_reload.is_some())
        + selected_history_reloads.len()
        + usize::from(persist_effect.is_some())
        + usize::from(changed)
        + usize::from(changed)
        + usize::from(changed && !use_full_refresh)
        + usize::from(file_browser_load.is_some())
        + usize::from(repo_state.sidebar_data_request.worktrees)
        + usize::from(repo_state.sidebar_data_request.submodules)
        + usize::from(repo_state.sidebar_data_request.stashes)
        + usize::from(repo_state.sidebar_data_request.tags)
        + usize::from(changed);
    let base_effect_capacity = if use_full_refresh {
        refresh_full_effect_capacity()
    } else {
        refresh_primary_effect_capacity()
    };
    debug_assert!(
        base_effect_capacity + extra_effect_capacity <= SET_ACTIVE_REPO_INLINE_EFFECT_CAPACITY
    );
    if reuse_retained {
        append_unmonitored_effects(repo_state, commit_identity_resolver_installed, effects);
    } else {
        if use_full_refresh {
            append_refresh_full_effects(repo_state, git_log_settings, effects);
        } else {
            append_refresh_primary_effects(repo_state, effects);
        }
        if changed && !use_full_refresh && repo_state.loads_in_flight.request(LoadKind::Branches) {
            effects.push(Effect::References(ReferenceEffect::LoadBranches {
                repo_id,
            }));
        }
        if changed {
            append_repo_switch_worktree_refresh_effect(repo_state, effects);
        }
    }
    append_ensure_sidebar_data_effects(repo_state, effects);
    if let Some(effect) = file_browser_load {
        effects.push(effect);
    }
    if changed {
        append_auto_background_metadata_effects(repo_state, git_log_settings, effects);
        effects.extend(super::maintenance::request_check_for(
            inputs,
            maintenance_settings,
            repo_state,
        ));
    }

    if let Some(selected_diff_reload) = selected_diff_reload {
        selected_diff_reload.append(repo_state, effects);
    }
    append_selected_history_reload_effects(repo_id, repo_state, selected_history_reloads, effects);
    // The restored entry's own loads; unbounded, so not in the inline
    // capacity above.
    effects.extend(restore_effects.into_iter().flatten());
    if changed {
        // Hosted panes whose loads the deactivation cancelled; unbounded, so
        // not in the inline capacity above.
        super::diff_session::resume_queued_loads(repo_state, effects);
    }
    if let Some(effect) = persist_effect {
        effects.push(effect);
    }
}

pub(super) fn clone_repo(state: &mut AppState, request: CloneRequest) -> Vec<Effect> {
    state.clone = Some(CloneOpState {
        url: Arc::<str>::from(request.url.as_str()),
        dest: Arc::new(request.dest.clone()),
        status: CloneOpStatus::Running,
        progress: CloneProgressMeter::default(),
        seq: 0,
        output_tail: VecDeque::new(),
    });
    vec![Effect::CloneRepo {
        request,
        remote_url_policy: state.remote_url_policy,
        auth: None,
    }]
}

fn parse_clone_progress_percent(line: &str) -> Option<u8> {
    let percent_ix = line.find('%')?;
    let before_percent = &line.as_bytes()[..percent_ix];
    let end = before_percent
        .iter()
        .rposition(|byte| !byte.is_ascii_whitespace())?
        + 1;
    let start = before_percent[..end]
        .iter()
        .rposition(|byte| !byte.is_ascii_digit())
        .map_or(0, |ix| ix + 1);
    let digits = &before_percent[start..end];
    if digits.is_empty() {
        return None;
    }
    // Byte indices rather than `line[start..end]` because `end` can land inside a
    // multi-byte char -- a trailing `\u{e4}` is neither whitespace nor a digit, so
    // the scans stop on its continuation byte and string slicing would panic
    // there. Every byte that survives both scans is an ASCII digit, so this
    // conversion cannot actually fail.
    let digits = std::str::from_utf8(digits).ok()?;
    digits.parse::<u8>().ok().map(|percent| percent.min(100))
}

fn parse_clone_progress_meter(line: &str) -> Option<CloneProgressMeter> {
    let stage = if line.starts_with("Resolving deltas:") || line.starts_with("Updating files:") {
        CloneProgressStage::RemoteObjects
    } else if line.starts_with("Receiving objects:")
        || line.starts_with("remote: Counting objects:")
        || line.starts_with("remote: Compressing objects:")
    {
        CloneProgressStage::Loading
    } else {
        return None;
    };
    let percent = parse_clone_progress_percent(line)?;
    Some(CloneProgressMeter { stage, percent })
}

pub(super) fn abort_clone_repo(state: &mut AppState, dest: PathBuf) -> Vec<Effect> {
    let Some(op) = state.clone.as_mut() else {
        return Vec::new();
    };
    if op.dest.as_ref() != &dest || !matches!(op.status, CloneOpStatus::Running) {
        return Vec::new();
    }

    op.status = CloneOpStatus::Cancelling;
    op.seq = op.seq.wrapping_add(1);
    vec![Effect::Control(ControlEffect::AbortCloneRepo { dest })]
}

pub(super) fn clone_repo_progress(
    state: &mut AppState,
    dest: Arc<PathBuf>,
    line: String,
) -> Vec<Effect> {
    const MAX_LINES: usize = 80;

    if let Some(op) = state.clone.as_mut()
        && matches!(op.status, CloneOpStatus::Running)
        && op.dest.as_ref() == dest.as_ref()
    {
        op.seq = op.seq.wrapping_add(1);
        if let Some(progress) = parse_clone_progress_meter(&line) {
            op.progress = progress;
        }
        if !line.trim().is_empty() {
            if op.output_tail.capacity() < MAX_LINES {
                op.output_tail
                    .reserve(MAX_LINES.saturating_sub(op.output_tail.capacity()));
            }
            if op.output_tail.len() == MAX_LINES {
                op.output_tail.pop_front();
            }
            op.output_tail.push_back(line);
        }
    }
    Vec::new()
}

/// What a failed clone's notice says. Once Git has fetched the repository
/// it keeps it and it is opened, so the notice leads with that and with
/// what is left to do, ahead of Git's own output.
fn clone_failure_summary(error: &Error) -> String {
    let kept = match error.kind() {
        ErrorKind::Git(failure) => match failure.id() {
            GitFailureId::CloneCheckoutFailed => Some((
                "Repository cloned, but its files could not be checked out",
                "It is open without its files. Fix what Git reports, then use Reset hard on its latest commit.",
            )),
            GitFailureId::CloneFailedAfterCheckout => Some((
                "Repository cloned, but Git reported an error afterwards",
                "It is open with its files. Git's report says what failed after the checkout.",
            )),
            _ => None,
        },
        _ => None,
    };
    match kept {
        Some((what_happened, what_is_left)) => format!(
            "{what_happened}\n\n{what_is_left}\n\n{}",
            failure_details(error)
        ),
        None => format_failure_summary("Clone", error),
    }
}

pub(super) fn clone_repo_finished(
    state: &mut AppState,
    url: String,
    dest: PathBuf,
    result: std::result::Result<CommandOutput, Error>,
    handled_by_auth_prompt: bool,
) -> Vec<Effect> {
    if let Some(op) = state.clone.as_mut()
        && op.dest.as_ref() == &dest
    {
        op.url = Arc::<str>::from(url.as_str());
        op.status = match result {
            Ok(_) => CloneOpStatus::FinishedOk,
            Err(ref error)
                if matches!(op.status, CloneOpStatus::Cancelling)
                    && (handled_by_auth_prompt || matches!(error.kind(), ErrorKind::Cancelled)) =>
            {
                CloneOpStatus::Cancelled
            }
            Err(_) if handled_by_auth_prompt => CloneOpStatus::WaitingForAuthentication,
            Err(e) => CloneOpStatus::FinishedErr(clone_failure_summary(&e)),
        };
        op.seq = op.seq.wrapping_add(1);
    } else {
        state.clone = Some(CloneOpState {
            url: Arc::<str>::from(url.as_str()),
            dest: Arc::new(dest),
            status: match result {
                Ok(_) => CloneOpStatus::FinishedOk,
                Err(_) if handled_by_auth_prompt => CloneOpStatus::WaitingForAuthentication,
                Err(e) => CloneOpStatus::FinishedErr(clone_failure_summary(&e)),
            },
            progress: CloneProgressMeter::default(),
            seq: 1,
            output_tail: VecDeque::new(),
        });
    }
    Vec::new()
}

/// What a repository was asked to do once it has opened.
#[derive(Default)]
struct AwaitedOpen {
    git_flow_finish: Option<Box<crate::msg::GitFlowCommandKind>>,
    update_submodules: bool,
}

impl AwaitedOpen {
    fn take(pending: &mut crate::model::RepoPendingState) -> Self {
        Self {
            git_flow_finish: pending.git_flow_finish.take(),
            update_submodules: std::mem::take(&mut pending.update_submodules),
        }
    }

    fn effects(self, state: &mut AppState, repo_id: RepoId) -> Vec<Effect> {
        let mut effects = Vec::new();
        if let Some(command) = self.git_flow_finish {
            effects.extend(super::git_flow::command_effects(state, repo_id, *command));
        }
        if self.update_submodules {
            effects.extend(super::submodule_trust::update_submodules(state, repo_id));
        }
        effects
    }
}

pub(super) fn repo_opened_ok(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    spec: RepoSpec,
    repo: Arc<dyn GitRepository>,
    preferences: Option<crate::model::RepositoryPreferencesSnapshot>,
    repository_mode: gitcomet_core::domain::RepositoryMode,
    head_commit: Option<gitcomet_core::domain::CommitId>,
) -> Vec<Effect> {
    let Some(opening) = state.repos.iter().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    let resuming = opening.resumes_parked_backend();
    let common_dir = repo.common_dir().map(Arc::<std::path::Path>::from);
    let is_linked_worktree = repo.is_linked_worktree();
    repos.opened(repo_id, opening.lifetime_id(), repo);
    if resuming {
        repo_load_trace::trace!("repo_opened_ok resuming_parked repo_id={:?}", repo_id);
        super::refresh_selected_head_gitlink(inputs, state, repo_id);
    }
    let git_log_settings = state.git_log_settings;
    let maintenance_settings = state.maintenance_settings;

    let mut committed_external_drop = None;
    let mut awaited = AwaitedOpen::default();
    let should_refresh_worktrees = state.active_repo == Some(repo_id) || resuming;
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        repo_state.set_spec(spec);
        repo_state.common_dir = common_dir;
        repo_state.is_linked_worktree = is_linked_worktree;
        let first_open = repo_state.repository_mode.is_none();
        repo_state.repository_mode = Some(repository_mode);
        repo_state.head_commit = head_commit;
        if !matches!(
            repo_state.bare_mode_conversion,
            crate::model::BareModeConversionState::Failed(_)
        ) {
            repo_state.bare_mode_conversion = crate::model::BareModeConversionState::Idle;
        }
        if repo_state.is_bare() {
            if let Some(source) = repo_state.live_file_source() {
                super::effects::retarget_file_browser(repo_state, source);
            } else {
                repo_state.file_browser.entries = Loadable::Ready(Arc::new(Vec::new()));
            }
        }
        if let Some(snapshot) = preferences {
            repo_state.history_state.history_scope = snapshot.preferences.history_mode;
            repo_state.file_browser.show_hidden = snapshot.preferences.show_hidden_files;
            repo_state.file_browser.show_ignored = snapshot.preferences.show_ignored_files;
            repo_state.shared_preferences = Some(snapshot);
            repo_state.branch_sidebar_rev += 1;
        }
        if repo_state.commit_external_drop_open() {
            committed_external_drop = Some((
                repo_state.spec.workdir.clone(),
                repo_state.history_state.history_scope,
            ));
        }
        repo_state.set_open(Loadable::Ready(()));
        awaited = AwaitedOpen::take(&mut repo_state.pending);
        repo_state.backend_parked = false;
        repo_state.feedback_mut().missing_on_disk = false;
        if !should_refresh_worktrees || resuming {
            clear_cancelled_repo_loading(repo_state);
            repo_state.feedback_mut().last_error = None;
            if resuming {
                mark_parked_reads_loading(repo_state);
            }
        } else {
            repo_state.set_upstream_divergence(Loadable::Loading);
            reset_repository_reads(repo_state);
            repo_state.set_diff_target(None);
            repo_state.diff_state.clear_loads();
            repo_state.diff_state.inline_submodule_diff = None;
            repo_state.bump_diff_state_rev();
            repo_state.feedback_mut().last_error = None;
            // Reopening resets the whole repo view; saved back/forward snapshots
            // may reference commits or file revisions from before the reopen, so
            // start the navigation stacks fresh.
            repo_state.navigation.main_history.reset_on_open(first_open);
            repo_state.navigation.view_history.clear();
        }
    }

    let mut effects = Vec::new();
    effects.extend(awaited.effects(state, repo_id));
    if let Some((workdir, history_mode)) = committed_external_drop {
        effects.push(persist_session_effect(
            vec![RecentRepoChange::Promote(workdir.clone())],
            Some(repo_id),
            "opening a dropped repository",
        ));
        effects.push(persist_repo_history_mode_effect(
            Some(repo_id),
            workdir,
            history_mode,
        ));
    }

    if !should_refresh_worktrees {
        return opened_unselected(state, repo_id, effects);
    }
    let sidebar_mode = state.sidebar_mode;
    let follow_selection = state.file_browser_settings.follow_selected_commit;
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        effects.extend(refresh_full_effects(repo_state, git_log_settings));
        if resuming {
            append_resumed_selection_reloads(inputs, repo_id, repo_state, &mut effects);
        }
        super::diff_session::resume_queued_loads(repo_state, &mut effects);
        if let Some(effect) = super::effects::request_worktrees_effect(repo_state) {
            effects.push(effect);
        }
        // The history rows want this from the moment the repo opens, and the
        // switch-time trigger fires before the handle exists, so this is the
        // first point where the scan can actually run.
        if let Some(effect) = super::effects::request_worktree_dirty_effect(repo_state) {
            effects.push(effect);
        }
        if let Some(effect) = super::effects::request_large_file_support_effect(repo_state) {
            effects.push(effect);
        }
        effects.extend(super::nested_repos::automatic_scan_effect(repo_state));
        effects.extend(super::git_flow::request_load(repo_state));
        if should_refresh_worktrees {
            append_ensure_sidebar_data_effects(repo_state, &mut effects);
            super::effects::sync_file_browser_to_selection(
                repo_state,
                follow_selection,
                sidebar_mode,
            );
            if let Some(effect) = file_browser_load_for_active_files_mode(sidebar_mode, repo_state)
            {
                effects.push(effect);
            }
            append_auto_background_metadata_effects(repo_state, git_log_settings, &mut effects);
        }
        effects.extend(super::maintenance::request_check_for(
            inputs,
            maintenance_settings,
            repo_state,
        ));
        return effects;
    }

    effects
}

/// The open of a tab nobody selected loads nothing but what waited on it;
/// the tab sweep reads its mark.
fn opened_unselected(
    state: &mut AppState,
    repo_id: RepoId,
    mut effects: Vec<Effect>,
) -> Vec<Effect> {
    if let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) {
        super::diff_session::resume_queued_loads(repo, &mut effects);
        repo.tab_read = crate::model::TabRead::Queued;
    }
    effects.extend(super::repo_tabs::start_sweep(state));
    effects
}

/// A parked backend reopened: reload what the selection showed before.
fn append_resumed_selection_reloads(
    inputs: &ReducerInputs,
    repo_id: RepoId,
    repo_state: &mut RepoState,
    effects: &mut Vec<Effect>,
) {
    let reloads = selected_history_reloads_for_activation(repo_state, true);
    append_selected_history_reload_effects(repo_id, repo_state, reloads, effects);
    if let Some(target) = repo_state.diff_state.diff_target.clone() {
        let conflict = (!repo_state.diff_state.content_preview)
            .then(|| selected_conflict_target(repo_state, &target))
            .flatten();
        match conflict {
            Some(SelectedConflictTarget::Current) => {
                append_start_current_conflict_target_reload(effects, repo_state);
            }
            Some(SelectedConflictTarget::Path(path)) => {
                let path = path.to_path_buf();
                append_start_conflict_target_reload(effects, repo_state, &path);
            }
            None => {
                effects.extend(super::util::diff_reload_effects(
                    inputs, repo_state, repo_id, target,
                ));
            }
        }
        // A file selected while the backend was reopening may still
        // be waiting for attributes before its editor can decode it.
        effects.extend(super::util::reload_selected_text_attributes(repo_state));
    }
}

fn discard_failed_repo_open(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    workdir: &std::path::Path,
    message: String,
    remove_from_recents: bool,
    activation: FailedOpenActivation,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    push_notification(inputs, state, AppNotificationKind::Warning, message);

    retire::retire_repository(state, repos, repo_id);
    if let Some(ix) = state.repos.iter().position(|r| r.id == repo_id) {
        // Drops opened after this one fall back past it, so several failed
        // drops in a row still land on the tab that was active before them.
        let fallback = state.repos[ix].external_drop_previous_active_repo();
        for repo in &mut state.repos {
            if repo.external_drop_previous_active_repo() == Some(repo_id) {
                repo.set_external_drop_previous_active_repo(fallback);
            }
        }
        let was_active = state.active_repo == Some(repo_id);
        let adjacent_repo = was_active
            .then(|| state.adjacent_after_close(repo_id))
            .flatten();
        state.repos[ix].history_state.cancel_pending_reads();
        state.repos.remove(ix);
        state.bump_repo_tabs_rev();
        if was_active {
            let next_active_repo = match activation {
                FailedOpenActivation::AdjacentTab => adjacent_repo,
                FailedOpenActivation::PreviousActive(None) => None,
                FailedOpenActivation::PreviousActive(Some(previous_active)) => state
                    .repos
                    .iter()
                    .any(|repo| repo.id == previous_active)
                    .then_some(previous_active)
                    .or(adjacent_repo),
            };
            if let Some(active_repo_id) = next_active_repo {
                // Opening the provisional tab canceled the previous tab's
                // in-flight loads. Run the ordinary activation path so those
                // loads are requested again instead of leaving Ready repos
                // with status/log/branch fields stuck at NotLoaded.
                let mut activation_effects = SetActiveRepoEffects::new();
                fill_set_active_repo_inline_impl(
                    inputs,
                    state,
                    active_repo_id,
                    None,
                    &mut activation_effects,
                    false,
                    false,
                );
                effects.extend(activation_effects);
            } else {
                state.active_repo = None;
            }
        }
        let mut recent = Vec::new();
        if remove_from_recents {
            recent.push(RecentRepoChange::Remove(workdir.to_owned()));
        }
        effects.push(persist_session_effect(
            recent,
            state.active_repo,
            "discarding a failed repository open from the session",
        ));
    }
    effects
}

pub(super) fn repo_opened_err(
    inputs: &ReducerInputs,
    repos: &mut RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    spec: RepoSpec,
    error: Error,
) -> Vec<Effect> {
    if error.is_file_descriptor_exhaustion()
        && let Some(effects) = recover_descriptor_exhaustion(inputs, repos, state, repo_id)
    {
        return effects;
    }
    let Some((provisional_external_drop, previous_active_repo, resuming)) = state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .map(|repo| {
            (
                repo.is_provisional_external_drop_open(),
                repo.external_drop_previous_active_repo(),
                repo.resumes_parked_backend(),
            )
        })
    else {
        return Vec::new();
    };

    if state.repository_open_failures.len() >= 50 {
        state.repository_open_failures.pop_first();
    }
    state.repository_open_failures.insert(
        spec.workdir.clone(),
        (
            gitcomet_core::filesystem::OperationId::allocate(),
            error.to_string(),
        ),
    );
    state.repo_open_failure_revision += 1;
    Arc::make_mut(&mut state.repo_open_failures)
        .insert(spec.workdir.clone(), state.repo_open_failure_revision);
    // A tab that was open keeps its place and navigation; activation retries.
    let not_a_repository = matches!(error.kind(), ErrorKind::NotARepository) && !resuming;
    if not_a_repository || (provisional_external_drop && !error.is_file_descriptor_exhaustion()) {
        let message = if not_a_repository {
            format!(
                "No valid Git repository was found at {}.",
                spec.workdir.display()
            )
        } else {
            format!(
                "Could not open repository at {}: {error}",
                spec.workdir.display()
            )
        };
        return discard_failed_repo_open(
            inputs,
            repos,
            state,
            repo_id,
            &spec.workdir,
            message,
            not_a_repository,
            if provisional_external_drop {
                FailedOpenActivation::PreviousActive(previous_active_repo)
            } else {
                FailedOpenActivation::AdjacentTab
            },
        );
    }

    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        if repo_state.spec != spec
            || (error.is_file_descriptor_exhaustion() && !repo_state.backend_parked)
        {
            repos.published_repo_tabs_rev = None;
        }
        repo_state.set_spec(spec);
        repo_state.pending.git_flow_finish = None;
        repo_state.set_open(Loadable::Error(error.to_string()));
        if error.is_file_descriptor_exhaustion() {
            // Explicit activation can retry even if the first open never
            // installed a backend. It is still an initial open, not a resume.
            repo_state.backend_parked = true;
        }
        repo_state.feedback_mut().missing_on_disk = is_missing_repo_error(&error);
        if repo_state.feedback.missing_on_disk {
            repo_state.feedback_mut().last_error = None;
        } else {
            repo_state.feedback_mut().last_error = Some(error.to_string());
            push_diagnostic(inputs, repo_state, DiagnosticKind::Error, error.to_string());
        }
    }
    super::diff_session::settle_awaiting_backend(state, repo_id, &error)
}

#[cfg(test)]
mod tests {
    use super::parse_clone_progress_percent;

    #[test]
    fn clone_progress_percent_reads_the_digits_before_the_sign() {
        assert_eq!(
            parse_clone_progress_percent("Receiving objects:  42% (42/100)"),
            Some(42)
        );
        assert_eq!(
            parse_clone_progress_percent("remote: Counting 7% done"),
            Some(7)
        );
        assert_eq!(
            parse_clone_progress_percent("Updating files: 100% (4/4), done."),
            Some(100)
        );
    }

    #[test]
    fn clone_progress_percent_skips_whitespace_between_digits_and_sign() {
        assert_eq!(
            parse_clone_progress_percent("Receiving objects: 42 %"),
            Some(42)
        );
        assert_eq!(
            parse_clone_progress_percent("Receiving objects: 42\t%"),
            Some(42)
        );
    }

    #[test]
    fn clone_progress_percent_stops_at_the_first_non_digit() {
        // The digit run is bounded backwards, so an earlier number in the same
        // line must not be folded into it.
        assert_eq!(parse_clone_progress_percent("12 34%"), Some(34));
        assert_eq!(parse_clone_progress_percent("(42/100) 7%"), Some(7));
    }

    #[test]
    fn clone_progress_percent_rejects_lines_without_usable_digits() {
        assert_eq!(parse_clone_progress_percent("no sign here"), None);
        // `%` at byte 0 leaves an empty slice for both backward scans.
        assert_eq!(parse_clone_progress_percent("%"), None);
        assert_eq!(parse_clone_progress_percent("% (0/0)"), None);
        // Whitespace-only prefix: the non-whitespace scan finds nothing at all.
        assert_eq!(parse_clone_progress_percent("   %"), None);
        assert_eq!(parse_clone_progress_percent("done%"), None);
    }

    #[test]
    fn clone_progress_percent_handles_multibyte_text_around_the_digits() {
        // A continuation byte is neither ASCII whitespace nor an ASCII digit, so
        // both scans stop on it -- the indices must stay byte indices.
        assert_eq!(
            parse_clone_progress_percent("l\u{e4}hetet\u{e4}\u{e4}n: 42%"),
            Some(42)
        );
        assert_eq!(parse_clone_progress_percent("valmis \u{e4}%"), None);
        assert_eq!(parse_clone_progress_percent("\u{5360}7%"), Some(7));
    }

    #[test]
    fn clone_progress_percent_clamps_and_rejects_out_of_range_values() {
        // Git can report over 100 while it deltifies; anything a `u8` cannot
        // hold is treated as unparseable rather than clamped.
        assert_eq!(
            parse_clone_progress_percent("Resolving deltas: 150%"),
            Some(100)
        );
        assert_eq!(
            parse_clone_progress_percent("Resolving deltas: 255%"),
            Some(100)
        );
        assert_eq!(parse_clone_progress_percent("Resolving deltas: 300%"), None);
    }
}
