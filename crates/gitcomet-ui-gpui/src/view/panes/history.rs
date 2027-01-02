use super::super::*;
use crate::view::caches::{
    HistoryGraphStyle, HistoryListPlan, HistoryListPlanCache, HistoryShortShaVm,
    HistoryVisibleIndices, HistoryWhenVm, HistoryWorktreeChipsCache, HistoryWorktreeRowAnchor,
    analyze_history_stashes, build_history_branch_chips_by_target,
    build_history_branch_containment_bits, build_history_branch_ref_items_by_target,
    build_history_branch_text_by_target, build_history_tag_names_by_target,
    build_history_visible_indices, history_node_worktrees_by_head,
    history_ref_items_from_displayed_refs, history_worktree_chips_by_head,
    next_history_stash_tip_for_commit_ix, related_commit_contains,
};
use crate::view::gitcomet_view_requests::{RootRequest, RootRequests as _};
use crate::view::hidden_from_history::{SHOW_IN_HISTORY, hidden_from_history_note};
use crate::view::worktree_checkouts::WorktreeHead;
use gitcomet_state::history_filter::HistoryFilterMsg;
use gitcomet_state::model::{RevealProgress, SelectedWorkingTree};
use rustc_hash::FxHasher;
use smallvec::SmallVec;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

pub(in crate::view) mod annotations;
mod cache_build;
mod columns;
pub(in crate::view) mod find;
mod graph_refs;
mod history_panel;
mod indexed;
pub(in crate::view) mod indexed_graph;
mod loading;
mod scroll;
mod signatures;
mod viewport;

pub(in crate::view) use cache_build::build_history_page_graph;
use cache_build::*;
pub(in crate::view) use columns::*;

#[derive(Clone, Debug, Eq, PartialEq)]
struct HistorySelectedListIndexCache {
    repo_id: RepoId,
    log_rev: u64,
    stashes_rev: u64,
    history_scope: LogScope,
    show_working_tree_summary_row: bool,
    /// Identity of the row interleaving the cached `list_ix` was computed
    /// against; a worktree row appearing or moving shifts every index below it.
    plan_fingerprint: u64,
    selected_commit: Option<CommitId>,
    list_ix: usize,
}

/// A worktree can have its own colour even when other branches share its HEAD.
#[derive(Clone, Debug, Eq, PartialEq)]
struct HistoryLaneAnchor {
    head: CommitId,
    worktree_color: Option<history_graph::LaneColorIx>,
}

fn history_lane_anchor(
    repo: &RepoState,
    colors: &lane_colors::BranchLaneColors,
    displayed: Option<&HistoryBaseCacheRequest>,
) -> Option<HistoryLaneAnchor> {
    if repo.history_state.multi_selection.row_count() > 1 {
        return None;
    }
    let (head, worktree_color) = match history_primary_selection(repo)? {
        HistoryPrimarySelection::Worktree(path) => {
            let summary = repo
                .worktree_dirty
                .ready()?
                .iter()
                .find(|summary| summary.path == path)?;
            (summary.head.clone()?, colors.linked_worktree(summary))
        }
        HistoryPrimarySelection::WorkingTree => {
            // The synthetic summary row sits on the displayed graph's HEAD
            // until the replacement graph is ready. A clean checkout instead
            // selects the new HEAD commit as soon as the store publishes it.
            if let Some(request) = displayed {
                let head = request
                    .head_branch_target
                    .as_ref()
                    .or(request.detached_head_commit.as_ref())?;
                (head.clone(), request.graph_style.tip_colors.worktree)
            } else {
                (history_head(repo)?, colors.current_worktree(repo))
            }
        }
        HistoryPrimarySelection::Commit(commit_id) => (commit_id, None),
    };
    Some(HistoryLaneAnchor {
        head,
        worktree_color,
    })
}

/// The lane the log highlights, once the log can say.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) enum HistoryLaneHighlight {
    /// The active repository's log is not built yet.
    Pending,
    /// `None` highlights no lane, so nothing washes.
    Resolved(Option<HistoryLaneSelection>),
}

impl HistoryLaneHighlight {
    pub(in crate::view) fn lane(
        self,
    ) -> Option<crate::view::rows::history_graph_paint::SelectedLane> {
        match self {
            Self::Pending => None,
            Self::Resolved(selection) => selection.map(|selection| selection.lane),
        }
    }
}

/// Lane geometry comes from the base cache. Its owner also depends on the
/// decorations, which can change independently in Current Branch mode.
#[derive(Clone, Debug, Eq, PartialEq)]
struct HistorySelectedLaneColorCache {
    decoration_request: HistoryDecorationCacheRequest,
    anchor: HistoryLaneAnchor,
    /// `None` when the anchor is not on screen — then no lane is highlighted.
    selection: Option<HistoryLaneSelection>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct HistoryLaneSelection {
    lane: crate::view::rows::history_graph_paint::SelectedLane,
    branch: Option<SharedString>,
}

fn history_lane_selection<'a>(
    lane: Option<crate::view::rows::history_graph_paint::SelectedLane>,
    reserved_head: Option<&str>,
    decoration: impl FnOnce(usize) -> Option<&'a HistoryDecorationRowVm>,
) -> Option<HistoryLaneSelection> {
    use crate::view::caches::HistoryRefListItemKind as Kind;
    let lane = lane?;
    let branch = lane.origin().and_then(|(first, col)| {
        // Row zero's decorations identify its lane unless the graph
        // reserved column zero for a HEAD further down the log.
        if col == 0
            && first == 0
            && let Some(head) = reserved_head
        {
            return (head != "HEAD").then(|| SharedString::new(head));
        }
        let items = decoration(first).map_or(&[][..], |row| row.ref_items.as_ref());
        items
            .iter()
            .filter_map(|item| match &item.kind {
                Kind::AttachedHead { branch: name } | Kind::LocalBranch { name } => {
                    Some(lane_colors::tip_owner_rank(false, name))
                }
                Kind::RemoteBranch { branch, .. } => {
                    Some(lane_colors::tip_owner_rank(true, branch))
                }
                _ => None,
            })
            .min()
            .map(|(_, _, name)| SharedString::new(name))
    });
    Some(HistoryLaneSelection { lane, branch })
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingHistoryReveal {
    repo_id: RepoId,
    /// The reference as given, then the commit the store resolved it to.
    commit_id: CommitId,
    fallback_scope: Option<LogScope>,
    /// What the user hid that keeps this commit's branch out of the log.
    /// Without it in the shown log, the reveal says so and changes nothing.
    hidden_by: Option<SharedString>,
    target: HistoryRevealTarget,
    /// The `Msg::RevealCommit` request resolving `commit_id`, if one does.
    store_request: Option<u64>,
}

/// The ref a commit is revealed for, which decides what a miss says.
pub(in crate::view) enum RevealedRef {
    Tag(SharedString),
    Branch(BranchMenuTarget),
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum HistoryRevealTarget {
    Commit,
    Tag(SharedString),
    LinkedWorktree(PathBuf),
    OpeningTip,
}

impl PendingHistoryReveal {
    fn is_known_log_tip(&self, repo: &RepoState) -> bool {
        let history = &repo.history_state;
        if !history.history_focus.is_empty() {
            return false;
        }
        let all_branches = history.history_scope.is_all_branches();
        if (all_branches || history.history_scope.guarantees_head_visibility())
            && history_head(repo).as_ref() == Some(&self.commit_id)
        {
            return true;
        }
        if !all_branches {
            return false;
        }
        let hidden = &history.hidden_refs;
        repo.history_branches_iter().any(|branch| {
            branch.target == self.commit_id
                && !hidden.excludes(format!("refs/heads/{}", branch.name))
        }) || repo.history_remote_branches_iter().any(|branch| {
            branch.target == self.commit_id
                && !hidden.excludes(format!("refs/remotes/{}/{}", branch.remote, branch.name))
        }) || (!hidden.excludes("refs/stash")
            && repo
                .stashes
                .ready()
                .is_some_and(|stashes| stashes.iter().any(|stash| stash.id == self.commit_id)))
    }

    fn worktree_path(&self) -> Option<&std::path::Path> {
        match &self.target {
            HistoryRevealTarget::LinkedWorktree(path) => Some(path),
            _ => None,
        }
    }
}

enum OpeningTab {
    New,
    Loading(Option<FocusHandle>),
    Worktree,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct PendingHistoryRevealDecision {
    /// The focus hides the commit: clear it before widening the scope.
    clear_focus: bool,
    set_scope: Option<LogScope>,
    /// Every scope was searched and none shows the commit.
    not_found: bool,
    select_commit: Option<CommitId>,
    scroll_to_list_ix: Option<usize>,
    load_more: bool,
    clear_pending: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum HistoryCommitReferenceMatch {
    Unique { list_ix: usize, commit_id: CommitId },
    Ambiguous,
    Missing,
}

fn commit_id_matches_reference(commit_id: &CommitId, reference: &CommitId) -> bool {
    let commit_id = commit_id.as_ref();
    let reference = reference.as_ref();
    commit_id.eq_ignore_ascii_case(reference)
        || (reference.len() >= 7
            && reference.len() < commit_id.len()
            && commit_id
                .get(..reference.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(reference)))
}

fn history_selected_list_index_cache_matches(
    cache: &HistorySelectedListIndexCache,
    repo_id: RepoId,
    log_rev: u64,
    stashes_rev: u64,
    history_scope: LogScope,
    plan: &HistoryListPlan,
    selected_commit: Option<&CommitId>,
) -> bool {
    cache.repo_id == repo_id
        && cache.log_rev == log_rev
        && cache.stashes_rev == stashes_rev
        && cache.history_scope == history_scope
        && cache.show_working_tree_summary_row == plan.show_working_tree_summary_row()
        && cache.plan_fingerprint == plan.fingerprint()
        && cache.selected_commit.as_ref() == selected_commit
}

fn set_history_selected_list_index_cache(
    cache: &mut Option<HistorySelectedListIndexCache>,
    repo_id: RepoId,
    log_rev: u64,
    stashes_rev: u64,
    history_scope: LogScope,
    plan: &HistoryListPlan,
    selected_commit: Option<CommitId>,
    list_ix: usize,
) {
    *cache = Some(HistorySelectedListIndexCache {
        repo_id,
        log_rev,
        stashes_rev,
        history_scope,
        show_working_tree_summary_row: plan.show_working_tree_summary_row(),
        plan_fingerprint: plan.fingerprint(),
        selected_commit,
        list_ix,
    });
}

/// The row that should read as selected in the active workspace's history.
///
/// An explicit selection wins while the user remains in the tab. With no
/// explicit selection, the live workspace is the focus: its uncommitted row
/// when one exists, otherwise the commit at HEAD.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) enum HistoryPrimarySelection {
    WorkingTree,
    Commit(CommitId),
    Worktree(PathBuf),
}

struct PendingHistorySelection {
    request_id: u64,
    selection: HistoryPrimarySelection,
    multi_selection: PendingHistoryMembers,
}

struct PendingCommitStep {
    repo_id: RepoId,
    epoch: gitcomet_state::model::RepoLoadEpoch,
    walk: gitcomet_core::services::HistoryWalk,
    author: Option<String>,
    focus: gitcomet_core::domain::HistoryFocusSet,
    from: HistoryPrimarySelection,
    page: Arc<LogPage>,
    snapshot: Option<gitcomet_core::services::HistorySnapshot>,
    log_rev: u64,
}

/// Keep a pending indexed range compact: shift-clicking across a large
/// history must not materialize its commit IDs on the UI thread. Membership
/// is only needed if another modifier click arrives before the acknowledgment.
enum PendingHistoryMembers {
    Commits(gitcomet_state::model::CommitMultiSelection),
    IndexedRange {
        projection: gitcomet_core::history_index::HistoryProjection,
        rows: std::ops::RangeInclusive<usize>,
        anchor: Option<CommitId>,
        anchor_index: usize,
        log_rev: u64,
    },
}

impl PendingHistoryMembers {
    fn anchor(&self) -> Option<&CommitId> {
        match self {
            Self::Commits(selection) => selection.anchor.as_ref(),
            Self::IndexedRange { anchor, .. } => anchor.as_ref(),
        }
    }

    fn materialize(&self) -> gitcomet_state::model::CommitMultiSelection {
        match self {
            Self::Commits(selection) => selection.clone(),
            Self::IndexedRange {
                projection,
                rows,
                anchor,
                anchor_index,
                log_rev,
            } => gitcomet_state::model::CommitMultiSelection {
                commits: Arc::new(
                    rows.clone()
                        .filter_map(|row| projection.commit_id(row))
                        .collect(),
                ),
                working_tree: None,
                anchor: anchor.clone(),
                anchor_index: Some(*anchor_index),
                anchor_log_rev: Some(*log_rev),
            },
        }
    }
}

fn waiting_for_history_head(repo: &RepoState) -> bool {
    if repo.is_bare() || repo.detached_head_commit.is_some() {
        return false;
    }
    match &repo.head_branch {
        Loadable::Loading | Loadable::NotLoaded => true,
        Loadable::Ready(name) if name == "HEAD" => {
            matches!(repo.worktrees, Loadable::Loading | Loadable::NotLoaded)
        }
        Loadable::Ready(_) => matches!(repo.branches, Loadable::Loading | Loadable::NotLoaded),
        Loadable::Error(_) => false,
    }
}

fn history_head(repo: &RepoState) -> Option<CommitId> {
    repo.head_commit_id()
        .or_else(|| lane_colors::detached_head(repo).cloned())
}

pub(in crate::view) fn history_primary_selection(
    repo: &RepoState,
) -> Option<HistoryPrimarySelection> {
    if let Some(path) = &repo.history_state.worktree_selection {
        return Some(HistoryPrimarySelection::Worktree(path.clone()));
    }
    if let Some(commit_id) = &repo.history_state.selected_commit {
        return Some(HistoryPrimarySelection::Commit(commit_id.clone()));
    }
    match repo.shown_working_tree_selection() {
        Some(SelectedWorkingTree::Own) => Some(HistoryPrimarySelection::WorkingTree),
        None => history_head(repo).map(HistoryPrimarySelection::Commit),
    }
}

fn peek_history_selected_list_index(
    cache: Option<&HistorySelectedListIndexCache>,
    repo_id: RepoId,
    log_rev: u64,
    stashes_rev: u64,
    history_scope: LogScope,
    plan: &HistoryListPlan,
    selection: Option<&HistoryPrimarySelection>,
    visible_indices: &HistoryVisibleIndices,
    commits: &[Commit],
) -> Option<usize> {
    let selected_commit = match selection? {
        HistoryPrimarySelection::WorkingTree => {
            return plan.show_working_tree_summary_row().then_some(0);
        }
        HistoryPrimarySelection::Worktree(_) => return None,
        HistoryPrimarySelection::Commit(commit_id) => commit_id,
    };

    if let Some(list_ix) = cache
        .filter(|entry| {
            history_selected_list_index_cache_matches(
                entry,
                repo_id,
                log_rev,
                stashes_rev,
                history_scope,
                plan,
                Some(selected_commit),
            )
        })
        .map(|entry| entry.list_ix)
    {
        return Some(list_ix);
    }

    match visible_commit_match_for_reference(selected_commit, visible_indices, commits, plan) {
        HistoryCommitReferenceMatch::Unique { list_ix, .. } => Some(list_ix),
        HistoryCommitReferenceMatch::Ambiguous | HistoryCommitReferenceMatch::Missing => None,
    }
}

fn visible_commit_match_for_reference(
    reference: &CommitId,
    visible_indices: &HistoryVisibleIndices,
    commits: &[Commit],
    plan: &HistoryListPlan,
) -> HistoryCommitReferenceMatch {
    let mut found = None;

    for (visible_ix, commit_ix) in visible_indices.iter().enumerate() {
        let Some(commit) = commits.get(commit_ix) else {
            continue;
        };
        if !commit_id_matches_reference(&commit.id, reference) {
            continue;
        }

        let next = (plan.list_ix_for_visible(visible_ix), commit.id.clone());
        if found.is_some() {
            return HistoryCommitReferenceMatch::Ambiguous;
        }
        found = Some(next);
    }

    if let Some((list_ix, commit_id)) = found {
        HistoryCommitReferenceMatch::Unique { list_ix, commit_id }
    } else {
        HistoryCommitReferenceMatch::Missing
    }
}

/// What clicking a worktree in the sidebar should focus in the log.
#[derive(Clone, Debug, Eq, PartialEq)]
enum WorktreeRevealTarget {
    /// The pinned row at the top -- only this tab's own changes live there.
    WorkingTreeSummaryRow,
    /// A linked worktree's own uncommitted-changes row.
    WorktreeRow {
        head: CommitId,
        fallback_scope: Option<LogScope>,
    },
    Commit {
        head: CommitId,
        fallback_scope: Option<LogScope>,
    },
    /// A clean worktree whose HEAD we could not resolve; nothing to aim at.
    Nothing,
}

/// One rule for every worktree row: its changes if it has any, otherwise the
/// commit it sits on. Where "its changes" live differs -- this tab's are pinned
/// at the top of the log, every other worktree's are a row of their own.
///
/// `worktree_is_dirty` is `None` while the scan has not answered for this
/// worktree yet, which is not the same as answering that it is clean: aiming at
/// the commit on an unknown commits to a row set that is about to grow, and the
/// first scan reply then shifts the log under the user. Aiming at the row
/// instead costs nothing when the guess is wrong -- the reveal keeps the commit
/// as its scroll target until the row exists, and a worktree that turns out
/// clean has its selection dropped by the reducer.
fn worktree_reveal_target(
    is_current: bool,
    current_has_changes: bool,
    worktree_is_dirty: Option<bool>,
    head: Option<CommitId>,
) -> WorktreeRevealTarget {
    if is_current && current_has_changes {
        return WorktreeRevealTarget::WorkingTreeSummaryRow;
    }
    let Some(head) = head else {
        return WorktreeRevealTarget::Nothing;
    };
    let fallback_scope = Some(if is_current {
        LogScope::FullReachable
    } else {
        LogScope::AllBranches
    });
    if !is_current && worktree_is_dirty != Some(false) {
        return WorktreeRevealTarget::WorktreeRow {
            head,
            fallback_scope,
        };
    }
    WorktreeRevealTarget::Commit {
        head,
        fallback_scope,
    }
}

/// Where the worktree row for `path` currently sits, if anywhere.
fn worktree_row_list_ix(
    plan: &HistoryListPlan,
    repo: Option<&RepoState>,
    path: &std::path::Path,
) -> Option<usize> {
    let Loadable::Ready(dirty) = &repo?.worktree_dirty else {
        return None;
    };
    let worktree_ix = dirty.iter().position(|summary| summary.path == path)?;
    plan.list_ix_for_worktree(worktree_ix)
}

fn resolve_history_selected_list_index(
    cache: &mut Option<HistorySelectedListIndexCache>,
    repo_id: RepoId,
    log_rev: u64,
    stashes_rev: u64,
    history_scope: LogScope,
    plan: &HistoryListPlan,
    selection: Option<&HistoryPrimarySelection>,
    visible_indices: &HistoryVisibleIndices,
    commits: &[Commit],
) -> Option<usize> {
    let list_ix = peek_history_selected_list_index(
        cache.as_ref(),
        repo_id,
        log_rev,
        stashes_rev,
        history_scope,
        plan,
        selection,
        visible_indices,
        commits,
    )?;
    set_history_selected_list_index_cache(
        cache,
        repo_id,
        log_rev,
        stashes_rev,
        history_scope,
        plan,
        match selection {
            Some(HistoryPrimarySelection::Commit(commit_id)) => Some(commit_id.clone()),
            Some(HistoryPrimarySelection::WorkingTree | HistoryPrimarySelection::Worktree(_))
            | None => None,
        },
        list_ix,
    );
    Some(list_ix)
}

#[allow(clippy::too_many_arguments)]
fn decide_pending_history_reveal(
    pending: &PendingHistoryReveal,
    active_repo_id: Option<RepoId>,
    current_scope: Option<LogScope>,
    selected_commit: Option<&CommitId>,
    _log_rev: u64,
    _stashes_rev: u64,
    log_loading_more: bool,
    display_page: Option<&LogPage>,
    live_page_has_more: Option<bool>,
    cache_request_matches: bool,
    visible_indices: Option<&HistoryVisibleIndices>,
    plan: &HistoryListPlan,
    _selected_list_index_cache: Option<&HistorySelectedListIndexCache>,
    focus_active: bool,
) -> PendingHistoryRevealDecision {
    let mut decision = PendingHistoryRevealDecision::default();

    if active_repo_id != Some(pending.repo_id) {
        decision.clear_pending = true;
        return decision;
    }

    let Some(current_scope) = current_scope else {
        decision.clear_pending = true;
        return decision;
    };

    // Selecting a target that is *not* loaded yet is `Msg::RevealCommit`'s job:
    // it resolves the reference against the object database and shows the commit
    // straight away, without this deciding anything about a row it cannot see.
    //
    // A full id already sitting in the loaded page is the exception. Selecting it
    // needs no round-trip, and cannot flicker either: page reconciliation only
    // clears a selection the page does not contain.
    let Some(display_page) = display_page else {
        return decision;
    };
    if selected_commit != Some(&pending.commit_id)
        && display_page
            .commits
            .iter()
            .any(|commit| commit.id == pending.commit_id)
    {
        decision.select_commit = Some(pending.commit_id.clone());
    }

    if !cache_request_matches {
        return decision;
    }
    let Some(visible_indices) = visible_indices else {
        return decision;
    };

    match visible_commit_match_for_reference(
        &pending.commit_id,
        visible_indices,
        &display_page.commits,
        plan,
    ) {
        HistoryCommitReferenceMatch::Unique { list_ix, commit_id } => {
            // The row carries the full id; an abbreviated reference upgrades to
            // it here even if the resolve reply has not landed yet.
            if selected_commit != Some(&commit_id) {
                decision.select_commit = Some(commit_id);
            }
            decision.scroll_to_list_ix = Some(list_ix);
            decision.clear_pending = true;
            return decision;
        }
        HistoryCommitReferenceMatch::Ambiguous => {
            decision.select_commit = None;
            decision.clear_pending = true;
            return decision;
        }
        HistoryCommitReferenceMatch::Missing => {}
    }

    match live_page_has_more {
        Some(true) => {
            decision.load_more = !log_loading_more;
            return decision;
        }
        Some(false) => {}
        None => return decision,
    }

    // A focus reseeds the walk from its refs in every scope, so widening the
    // scope alone cannot reach a commit it excludes.
    if pending.fallback_scope.is_some() && focus_active {
        decision.clear_focus = true;
        return decision;
    }
    if let Some(fallback_scope) = pending.fallback_scope
        && current_scope != fallback_scope
    {
        decision.set_scope = Some(fallback_scope);
        return decision;
    }

    decision.not_found = true;
    decision.clear_pending = true;
    decision
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum HistoryStep {
    AnyRow,
    CommitRow,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum RowScroll {
    Nearest,
    CenterIfHidden,
    Center,
}

pub(in super::super) struct HistoryView {
    #[cfg(any(test, feature = "benchmarks"))]
    pub(in crate::view) render_count: usize,
    pub(in super::super) store: crate::view::pane_store::PaneStore,
    state: Arc<AppState>,
    active_repo_index: ActiveRepoIndex,
    pub(in super::super) ui_scale_percent: u32,
    pub(in crate::view) appearance_metrics: crate::appearance::Appearance,
    pub(in super::super) date_time_format: DateTimeFormat,
    pub(in super::super) timezone: Timezone,
    pub(in super::super) show_timezone: bool,
    pub(in super::super) history_relative_dates: bool,
    pub(in super::super) history_highlight_commit_chain: bool,
    _ui_model_subscription: gpui::Subscription,
    selected_lanes: Entity<lane_colors::SelectedLaneColors>,
    root_view: WeakEntity<GitCometView>,
    /// Read for whether the diff sits below History in the split.
    diff_renderer: WeakEntity<DiffRenderer>,
    tooltip_host: WeakEntity<TooltipHost>,
    /// Which row sub-area the pointer is over, so the shared tooltip is only
    /// rewritten when the hover actually moves rather than on every pixel.
    row_hover: Option<(usize, HistoryRowHoverArea)>,
    row_hover_scroll_position: f64,
    /// Exactly what we last handed the shared host, so we only ever retract
    /// our own tooltip and never one another surface has since set.
    row_hover_tooltip: Option<SharedString>,
    notify_fingerprint: u64,
    pub(in super::super) active_context_menu_invoker: Option<SharedString>,
    pub(in super::super) last_window_size: Size<Pixels>,
    pub(in super::super) history_content_width: Pixels,
    shares_canvas: bool,

    pub(in super::super) history_cache_seq: u64,
    pub(in super::super) history_cache_inflight: Option<HistoryCacheBuildRequest>,
    history_col_branch_design: f32,
    history_col_graph_design: f32,
    history_col_author_design: f32,
    history_col_date_design: f32,
    history_col_sha_design: f32,
    pub(in super::super) history_col_branch: Pixels,
    pub(in super::super) history_col_graph: Pixels,
    pub(in super::super) history_col_author: Pixels,
    pub(in super::super) history_col_date: Pixels,
    pub(in super::super) history_col_sha: Pixels,
    pub(in super::super) history_branch_names: HistoryBranchNamesMode,
    pub(in super::super) history_show_graph: bool,
    pub(in super::super) history_show_graph_gradient: bool,
    pub(in super::super) history_show_author: bool,
    pub(in super::super) history_show_date: bool,
    pub(in super::super) history_show_sha: bool,
    pub(in super::super) history_show_tags: bool,
    pub(in super::super) history_auto_fetch_tags_on_repo_activation: bool,
    pub(in super::super) history_col_resize: Option<HistoryColResizeState>,
    pub(in super::super) history_cache: Option<HistoryCache>,
    pending_history_cache: Option<HistoryCache>,
    history_selected_list_index_cache: Option<HistorySelectedListIndexCache>,
    selected_branch: Option<SelectedBranch>,
    pending_history_reveal: Option<PendingHistoryReveal>,
    opening_tab: Option<OpeningTab>,
    pending_commit_step: Option<PendingCommitStep>,
    last_page_request: std::sync::Weak<AppState>,
    /// Last browse-point commit we scrolled to, so a new one is revealed only when
    /// the historical browse point actually changes.
    last_browse_commit: Option<CommitId>,
    worktree_summary_cache: WorktreeSummaryCache,
    history_list_plan_cache: Option<HistoryListPlanCache>,
    presented_history: Option<viewport::PresentedHistory>,
    scroll_interaction: scroll::SharedScrollInteraction,
    pub(in crate::view) indexed: indexed::IndexedViewState,
    retained_indexed_tabs: FxHashMap<RepoId, indexed::RetainedTab>,
    pub(in crate::view) loading: loading::HistoryLoading,
    history_selected_lane_color_cache: Option<HistorySelectedLaneColorCache>,
    pub(in super::super) history_stash_ids_cache: Option<HistoryStashIdsCache>,
    pub(in crate::view) graph_refs: graph_refs::GraphRefsCache,
    history_worktree_chips_cache: Option<HistoryWorktreeChipsCache>,
    pub(in super::super) history_scroll: UniformListScrollHandle,
    pub(in super::super) history_panel_focus_handle: FocusHandle,
    pub(in crate::view) history_annotations: Option<annotations::HistoryAnnotations>,
    /// Minute tick that re-renders the table while the relative date format is
    /// active, so "2 mins ago" labels don't freeze. `None` for absolute formats.
    relative_time_tick: Option<gpui::Task<()>>,
    signature_viewport: Option<signatures::ViewportKey>,
    signature_debounce: Option<gpui::Task<()>>,
    /// The Cmd-F find bar, created the first time it opens.
    find: Option<find::HistoryFind>,
    // Inputs can arrive before the store publishes their selections. Keep the
    // outstanding destinations so navigation starts from the latest intent.
    pending_history_selections: std::collections::VecDeque<PendingHistorySelection>,
}

/// Canvas sub-areas drive the shared [`TooltipHost`] without retained tooltips.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum HistoryRowHoverArea {
    Signature,
    ComparisonMark,
    Date,
    Author,
    Worktree,
}

impl HistoryView {
    /// Point the shared tooltip host at the row sub-area now under the pointer.
    ///
    /// Deliberately does not `notify`: nothing in the row's paint depends on this
    /// hover, so repainting every row on pointer movement would be pure waste.
    pub(in crate::view) fn update_history_row_hover(
        &mut self,
        next: Option<(usize, HistoryRowHoverArea)>,
        tooltip: Option<SharedString>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.row_hover == next && (next.is_none() || self.row_hover(cx) == next) {
            return;
        }
        self.row_hover = next;
        self.row_hover_scroll_position = self.history_scroll_position();
        let Some(host) = self.tooltip_host.upgrade() else {
            return;
        };
        let previous = self.row_hover_tooltip.take();
        self.row_hover_tooltip = tooltip.clone();
        host.update(cx, |host, cx| match tooltip {
            Some(text) => {
                host.set_tooltip_text_if_changed(Some(text), cx);
            }
            None => {
                // Retract only our own text. A blanket `clear_tooltip` would
                // also cancel a pending reveal another surface just armed.
                if let Some(previous) = previous {
                    host.clear_tooltip_if_matches(&previous, cx);
                }
            }
        });
    }

    /// Forget the hover without touching the host.
    ///
    /// Any mouse-down clears the host from the window root, which would leave
    /// this mirror claiming a tooltip that is no longer shown — and then the
    /// equality gate would suppress re-showing it until the pointer left the
    /// cell and came back.
    pub(in crate::view) fn reset_history_row_hover(&mut self) {
        self.row_hover = None;
        self.row_hover_tooltip = None;
    }

    pub(in crate::view) fn row_hover(&self, cx: &App) -> Option<(usize, HistoryRowHoverArea)> {
        let host = self.tooltip_host.upgrade()?;
        let tooltip = self.row_hover_tooltip.as_ref()?;
        host.read(cx)
            .tooltip_text_matches(tooltip)
            .then_some(self.row_hover)
            .flatten()
    }

    /// Virtualization can remove the owning row and its mouse listener entirely.
    /// Check the active viewport when the list lays out, including scrollbar
    /// drags and programmatic reveals that do not send a wheel event.
    pub(in crate::view) fn clear_history_row_hover_if_scrolled(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.row_hover.is_some()
            && self.history_scroll_position() != self.row_hover_scroll_position
        {
            self.update_history_row_hover(None, None, cx);
        }
    }

    /// Window-space bounds of the active repository's history list once it
    /// has been laid out, for scripted input that must land on it.
    pub(in crate::view) fn history_viewport_bounds(&self) -> Option<Bounds<Pixels>> {
        let active = self.active_repo_id()?;
        if self.indexed.presentation.is_some() {
            let (repo_id, bounds) = self.scroll_interaction.borrow().viewport_bounds?;
            return (repo_id == active).then_some(bounds);
        }
        // The list's bounds outlive a repository switch; its cache does not.
        let cache_repo = self.history_cache.as_ref()?.base.request.repo_id;
        let bounds = self.history_scroll.0.borrow().base_handle.bounds();
        (cache_repo == active && bounds.size.height > px(0.0)).then_some(bounds)
    }

    /// Geometry for native pointer dispatch in the opt-in performance driver.
    pub(in crate::view) fn scenario_drag_points(
        &self,
        fraction: f32,
    ) -> Option<(Point<Pixels>, Point<Pixels>)> {
        let bounds = self.history_viewport_bounds()?;
        let scroll = self.scroll_interaction.borrow();
        let start = if let Some(logical) = &scroll.logical {
            let position = if logical.max() > 0.0 {
                logical.position() / logical.max()
            } else {
                0.0
            };
            point(
                // The measured content canvas excludes the scrollbar gutter.
                bounds.right() + px(8.0),
                bounds.top() + px(16.0) + (bounds.size.height - px(32.0)) * position as f32,
            )
        } else {
            point(bounds.right() + px(8.0), bounds.top() + px(28.0))
        };
        Some((
            start,
            point(start.x, bounds.top() + bounds.size.height * fraction),
        ))
    }

    pub(in crate::view) fn history_scroll_position(&self) -> f64 {
        self.scroll_interaction
            .borrow()
            .logical
            .as_ref()
            .map_or_else(
                || {
                    f64::from(f32::from(
                        -self.history_scroll.0.borrow().base_handle.offset().y,
                    ))
                },
                |logical| logical.position(),
            )
    }

    /// The absolute, timezone-qualified rendering of a commit time, for the date
    /// column's tooltip. Built on demand from the pointer handler so a relative
    /// label like "4 days ago" costs nothing until someone actually hovers it.
    pub(in crate::view) fn full_commit_time_text(
        &self,
        time: std::time::SystemTime,
    ) -> SharedString {
        let mut text = String::with_capacity(32);
        crate::view::date_time::format_datetime_into(
            &mut text,
            time,
            self.date_time_format,
            self.timezone,
            true,
        );
        text.into()
    }

    #[cfg(test)]
    fn notify_fingerprint_for(state: &AppState, show_history_tags: bool) -> u64 {
        Self::fingerprint_with_repo(
            state,
            ActiveRepoIndex::default().get(state),
            show_history_tags,
        )
    }

    fn fingerprint_with_repo(
        state: &AppState,
        repo: Option<&RepoState>,
        show_history_tags: bool,
    ) -> u64 {
        let mut hasher = FxHasher::default();
        state.active_repo.hash(&mut hasher);
        state
            .git_log_settings
            .verify_commit_signatures
            .hash(&mut hasher);

        if let Some(repo) = repo {
            repo.repository_mode.hash(&mut hasher);
            repo.history_state.log_rev.hash(&mut hasher);
            repo.history_state.history_scope.hash(&mut hasher);
            repo.head_branch_rev.hash(&mut hasher);
            repo.detached_head_commit.hash(&mut hasher);
            HistoryBranchesKey::of(repo).hash(&mut hasher);
            if show_history_tags {
                repo.tags_rev.hash(&mut hasher);
            }
            repo.stashes_rev.hash(&mut hasher);
            repo.history_state.selected_commit_rev.hash(&mut hasher);
            // A pending reveal waits for the store to resolve or drop it.
            repo.history_state.reveal_ack.hash(&mut hasher);
            repo.history_state.reveal_target.hash(&mut hasher);
            repo.history_state.indexed.rev.hash(&mut hasher);
            repo.navigation.comparison_mark.hash(&mut hasher);
            // The browsed commit's mark. Not `file_browser_rev`: that moves on
            // every sidebar search keystroke.
            repo.file_browser.source.hash(&mut hasher);
            // The linked-worktree rows live in this table: their badge counts come
            // from the dirty scan and the selected row from the worktree selection,
            // so both revs have to move the fingerprint or the rows never repaint.
            // Clean worktrees' chips come from the worktree list.
            repo.worktrees_rev.hash(&mut hasher);
            repo.worktree_dirty_rev.hash(&mut hasher);
            repo.history_state.worktree_selection_rev.hash(&mut hasher);
            repo.worktree_status_cache_rev().hash(&mut hasher);
            repo.staged_status_cache_rev().hash(&mut hasher);
        }

        hasher.finish()
    }

    fn observe_model(&mut self, model: Entity<AppUiModel>, cx: &mut gpui::Context<Self>) {
        let next = Arc::clone(&model.read(cx).state);
        let next_repo = self.active_repo_index.get(&next);
        let next_fingerprint =
            Self::fingerprint_with_repo(&next, next_repo, self.history_show_tags);
        let changed = next_fingerprint != self.notify_fingerprint;
        let switched_repo = self.state.active_repo != next.active_repo;
        let previous_repo = self.active_repo();
        // Badges, find results, dropped selections and the index build's
        // status line repaint without invalidating refs menus.
        let signatures_changed = previous_repo.map(|repo| repo.history_state.commit_signatures_rev)
            != next_repo.map(|repo| repo.history_state.commit_signatures_rev);
        let comparison_mark_changed = previous_repo.map(|repo| &repo.navigation.comparison_mark)
            != next_repo.map(|repo| &repo.navigation.comparison_mark);
        let worktrees_changed = previous_repo.map(|repo| repo.worktrees_rev)
            != next_repo.map(|repo| repo.worktrees_rev);
        let index_status_changed = previous_repo.map(|repo| repo.history_state.indexed.status_rev)
            != next_repo.map(|repo| repo.history_state.indexed.status_rev);
        let find_changed = self.history_find_is_open()
            && previous_repo.map(|repo| repo.history_state.find.rev)
                != next_repo.map(|repo| repo.history_state.find.rev);
        let selection_ack = next_repo.and_then(|repo| repo.history_state.selection_ack);
        let selection_ack_changed =
            previous_repo.and_then(|repo| repo.history_state.selection_ack) != selection_ack;
        if changed && self.opening_tip_pending() {
            self.pending_history_reveal = None;
            self.opening_tab = Some(OpeningTab::Worktree);
        }
        if switched_repo {
            if self
                .pending_history_reveal
                .as_ref()
                .is_some_and(|reveal| Some(reveal.repo_id) != next.active_repo)
            {
                self.retire_history_reveal();
            }
            self.opening_tab = next_repo
                .filter(|repo| {
                    self.state.active_repo.is_some()
                        && self
                            .state
                            .repos
                            .iter()
                            .all(|previous| previous.id != repo.id)
                })
                .map(|_| OpeningTab::New);
            self.history_find_repo_changed();
            self.pending_history_selections.clear();
            self.pending_commit_step = None;
        } else if selection_ack_changed
            && let Some(ix) = self
                .pending_history_selections
                .iter()
                .position(|pending| Some(pending.request_id) == selection_ack)
        {
            // Snapshots can coalesce replies. Retire through the acknowledged
            // request, even when its outcome repeated a row or was a no-op.
            self.pending_history_selections.drain(..=ix);
        }
        self.state = next;
        if self.pending_commit_step.is_some() {
            // An unchanged refresh can release the page reader without changing
            // the History fingerprint or causing the pane to render.
            self.finish_pending_commit_step(cx);
        }
        self.guess_unpublished_lane(cx);
        self.prune_retained_indexed_history();
        if selected_remote_branch_is_missing(&self.state, self.selected_branch.as_ref()) {
            self.selected_branch = None;
        }

        if switched_repo {
            // These memos describe the selection in the tab we just left.
            // Their keys also include repository identity, but dropping
            // them here makes the transition atomic even when sibling
            // workspaces expose an identical commit page.
            self.history_selected_list_index_cache = None;
            self.history_selected_lane_color_cache = None;
        }

        // When the historical browse point changes, scroll the history to that
        // commit (its row is highlighted purple by the canvas).
        let browse_commit = self
            .active_repo()
            .and_then(|repo| repo.browsing_commit().cloned());
        if browse_commit != self.last_browse_commit {
            self.last_browse_commit = browse_commit.clone();
            // A browse point that follows the selection is already the
            // visible row; revealing it would only scroll, page, or widen
            // the scope on every arrow key.
            let is_selected_row = self
                .active_repo()
                .is_some_and(|repo| repo.history_state.selected_commit == browse_commit);
            if !is_selected_row
                && let (Some(repo_id), Some(commit_id)) = (self.active_repo_id(), browse_commit)
            {
                self.request_reveal_commit(repo_id, commit_id, Some(LogScope::AllBranches), cx);
            }
        }

        let hovered_badge_changed = match self.row_hover {
            Some((_, HistoryRowHoverArea::Signature)) => signatures_changed,
            Some((_, HistoryRowHoverArea::ComparisonMark)) => comparison_mark_changed,
            Some((_, HistoryRowHoverArea::Author | HistoryRowHoverArea::Worktree)) => {
                worktrees_changed
            }
            Some((_, HistoryRowHoverArea::Date)) | None => false,
        };
        if hovered_badge_changed {
            // A badge can be removed or replaced under a resting pointer.
            // Its old text must not survive in the tooltip.
            self.update_history_row_hover(None, None, cx);
        }
        if changed {
            self.notify_fingerprint = next_fingerprint;
            self.dismiss_history_refs_hover(cx);
            cx.notify();
        } else if signatures_changed
            || find_changed
            || selection_ack_changed
            || index_status_changed
        {
            cx.notify();
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(in super::super) fn new(
        store: Arc<AppStore>,
        ui_model: Entity<AppUiModel>,
        ui_scale_percent: u32,
        date_time_format: DateTimeFormat,
        timezone: Timezone,
        show_timezone: bool,
        history_relative_dates: bool,
        history_highlight_commit_chain: bool,
        history_show_graph: bool,
        history_show_graph_gradient: bool,
        history_show_author: bool,
        history_show_date: bool,
        history_show_sha: bool,
        history_show_tags: bool,
        history_auto_fetch_tags_on_repo_activation: bool,
        root_view: WeakEntity<GitCometView>,
        diff_renderer: WeakEntity<DiffRenderer>,
        tooltip_host: WeakEntity<TooltipHost>,
        last_window_size: Size<Pixels>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let state = Arc::clone(&ui_model.read(cx).state);
        let history_branch_names = ui_model.read(cx).preferences.history.branch_names;
        let initial_fingerprint = Self::fingerprint_with_repo(
            &state,
            ui_model.read(cx).active_repo_index.get(&state),
            history_show_tags,
        );
        let subscription = cx.observe(&ui_model, Self::observe_model);

        let history_panel_focus_handle = crate::kit::focus_order::field(cx);
        let default_design_widths = default_history_column_design_widths();
        let scale = ui_scale::UiScale::from_percent(ui_scale_percent);
        let default_widths = scaled_history_column_widths(default_design_widths, scale);

        let history_annotations = super::super::extension_host::registry(cx)
            .filter(|registry| !registry.history_annotators().is_empty())
            .map(|registry| annotations::HistoryAnnotations::new(registry.history_annotators()));
        Self {
            #[cfg(any(test, feature = "benchmarks"))]
            render_count: 0,
            history_annotations,
            store: store.into(),
            state,
            active_repo_index: ui_model.read(cx).active_repo_index.clone(),
            ui_scale_percent,
            appearance_metrics: crate::appearance::current(cx),
            date_time_format,
            timezone,
            show_timezone,
            history_relative_dates,
            history_highlight_commit_chain,
            _ui_model_subscription: subscription,
            selected_lanes: ui_model.read(cx).selected_lanes.clone(),
            root_view,
            diff_renderer,
            tooltip_host,
            row_hover: None,
            row_hover_scroll_position: 0.0,
            row_hover_tooltip: None,
            notify_fingerprint: initial_fingerprint,
            active_context_menu_invoker: None,
            last_window_size,
            history_content_width: history_columns_available_width(last_window_size.width),
            shares_canvas: false,
            history_cache_seq: 0,
            history_cache_inflight: None,
            history_col_branch_design: default_design_widths.branch,
            history_col_graph_design: default_design_widths.graph,
            history_col_author_design: default_design_widths.author,
            history_col_date_design: default_design_widths.date,
            history_col_sha_design: default_design_widths.sha,
            history_col_branch: default_widths.branch,
            history_col_graph: default_widths.graph,
            history_col_author: default_widths.author,
            history_col_date: default_widths.date,
            history_col_sha: default_widths.sha,
            history_branch_names,
            history_show_graph,
            history_show_graph_gradient,
            history_show_author,
            history_show_date,
            history_show_sha,
            history_show_tags,
            history_auto_fetch_tags_on_repo_activation,
            history_col_resize: None,
            history_cache: None,
            pending_history_cache: None,
            history_selected_list_index_cache: None,
            selected_branch: None,
            pending_history_reveal: None,
            opening_tab: None,
            pending_commit_step: None,
            last_page_request: Default::default(),
            last_browse_commit: None,
            worktree_summary_cache: WorktreeSummaryCache::default(),
            history_list_plan_cache: None,
            presented_history: None,
            scroll_interaction: Default::default(),
            indexed: Default::default(),
            retained_indexed_tabs: Default::default(),
            loading: Default::default(),
            history_selected_lane_color_cache: None,
            history_stash_ids_cache: None,
            graph_refs: graph_refs::GraphRefsCache::new(
                ui_model.read(cx).branch_lane_colors.clone(),
            ),
            history_worktree_chips_cache: None,
            history_scroll: UniformListScrollHandle::default(),
            history_panel_focus_handle,
            relative_time_tick: None,
            signature_viewport: None,
            signature_debounce: None,
            find: None,
            pending_history_selections: Default::default(),
        }
    }

    /// Keeps a minute-interval re-render task alive while relative history
    /// dates are enabled; drops it (cancelling the task) otherwise.
    pub(in super::super) fn ensure_relative_time_tick(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.history_relative_dates {
            self.relative_time_tick = None;
            return;
        }
        if self.relative_time_tick.is_some() {
            return;
        }
        // The test scheduler would treat a sleeping loop as forever-pending work.
        if !crate::ui_runtime::current().uses_live_store_poller() {
            return;
        }
        self.relative_time_tick = Some(cx.spawn(
            async move |view: WeakEntity<HistoryView>, cx: &mut gpui::AsyncApp| {
                loop {
                    smol::Timer::after(std::time::Duration::from_secs(60)).await;
                    if view.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            },
        ));
    }

    pub(in super::super) fn active_repo_id(&self) -> Option<RepoId> {
        self.state.active_repo
    }

    pub(in super::super) fn active_repo(&self) -> Option<&RepoState> {
        self.active_repo_index.get(&self.state)
    }

    /// Visible commit ids in log order for shift-click range selection.
    /// Hidden rows (stash helper commits) are excluded, matching what the
    /// user sees.
    pub(in super::super) fn visible_commit_ids_for_repo(
        &self,
        repo_id: RepoId,
    ) -> Option<Vec<CommitId>> {
        self.state.repos.iter().find(|r| r.id == repo_id)?;
        let cache = self
            .history_cache
            .as_ref()
            .filter(|cache| cache.base.request.repo_id == repo_id)?;
        Some(
            cache
                .base
                .visible_indices
                .iter()
                .filter_map(|ix| cache.page.commits.get(ix).map(|c| c.id.clone()))
                .collect(),
        )
    }

    pub(in crate::view) fn show_commit_message_hover(
        &mut self,
        next: crate::view::commit_message_hover::CommitMessageHoverState,
        pointer: Point<Pixels>,
        cx: &mut gpui::Context<Self>,
    ) {
        let _ = self.root_view.update(cx, |root, cx| {
            root.show_commit_message_hover(next, pointer, cx)
        });
    }

    pub(in crate::view) fn show_history_refs_hover(
        &mut self,
        repo_id: RepoId,
        commit_id: CommitId,
        source_bounds: Bounds<Pixels>,
        items: Arc<[HistoryRefListItem]>,
        pointer: Point<Pixels>,
        cx: &mut gpui::Context<Self>,
    ) {
        let _ = self.root_view.update(cx, |root, cx| {
            root.show_history_refs_hover(repo_id, commit_id, source_bounds, items, pointer, cx);
        });
    }

    pub(in crate::view) fn display_log_page_for_repo(repo: &RepoState) -> Option<Arc<LogPage>> {
        match &repo.history_state.log {
            Loadable::Ready(page) => Some(Arc::clone(page)),
            Loadable::Loading => repo
                .history_state
                .retained_log_while_loading
                .as_ref()
                .map(Arc::clone),
            Loadable::NotLoaded | Loadable::Error(_) => None,
        }
    }

    fn live_log_page_has_more_for_repo(repo: &RepoState) -> Option<bool> {
        match &repo.history_state.log {
            Loadable::Ready(page) => Some(page.next_cursor.is_some()),
            Loadable::Loading | Loadable::NotLoaded | Loadable::Error(_) => None,
        }
    }

    fn history_base_cache_request_for_repo(
        &self,
        repo: &RepoState,
        page: &LogPage,
    ) -> HistoryBaseCacheRequest {
        // The cache owns the Arc, so the source's address cannot be reused
        // while this key is live. A mutation must copy a shared page first.
        self.graph_refs.get(repo).base_request(
            repo,
            std::ptr::from_ref(page) as usize,
            !repo.history_state.history_scope.is_current_branch_mode(),
        )
    }

    pub(in crate::view) fn ui_scale(&self) -> ui_scale::UiScale {
        history_scale(self.ui_scale_percent).with_appearance(self.appearance_metrics)
    }

    fn sync_history_column_widths_from_design(&mut self) {
        let scale = self.ui_scale();
        self.history_col_branch = scale.px(self.history_col_branch_design);
        self.history_col_graph = scale
            .px(self.history_col_graph_design)
            .max(crate::view::rows::history_node::graph_min_width(scale));
        self.history_col_author = scale.px(self.history_col_author_design);
        self.history_col_date = scale.px(self.history_col_date_design);
        self.history_col_sha = scale.px(self.history_col_sha_design);
    }

    fn sync_history_column_design_widths_from_pixels(&mut self) {
        let scale = self.ui_scale();
        self.history_col_branch_design = scale.design_units_from_pixels(self.history_col_branch);
        self.history_col_graph_design = scale.design_units_from_pixels(self.history_col_graph);
        self.history_col_author_design = scale.design_units_from_pixels(self.history_col_author);
        self.history_col_date_design = scale.design_units_from_pixels(self.history_col_date);
        self.history_col_sha_design = scale.design_units_from_pixels(self.history_col_sha);
    }

    fn history_decoration_cache_request_for_repo(
        &self,
        repo: &RepoState,
        page: &LogPage,
    ) -> HistoryDecorationCacheRequest {
        HistoryDecorationCacheRequest {
            branch_colors: self.graph_refs.get(repo).colors.clone(),
            base_request: self.history_base_cache_request_for_repo(repo, page),
            head_branch_rev: repo.head_branch_rev,
            detached_head_commit: lane_colors::detached_head(repo).cloned(),
            branches: HistoryBranchesKey::of(repo),
            tags_rev: if self.history_show_tags {
                repo.tags_rev
            } else {
                0
            },
        }
    }

    pub(in crate::view) fn request_reveal_commit(
        &mut self,
        repo_id: RepoId,
        commit_id: CommitId,
        fallback_scope: Option<LogScope>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.request_reveal_commit_inner(
            repo_id,
            commit_id,
            fallback_scope,
            None,
            HistoryRevealTarget::Commit,
            None,
            cx,
        );
    }

    /// Reveal the tip of `branch`. One the user hid is not looked for outside
    /// the shown log: no mode shows it.
    pub(in crate::view) fn request_reveal_branch(
        &mut self,
        repo_id: RepoId,
        commit_id: CommitId,
        branch: &BranchMenuTarget,
        fallback_scope: Option<LogScope>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.request_reveal_commit_inner(
            repo_id,
            commit_id,
            fallback_scope,
            self.branch_hidden_by(repo_id, branch),
            HistoryRevealTarget::Commit,
            None,
            cx,
        );
    }

    fn branch_hidden_by(&self, repo_id: RepoId, branch: &BranchMenuTarget) -> Option<SharedString> {
        let repo = self.state.repos.iter().find(|repo| repo.id == repo_id)?;
        let (remote, name) = branch.parts();
        let hidden_by = repo.branch_hidden_by(remote, name)?;
        Some(SharedString::new(hidden_by.label()))
    }

    /// Reveal tag `name`'s commit in any shown branch's history, and say so when
    /// none reaches it.
    pub(in crate::view) fn request_reveal_tag(
        &mut self,
        repo_id: RepoId,
        commit_id: CommitId,
        name: SharedString,
        cx: &mut gpui::Context<Self>,
    ) {
        self.request_reveal_commit_inner(
            repo_id,
            commit_id,
            Some(LogScope::AllBranches),
            None,
            HistoryRevealTarget::Tag(name),
            None,
            cx,
        );
    }

    /// Show the commit `reference` names and look for its row. The store
    /// resolves the reference and selects the commit; History widens its
    /// scope, or reports that no row exists, only for that commit. A tag
    /// already names its commit by id.
    pub(in crate::view) fn reveal_referenced_commit(
        &mut self,
        repo_id: RepoId,
        reference: CommitId,
        fallback_scope: Option<LogScope>,
        named: Option<RevealedRef>,
        cx: &mut gpui::Context<Self>,
    ) {
        // Shared by every window: the store reads a later id as a newer reveal.
        static NEXT_REQUEST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let request = NEXT_REQUEST.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.store.dispatch(Msg::RevealCommit {
            repo_id,
            reference: reference.clone(),
            request,
        });
        let hidden_by = match named {
            Some(RevealedRef::Tag(name)) => {
                return self.request_reveal_tag(repo_id, reference, name, cx);
            }
            Some(RevealedRef::Branch(branch)) => self.branch_hidden_by(repo_id, &branch),
            None => None,
        };
        self.request_reveal_commit_inner(
            repo_id,
            reference,
            fallback_scope,
            hidden_by,
            HistoryRevealTarget::Commit,
            Some(request),
            cx,
        );
    }

    /// Focus whatever best represents a worktree in the log.
    ///
    /// The rule is the same for every worktree row in the sidebar, including the
    /// one this tab is checked out on: land on its uncommitted-changes row when
    /// it has changes, and on the commit its HEAD points at when it does not.
    /// Only the *current* worktree's changes live in the pinned row at the top;
    /// every other worktree's live in a row of their own.
    pub(in crate::view) fn reveal_worktree(
        &mut self,
        repo_id: RepoId,
        path: PathBuf,
        is_current: bool,
        head: Option<CommitId>,
        cx: &mut gpui::Context<Self>,
    ) {
        let current_has_changes = self.ensure_history_worktree_summary_cache().0;
        // `None` while the scan has not answered -- see `worktree_reveal_target`.
        let worktree_is_dirty = self
            .active_repo()
            .and_then(|repo| match &repo.worktree_dirty {
                Loadable::Ready(dirty) => Some(dirty.iter().any(|summary| summary.path == path)),
                _ => None,
            });

        match worktree_reveal_target(is_current, current_has_changes, worktree_is_dirty, head) {
            WorktreeRevealTarget::WorkingTreeSummaryRow => {
                self.select_working_tree_summary_row(repo_id, cx)
            }
            WorktreeRevealTarget::WorktreeRow {
                head,
                fallback_scope,
            } => self.request_reveal_worktree(repo_id, head, fallback_scope, path, cx),
            WorktreeRevealTarget::Commit {
                head,
                fallback_scope,
            } => match self.worktree_branch(repo_id, &path) {
                Some(branch) => {
                    self.request_reveal_branch(repo_id, head, &branch, fallback_scope, cx)
                }
                None => self.request_reveal_commit(repo_id, head, fallback_scope, cx),
            },
            WorktreeRevealTarget::Nothing => {}
        }
    }

    fn worktree_branch(&self, repo_id: RepoId, path: &std::path::Path) -> Option<BranchMenuTarget> {
        WorktreeHead::at(&self.state, repo_id, path)?
            .branch()
            .map(|name| BranchMenuTarget::local(name.clone()))
    }

    /// Select the pinned uncommitted-changes row at the top of the log.
    pub(in crate::view) fn select_working_tree_summary_row(
        &mut self,
        repo_id: RepoId,
        cx: &mut gpui::Context<Self>,
    ) {
        self.cancel_history_find_navigation();
        let request_id = self.note_history_selection(repo_id, HistoryPrimarySelection::WorkingTree);
        let shown_beside_diff = self
            .diff_renderer
            .upgrade()
            .is_some_and(|diff| diff.read(cx).effective_placement() != DiffPlacement::FullScreen);
        self.store.dispatch(Msg::ClearCommitSelection {
            request_id: Some(request_id),
            repo_id,
            close_diff: !shown_beside_diff,
        });
        self.dismiss_history_refs_hover(cx);
        self.scroll_to_history_row(0, RowScroll::Center);
        cx.notify();
    }

    /// Reveal the row for a linked worktree's uncommitted changes, locating it by
    /// the commit that worktree has checked out.
    pub(in crate::view) fn request_reveal_worktree(
        &mut self,
        repo_id: RepoId,
        commit_id: CommitId,
        fallback_scope: Option<LogScope>,
        worktree_path: PathBuf,
        cx: &mut gpui::Context<Self>,
    ) {
        self.store.dispatch(Msg::SelectWorktreeUncommitted {
            request_id: None,
            repo_id,
            path: worktree_path.clone(),
        });
        let hidden_by = self
            .worktree_branch(repo_id, &worktree_path)
            .and_then(|branch| self.branch_hidden_by(repo_id, &branch));
        self.request_reveal_commit_inner(
            repo_id,
            commit_id,
            fallback_scope,
            hidden_by,
            HistoryRevealTarget::LinkedWorktree(worktree_path),
            None,
            cx,
        );
    }

    fn request_reveal_commit_inner(
        &mut self,
        repo_id: RepoId,
        commit_id: CommitId,
        fallback_scope: Option<LogScope>,
        hidden_by: Option<SharedString>,
        target: HistoryRevealTarget,
        store_request: Option<u64>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.cancel_history_find_navigation();
        self.opening_tab = None;
        let next = PendingHistoryReveal {
            repo_id,
            commit_id,
            fallback_scope: fallback_scope.filter(|_| hidden_by.is_none()),
            hidden_by,
            target,
            store_request,
        };
        if self.pending_history_reveal.as_ref() != Some(&next) {
            self.pending_history_reveal = Some(next);
        }
        self.drive_pending_history_reveal(cx);
        cx.notify();
    }

    pub(in crate::view) fn set_selected_branch(
        &mut self,
        repo_id: RepoId,
        target: BranchMenuTarget,
        cx: &mut gpui::Context<Self>,
    ) {
        let next = Some(SelectedBranch { repo_id, target });
        if self.selected_branch.as_ref() == next.as_ref() {
            return;
        }
        self.selected_branch = next;
        cx.notify();
    }

    pub(in super::super) fn selected_branch_for_history_row(
        &self,
        repo_id: RepoId,
        selected: bool,
    ) -> Option<SelectedHistoryBranch> {
        selected_branch_for_history_row(self.selected_branch.as_ref(), repo_id, selected)
    }

    pub(in super::super) fn history_visible_columns(&self) -> (bool, bool, bool, bool) {
        let available = self.history_content_width;
        let layout = HistoryColumnDragLayout {
            show_graph: self.history_show_graph,
            show_author: self.history_show_author,
            show_date: self.history_show_date,
            show_sha: self.history_show_sha,
            branch_w: self.history_ref_column_width(),
            graph_w: self.history_graph_width(),
            author_w: self.history_col_author,
            date_w: self.history_col_date,
            sha_w: self.history_col_sha,
        };
        let (show_author, show_date, show_sha) =
            history_visible_columns_for_layout_with_resize_state(
                available,
                layout,
                self.history_col_resize.as_ref(),
                self.ui_scale_percent,
            );
        (self.history_show_graph, show_author, show_date, show_sha)
    }

    pub(in super::super) fn reset_history_column_widths(&mut self) {
        let widths = history_reset_widths_for_available_width(
            self.history_content_width,
            self.history_branch_names,
            self.history_show_graph,
            (
                self.history_show_author,
                self.history_show_date,
                self.history_show_sha,
            ),
            self.ui_scale(),
        );
        self.history_col_branch = widths.branch;
        self.history_col_graph = widths.graph;
        self.history_col_author = widths.author;
        self.history_col_date = widths.date;
        self.history_col_sha = widths.sha;
        self.sync_history_column_design_widths_from_pixels();
        self.history_col_resize = None;
    }

    pub(in super::super) fn history_column_width_mut(
        &mut self,
        handle: HistoryColResizeHandle,
    ) -> &mut Pixels {
        match handle {
            HistoryColResizeHandle::Branch => &mut self.history_col_branch,
            HistoryColResizeHandle::Graph => &mut self.history_col_graph,
            HistoryColResizeHandle::Author => &mut self.history_col_author,
            HistoryColResizeHandle::Date => &mut self.history_col_date,
            HistoryColResizeHandle::Sha => &mut self.history_col_sha,
        }
    }

    pub(in super::super) fn set_appearance_metrics(
        &mut self,
        metrics: crate::appearance::Appearance,
        cx: &mut gpui::Context<Self>,
    ) {
        self.appearance_metrics = metrics;
        self.history_col_resize = None;
        self.sync_history_column_widths_from_design();
        cx.notify();
    }

    pub(in super::super) fn set_active_context_menu_invoker(
        &mut self,
        next: Option<SharedString>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.active_context_menu_invoker == next {
            return;
        }
        self.active_context_menu_invoker = next;
        cx.notify();
    }

    pub(in super::super) fn apply_ui_scale_percent(
        &mut self,
        previous_percent: u32,
        next_percent: u32,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.ui_scale_percent == next_percent {
            return;
        }

        debug_assert_eq!(self.ui_scale_percent, previous_percent);
        self.sync_history_column_design_widths_from_pixels();
        self.ui_scale_percent = next_percent;
        self.history_col_resize = None;
        self.sync_history_column_widths_from_design();
        cx.notify();
    }

    pub(in super::super) fn set_date_time_format(
        &mut self,
        next: DateTimeFormat,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.date_time_format == next {
            return;
        }
        self.date_time_format = next;
        cx.notify();
    }

    pub(in super::super) fn set_history_highlight_commit_chain(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.history_highlight_commit_chain == enabled {
            return;
        }
        self.history_highlight_commit_chain = enabled;
        cx.notify();
    }

    pub(in super::super) fn set_history_show_graph_gradient(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.history_show_graph_gradient == enabled {
            return;
        }
        self.history_show_graph_gradient = enabled;
        cx.notify();
    }

    pub(in super::super) fn set_history_relative_dates(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.history_relative_dates == enabled {
            return;
        }
        self.history_relative_dates = enabled;
        self.ensure_relative_time_tick(cx);
        cx.notify();
    }

    pub(in super::super) fn set_timezone(&mut self, next: Timezone, cx: &mut gpui::Context<Self>) {
        if self.timezone == next {
            return;
        }
        self.timezone = next;
        cx.notify();
    }

    pub(in super::super) fn set_show_timezone(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.show_timezone == enabled {
            return;
        }
        self.show_timezone = enabled;
        cx.notify();
    }

    pub(in super::super) fn history_graph_width(&self) -> Pixels {
        if !self.shares_canvas {
            return self.history_col_graph;
        }
        let cap =
            (self.history_content_width * 0.4).max(self.ui_scale().px(HISTORY_COL_GRAPH_MIN_PX));
        self.history_col_graph.min(cap)
    }

    pub(in super::super) fn displayed_branch_names(&self) -> HistoryBranchNamesMode {
        if !self.shares_canvas {
            return self.history_branch_names;
        }
        if let Some(resize) = self.history_col_resize {
            return if resize.separate_branches {
                HistoryBranchNamesMode::SeparateColumn
            } else {
                HistoryBranchNamesMode::Inline
            };
        }
        let graph = if self.history_show_graph {
            self.history_graph_width()
        } else {
            px(0.)
        };
        let message = self.history_content_width - graph - self.history_col_branch;
        if message < self.ui_scale().px(HISTORY_COL_MESSAGE_MIN_PX) / 2. {
            HistoryBranchNamesMode::Inline
        } else {
            self.history_branch_names
        }
    }

    pub(in super::super) fn history_ref_column_width(&self) -> Pixels {
        match self.displayed_branch_names() {
            HistoryBranchNamesMode::SeparateColumn => self.history_col_branch,
            HistoryBranchNamesMode::Inline => px(0.0),
        }
    }

    pub(in super::super) fn set_history_branch_names(
        &mut self,
        next: HistoryBranchNamesMode,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.history_branch_names == next {
            return;
        }
        self.history_branch_names = next;
        self.history_col_resize = None;
        self.update_history_row_hover(None, None, cx);
        cx.notify();
    }

    pub(in super::super) fn set_history_column_preferences(
        &mut self,
        show_graph: bool,
        show_author: bool,
        show_date: bool,
        show_sha: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.history_show_graph == show_graph
            && self.history_show_author == show_author
            && self.history_show_date == show_date
            && self.history_show_sha == show_sha
        {
            return;
        }

        self.history_show_graph = show_graph;
        self.history_show_author = show_author;
        self.history_show_date = show_date;
        self.history_show_sha = show_sha;
        self.history_col_resize = None;
        self.update_history_row_hover(None, None, cx);
        cx.notify();
    }

    pub(in super::super) fn set_history_tag_preferences(
        &mut self,
        show_tags: bool,
        auto_fetch_tags_on_repo_activation: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.history_show_tags == show_tags
            && self.history_auto_fetch_tags_on_repo_activation == auto_fetch_tags_on_repo_activation
        {
            return;
        }

        let show_tags_changed = self.history_show_tags != show_tags;
        self.history_show_tags = show_tags;
        self.history_auto_fetch_tags_on_repo_activation = auto_fetch_tags_on_repo_activation;
        if show_tags_changed {
            self.notify_fingerprint =
                Self::fingerprint_with_repo(&self.state, self.active_repo(), show_tags);
            self.history_cache_inflight = None;
        }
        cx.notify();
    }

    pub(in super::super) fn set_last_window_size(&mut self, size: Size<Pixels>) {
        self.last_window_size = size;
    }

    pub(in super::super) fn set_history_content_width(
        &mut self,
        width: Pixels,
        shares_canvas: bool,
    ) {
        self.shares_canvas = shares_canvas;
        self.history_content_width = history_columns_available_width(width);
    }

    pub(in super::super) fn open_popover_at(
        &mut self,
        kind: impl Into<PopoverRequest>,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.root_view.defer_window_request(
            RootRequest::OpenPopoverAt(kind.into(), anchor),
            window,
            cx,
        );
    }

    /// Opens an extension's `items` as a menu at `anchor`, the control
    /// `invoker` names showing its menu open, as the host's own menus do.
    pub(in crate::view) fn open_hosted_menu_at(
        &mut self,
        items: Vec<gitcomet_extension_api::HostedMenuItem>,
        invoker: SharedString,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        crate::view::gitcomet_view_requests::open_hosted_menu_deferred(
            self.root_view.clone(),
            items,
            invoker,
            anchor,
            window,
            cx,
        );
    }

    pub(in super::super) fn open_popover_for_bounds(
        &mut self,
        kind: impl Into<PopoverRequest>,
        anchor_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.root_view.defer_window_request(
            RootRequest::OpenPopoverForBounds(kind.into(), anchor_bounds),
            window,
            cx,
        );
    }

    /// Say why a reveal found no row: the user hid its branch, or it aimed at
    /// a tag that no shown branch reaches.
    fn note_not_in_log(&self, pending: &PendingHistoryReveal, cx: &mut gpui::Context<Self>) {
        let note = match (&pending.hidden_by, &pending.target) {
            (Some(hidden_by), _) => format!(
                "{} To show it, right-click it and choose {SHOW_IN_HISTORY}.",
                hidden_from_history_note(hidden_by)
            ),
            (None, HistoryRevealTarget::Tag(tag)) => format!(
                "Tag {tag} is on no branch shown in the history graph. \
                 Focus the tag to see its history."
            ),
            (None, _) => return,
        };
        // Deferred: this runs while the root may be updating this pane.
        let root = self.root_view.clone();
        cx.defer(move |cx| {
            let _ = root.request(
                RootRequest::Toast(components::ToastKind::Warning, note),
                None,
                cx,
            );
        });
    }

    /// Once the store has resolved a reveal's reference, look for that commit.
    fn aim_reveal_at_resolved_commit(&mut self) {
        let Some(pending) = &self.pending_history_reveal else {
            return;
        };
        let Some(request) = pending.store_request else {
            return;
        };
        let resolved = self
            .active_repo()
            .filter(|repo| repo.id == pending.repo_id)
            .and_then(|repo| match repo.history_state.reveal_progress(request) {
                RevealProgress::Resolved(commit_id) if *commit_id != pending.commit_id => {
                    Some(commit_id.clone())
                }
                _ => None,
            });
        if let (Some(commit_id), Some(pending)) = (resolved, &mut self.pending_history_reveal) {
            pending.commit_id = commit_id;
        }
    }

    /// Whether a reveal the store resolves holds back for now. History widens
    /// its scope or reports a missing row only for the commit the reference
    /// names, and a reveal the store has dropped ends here.
    fn reveal_waits_for_store(&mut self, pending: &PendingHistoryReveal) -> bool {
        let Some(request) = pending.store_request else {
            return false;
        };
        let Some(progress) = self
            .active_repo()
            .filter(|repo| repo.id == pending.repo_id)
            .map(|repo| repo.history_state.reveal_progress(request))
        else {
            return false;
        };
        match progress {
            RevealProgress::Unseen | RevealProgress::Resolving => true,
            RevealProgress::Resolved(_) => false,
            RevealProgress::Ended => {
                self.pending_history_reveal = None;
                true
            }
        }
    }

    pub(in crate::view) fn drive_pending_history_reveal(&mut self, cx: &mut gpui::Context<Self>) {
        self.aim_reveal_at_resolved_commit();
        if self.reveal_indexed(cx) {
            return;
        }
        let Some(pending) = self.pending_history_reveal.clone() else {
            return;
        };

        let plan = self.ensure_history_list_plan();
        let (
            active_repo_id,
            current_scope,
            log_rev,
            stashes_rev,
            page,
            cache_request_matches,
            decision,
        ) = {
            let active_repo_id = self.active_repo_id();
            let Some(repo) = self.active_repo() else {
                let decision = decide_pending_history_reveal(
                    &pending,
                    active_repo_id,
                    None,
                    None,
                    0,
                    0,
                    false,
                    None,
                    None,
                    false,
                    None,
                    &plan,
                    self.history_selected_list_index_cache.as_ref(),
                    false,
                );
                return self.finish_pending_history_reveal(decision, pending, None, &plan, cx);
            };

            let current_scope = repo.history_state.history_scope;
            let log_rev = repo.history_state.log_rev;
            let stashes_rev = repo.stashes_rev;
            let log_loading_more = repo.history_state.log_loading_more;
            let display_page = Self::display_log_page_for_repo(repo);
            let live_page_has_more = Self::live_log_page_has_more_for_repo(repo);
            let cache_request_matches = display_page.as_ref().is_some_and(|page| {
                let request = self.history_base_cache_request_for_repo(repo, page.as_ref());
                self.history_cache
                    .as_ref()
                    .is_some_and(|cache| cache.base.request == request)
            });
            let visible_indices = if cache_request_matches {
                self.history_cache
                    .as_ref()
                    .map(|cache| &cache.base.visible_indices)
            } else {
                None
            };
            let decision = decide_pending_history_reveal(
                &pending,
                active_repo_id,
                Some(current_scope),
                repo.history_state.selected_commit.as_ref(),
                log_rev,
                stashes_rev,
                log_loading_more,
                display_page.as_deref(),
                live_page_has_more,
                cache_request_matches,
                visible_indices,
                &plan,
                self.history_selected_list_index_cache.as_ref(),
                !repo.history_state.history_focus.is_empty(),
            );

            (
                active_repo_id,
                current_scope,
                log_rev,
                stashes_rev,
                display_page,
                cache_request_matches,
                decision,
            )
        };

        let cache_meta =
            (active_repo_id == Some(pending.repo_id) && page.is_some() && cache_request_matches)
                .then_some((log_rev, stashes_rev, current_scope));

        self.finish_pending_history_reveal(decision, pending, cache_meta, &plan, cx);
    }

    fn retry_missed_reveal(
        &self,
        pending: &PendingHistoryReveal,
        next_scope: Option<LogScope>,
    ) -> bool {
        let Some(repo) = self.active_repo().filter(|repo| repo.id == pending.repo_id) else {
            return false;
        };
        if pending.fallback_scope.is_some() && repo.history_state.history_author_filter.is_some() {
            if pending.is_known_log_tip(repo) {
                self.store.dispatch(HistoryFilterMsg::SetAuthorFilter {
                    repo_id: repo.id,
                    author: None,
                });
                return true;
            }
            if waiting_for_history_head(repo) {
                return true;
            }
        }
        if let Some(scope) = next_scope {
            self.store.dispatch(HistoryFilterMsg::SetScope {
                repo_id: repo.id,
                scope,
            });
            return true;
        }
        false
    }

    /// A reveal whose commit has no row: says why for a tag and for what the
    /// user hid, and hands a commit the store resolved back to it, which keeps
    /// the details open and ends the reveal without a `FinishCommitReveal`.
    fn report_missed_reveal(
        &mut self,
        pending: &PendingHistoryReveal,
        cx: &mut gpui::Context<Self>,
    ) {
        self.note_not_in_log(pending, cx);
        let explained = pending.hidden_by.is_some();
        if pending.target == HistoryRevealTarget::Commit
            && pending.store_request.is_some()
            && (explained || pending.fallback_scope == Some(LogScope::AllBranches))
        {
            self.pending_history_reveal = None;
            self.store.dispatch(Msg::CommitOutsideLog {
                repo_id: pending.repo_id,
                commit_id: pending.commit_id.clone(),
                explained,
            });
        }
    }

    fn finish_pending_history_reveal(
        &mut self,
        decision: PendingHistoryRevealDecision,
        pending: PendingHistoryReveal,
        cache_meta: Option<(u64, u64, LogScope)>,
        plan: &HistoryListPlan,
        cx: &mut gpui::Context<Self>,
    ) {
        if (decision.clear_focus || decision.set_scope.is_some() || decision.not_found)
            && self.reveal_waits_for_store(&pending)
        {
            return;
        }
        if decision.clear_focus {
            self.store.dispatch(HistoryFilterMsg::SetFocus {
                repo_id: pending.repo_id,
                focus: Default::default(),
            });
            return;
        }
        if (decision.not_found || decision.set_scope.is_some())
            && self.retry_missed_reveal(&pending, decision.set_scope)
        {
            return;
        }

        match (&pending.target, decision.select_commit) {
            // A reveal aimed at a worktree row selects the row, not the commit
            // that located it -- and only when the row is not already selected.
            // This runs on every render of the history panel and the reveal
            // stays pending for as long as pagination takes, so dispatching
            // unconditionally would ask for the same selection every frame.
            (HistoryRevealTarget::LinkedWorktree(path), _) => {
                let already_selected = self.active_repo().is_some_and(|repo| {
                    repo.history_state.worktree_selection.as_deref() == Some(path.as_path())
                });
                if !already_selected {
                    self.store.dispatch(Msg::SelectWorktreeUncommitted {
                        request_id: None,
                        repo_id: pending.repo_id,
                        path: path.clone(),
                    });
                }
            }
            (HistoryRevealTarget::OpeningTip, _) => {}
            (_, Some(commit_id)) => self.store.dispatch(Msg::SelectCommit {
                request_id: None,
                repo_id: pending.repo_id,
                commit_id,
            }),
            (_, None) => {}
        }

        // The worktree row sits one line above the commit that located it, so
        // scroll to the row itself once the plan knows where it landed.
        // Two indices, bound together: the commit's own row, and the row to scroll
        // to -- the worktree's, when the reveal was aimed at one, which sits one
        // line above it.
        let reveal_rows = decision.scroll_to_list_ix.map(|commit_list_ix| {
            let scroll_to = pending
                .worktree_path()
                .and_then(|path| worktree_row_list_ix(plan, self.active_repo(), path))
                .unwrap_or(commit_list_ix);
            (commit_list_ix, scroll_to)
        });

        if let Some((commit_list_ix, list_ix)) = reveal_rows {
            if let Some((log_rev, stashes_rev, history_scope)) = cache_meta {
                // The cache is keyed on the commit and read back as *its* row,
                // so it takes the commit's own index -- not the worktree row we
                // scrolled to, which sits one line above it.
                set_history_selected_list_index_cache(
                    &mut self.history_selected_list_index_cache,
                    pending.repo_id,
                    log_rev,
                    stashes_rev,
                    history_scope,
                    plan,
                    Some(pending.commit_id.clone()),
                    commit_list_ix,
                );
            }
            self.dismiss_history_refs_hover(cx);
            self.history_scroll
                .scroll_to_item_strict(list_ix, gpui::ScrollStrategy::Center);
        } else if decision.load_more
            && let Some((repo_id, page)) = self.next_history_page()
        {
            let page = Arc::clone(page);
            let reveal = pending.clone();
            let view = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = view.update(cx, |view, _| {
                    if view.pending_history_reveal.as_ref() == Some(&reveal) {
                        view.load_next_history_page(repo_id, &page);
                    }
                });
            });
        }

        if decision.clear_pending {
            if decision.not_found {
                self.report_missed_reveal(&pending, cx);
            }
            // The target no longer needs shielding from page reconciliation.
            self.retire_history_reveal();
            cx.notify();
        }
    }
}

// Render impl is in history_panel.rs

// --- History cache methods ---

use gitcomet_core::domain::{LogPage, LogScope, RemoteBranch, StashEntry};

impl HistoryView {
    fn guess_unpublished_lane(&self, cx: &mut gpui::Context<Self>) {
        use crate::view::lane_colors::LaneFocus;
        if !self.history_highlight_commit_chain {
            return;
        }
        let Some(repo) = self.active_repo() else {
            return;
        };
        if self.selected_lanes.read(cx).is_settled(repo.id) {
            return;
        }
        let refs = self.graph_refs.get(repo);
        let focus = history_lane_anchor(repo, &refs.colors, None)
            .and_then(|anchor| {
                anchor.worktree_color.or_else(|| {
                    refs.style
                        .tip_colors
                        .by_commit
                        .get(anchor.head.as_ref())
                        .copied()
                })
            })
            .map_or(LaneFocus::Unknown, LaneFocus::Lane);
        self.selected_lanes.update(cx, |colors, cx| {
            if colors.set(
                repo.id,
                lane_colors::LaneSelection {
                    focus,
                    ..Default::default()
                },
            ) {
                cx.notify();
            }
        });
    }

    fn displayed_cache(&self, repo_id: RepoId) -> Option<&HistoryCache> {
        let cache = if self.indexed.presentation.is_some() {
            self.indexed.window.as_ref().map(|window| &window.cache)
        } else {
            self.history_cache.as_ref()
        };
        cache.filter(|cache| cache.base.request.repo_id == repo_id)
    }

    fn worktree_lane_selection(
        cache: &HistoryCache,
        repo: &RepoState,
        lane: &crate::view::rows::history_graph_paint::SelectedLane,
    ) -> lane_colors::LaneSelection {
        use lane_colors::{LaneFocus, LaneSelection, LaneTone};
        let base = &cache.base;
        let tone_at = |head: &CommitId, color| {
            if color != lane.color_ix {
                return Some(LaneTone::Washed);
            }
            Some(if base.commit_lanes.on_lane(head, lane)? {
                LaneTone::Full
            } else {
                LaneTone::Washed
            })
        };
        let colors = &cache.decorations.request.branch_colors;
        let worktree = base
            .request
            .graph_style
            .tip_colors
            .worktree
            .and_then(|color| {
                if repo.shown_working_tree_selection() == Some(SelectedWorkingTree::Own) {
                    return Some(LaneTone::Full);
                }
                if repo.shows_uncommitted_changes_row() {
                    return Some(if lane.on_summary(color) {
                        LaneTone::Full
                    } else {
                        LaneTone::Washed
                    });
                }
                let request = &base.request;
                let head = request
                    .head_branch_target
                    .as_ref()
                    .or(request.detached_head_commit.as_ref())?;
                tone_at(head, color)
            });
        let mut washed_worktrees = Vec::new();
        if let Some(trees) = repo.worktrees.ready() {
            for tree in trees.iter() {
                if tree.path != repo.spec.workdir
                    && colors.listed_worktree(Some(tree), None) == Some(lane.color_ix)
                    && let Some(head) = &tree.head
                    && tone_at(head, lane.color_ix) == Some(LaneTone::Washed)
                {
                    washed_worktrees.push(tree.path.clone());
                }
            }
        }
        LaneSelection {
            focus: LaneFocus::Lane(lane.color_ix),
            worktree,
            washed_worktrees,
            ..Default::default()
        }
    }

    /// Tells the sidebar and top bar which lane the active log highlights.
    /// Called on every render, rows or not, so a log without rows still
    /// settles a guessed lane. Publish once after rendering. A pending log
    /// keeps the previous selection so badges stay steady during a tab switch.
    pub(in super::super) fn publish_lane_focus(&mut self, cx: &mut gpui::Context<Self>) {
        let HistoryLaneHighlight::Resolved(selected_lane) = self.history_lane_highlight() else {
            return;
        };
        let Some(repo) = self.active_repo() else {
            return;
        };
        let repo_id = repo.id;
        let selection = self
            .displayed_cache(repo_id)
            .map(|cache| {
                let mut selection = selected_lane
                    .as_ref()
                    .map(|selected| {
                        let mut selection =
                            Self::worktree_lane_selection(cache, repo, &selected.lane);
                        selection.branch = selected.branch.clone();
                        selection
                    })
                    .unwrap_or_default();
                selection.commits = cache.base.commit_lanes.select(
                    selected_lane.as_ref().map(|s| &s.lane),
                    &cache.decorations.request.branch_colors,
                );
                selection
            })
            .unwrap_or_default();
        if self.selected_lanes.read(cx).holds(repo_id, &selection) {
            return;
        }
        let colors = self.selected_lanes.clone();
        cx.defer(move |cx| {
            colors.update(cx, |colors, cx| {
                if colors.set(repo_id, selection) {
                    cx.notify();
                }
            });
        });
    }

    /// The anchor is the selected commit, or HEAD while the workspace's default
    /// row holds the selection. Dirty changes sit on HEAD, and a clean workspace
    /// defaults to HEAD itself, so either state lights the active branch lane.
    /// A multi-selection has no single lane to pick, so nothing washes.
    ///
    /// Memoised because resolving it is a scan of the page — the colour is one
    /// lookup, but pinning it to a row span walks the lane's whole run — and this
    /// is asked once per render rather than once per row.
    ///
    /// Pending while the active repository's log is still loading or being
    /// built, as it is for a moment after every tab switch. A log that failed
    /// to load highlights nothing.
    pub(in super::super) fn history_lane_highlight(&mut self) -> HistoryLaneHighlight {
        if !self.history_highlight_commit_chain {
            return HistoryLaneHighlight::Resolved(None);
        }
        if self.indexed.presentation.is_some() {
            return match self.indexed.window.as_ref() {
                Some(window) => HistoryLaneHighlight::Resolved(window.selected_lane.clone()),
                None => HistoryLaneHighlight::Pending,
            };
        }

        let Some(repo) = self.active_repo() else {
            return HistoryLaneHighlight::Resolved(None);
        };
        // A complete, empty log already has its answer. Waiting for the
        // background graph would repaint the tab during the next refresh.
        if !self.indexed_is_building()
            && let Loadable::Ready(page) = &repo.history_state.log
            && page.commits.is_empty()
            && page.next_cursor.is_none()
        {
            return HistoryLaneHighlight::Resolved(None);
        }
        let repo_id = repo.id;
        let log_failed = matches!(repo.history_state.log, Loadable::Error(_));
        let Some(cache) = self
            .history_cache
            .as_ref()
            .filter(|cache| cache.base.request.repo_id == repo_id)
        else {
            return if log_failed {
                HistoryLaneHighlight::Resolved(None)
            } else {
                HistoryLaneHighlight::Pending
            };
        };
        let decoration_request = &cache.decorations.request;
        let Some(anchor) = history_lane_anchor(
            repo,
            &decoration_request.branch_colors,
            Some(&cache.base.request),
        ) else {
            return HistoryLaneHighlight::Resolved(None);
        };

        if let Some(memo) = &self.history_selected_lane_color_cache
            && memo.decoration_request == *decoration_request
            && memo.anchor == anchor
        {
            return HistoryLaneHighlight::Resolved(memo.selection.clone());
        }

        let lane = cache
            .base
            .visible_ix_by_commit
            .get(&anchor.head)
            .copied()
            .and_then(|anchor_row| {
                crate::view::rows::history_graph_paint::selected_lane_at(
                    &cache.base.graph_rows,
                    &cache.base.graph_routes,
                    anchor_row,
                    anchor.worktree_color,
                )
            });

        let selection =
            history_lane_selection(lane, cache.decorations.reserved_head.as_deref(), |row| {
                cache.decorations.row_vms.get(row)
            });
        self.history_selected_lane_color_cache = Some(HistorySelectedLaneColorCache {
            decoration_request: decoration_request.clone(),
            anchor,
            selection: selection.clone(),
        });
        HistoryLaneHighlight::Resolved(selection)
    }

    /// Builds (or reuses) the mapping from list indices to rows.
    ///
    /// A dirty worktree only earns a row when its HEAD is one of the commits
    /// currently on screen — anchoring it anywhere else would misstate which
    /// commit the changes sit on top of. Worktrees whose HEAD has scrolled out
    /// of the loaded page, or that are on a branch outside the current scope,
    /// simply do not appear.
    pub(in super::super) fn ensure_history_list_plan(&mut self) -> HistoryListPlan {
        if self.indexed.presentation.is_some() {
            return self.indexed.plan.clone();
        }
        let (show_working_tree_summary_row, _) = self.ensure_history_worktree_summary_cache();

        let Some(repo) = self.active_repo() else {
            self.history_list_plan_cache = None;
            return HistoryListPlan::new(show_working_tree_summary_row, Vec::new());
        };
        let repo_id = repo.id;
        let worktrees_rev = repo.worktrees_rev;
        let worktree_dirty_rev = repo.worktree_dirty_rev;

        let Some(cache) = self
            .history_cache
            .as_ref()
            .filter(|cache| cache.base.request.repo_id == repo_id)
        else {
            self.history_list_plan_cache = None;
            return HistoryListPlan::new(show_working_tree_summary_row, Vec::new());
        };
        let base_request = &cache.base.request;

        if let Some(cached) = &self.history_list_plan_cache
            && cached.base_request == *base_request
            && cached.worktrees_rev == worktrees_rev
            && cached.worktree_dirty_rev == worktree_dirty_rev
            && cached.show_working_tree_summary_row == show_working_tree_summary_row
        {
            return cached.plan.clone();
        }

        let anchors = (|| {
            let Loadable::Ready(dirty) = &repo.worktree_dirty else {
                return Vec::new();
            };
            if dirty.is_empty() {
                return Vec::new();
            }

            // The base cache already indexed the page by commit id, off the render
            // path. Rebuilding that map here would walk every visible commit on
            // every scan revision to answer one lookup per dirty worktree.
            dirty
                .iter()
                .enumerate()
                .filter_map(|(worktree_ix, summary)| {
                    let head = summary.head.as_ref()?;
                    let visible_ix = cache.base.visible_ix_by_commit.get(head).copied()?;
                    Some(HistoryWorktreeRowAnchor {
                        visible_ix,
                        worktree_ix,
                    })
                })
                .collect()
        })();

        let plan = HistoryListPlan::new(show_working_tree_summary_row, anchors);
        // Cloned here rather than up front so a cache hit -- the common case, once
        // per render -- costs a comparison and nothing else.
        let base_request = base_request.clone();
        self.history_list_plan_cache = Some(HistoryListPlanCache {
            base_request,
            worktrees_rev,
            worktree_dirty_rev,
            show_working_tree_summary_row,
            plan: plan.clone(),
        });
        plan
    }

    pub(in super::super) fn ensure_history_worktree_summary_cache(
        &self,
    ) -> (bool, (usize, usize, usize)) {
        let Some(repo) = self.active_repo().filter(|repo| !repo.is_bare()) else {
            return Default::default();
        };
        (
            repo.shows_uncommitted_changes_row(),
            self.worktree_summary_cache.counts(repo).unwrap_or_default(),
        )
    }

    pub(in super::super) fn ensure_history_stash_ids_cache(
        &mut self,
    ) -> Option<Arc<FxHashSet<CommitId>>> {
        enum Action {
            Clear,
            CacheOk(Arc<FxHashSet<CommitId>>),
            Rebuild {
                repo_id: RepoId,
                stashes_rev: u64,
                ids: Arc<FxHashSet<CommitId>>,
            },
        }

        let action = (|| {
            let Some(repo) = self.active_repo() else {
                return Action::Clear;
            };
            let Loadable::Ready(stashes) = &repo.stashes else {
                return Action::Clear;
            };
            if stashes.is_empty() {
                return Action::Clear;
            }

            let stashes_rev = repo.stashes_rev;
            if let Some(cache) = &self.history_stash_ids_cache
                && cache.repo_id == repo.id
                && cache.stashes_rev == stashes_rev
            {
                return Action::CacheOk(Arc::clone(&cache.ids));
            }

            let ids: FxHashSet<_> = stashes.iter().map(|s| s.id.clone()).collect();
            let ids = Arc::new(ids);
            Action::Rebuild {
                repo_id: repo.id,
                stashes_rev,
                ids: Arc::clone(&ids),
            }
        })();

        match action {
            Action::Clear => {
                self.history_stash_ids_cache = None;
                None
            }
            Action::CacheOk(ids) => Some(ids),
            Action::Rebuild {
                repo_id,
                stashes_rev,
                ids,
            } => {
                self.history_stash_ids_cache = Some(HistoryStashIdsCache {
                    repo_id,
                    stashes_rev,
                    ids: Arc::clone(&ids),
                });
                Some(ids)
            }
        }
    }

    /// Other worktrees by the commit they have checked out, for the chips on
    /// those commits' rows.
    pub(in super::super) fn ensure_history_worktree_chips_cache(
        &mut self,
    ) -> Option<HistoryWorktreeChipsCache> {
        let Some(repo) = self.active_repo() else {
            self.history_worktree_chips_cache = None;
            return None;
        };
        let Loadable::Ready(worktrees) = &repo.worktrees else {
            self.history_worktree_chips_cache = None;
            return None;
        };
        if let Some(cache) = &self.history_worktree_chips_cache
            && cache.repo_id == repo.id
            && cache.worktrees_rev == repo.worktrees_rev
        {
            return Some(cache.clone());
        }
        let chips = Arc::new(history_worktree_chips_by_head(
            worktrees,
            &repo.spec.workdir,
        ));
        let cache = HistoryWorktreeChipsCache {
            repo_id: repo.id,
            worktrees_rev: repo.worktrees_rev,
            chips,
            nodes: Arc::new(history_node_worktrees_by_head(worktrees)),
        };
        self.history_worktree_chips_cache = Some(cache.clone());
        Some(cache)
    }

    pub(in super::super) fn ensure_history_cache(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(repo) = self.active_repo() else {
            self.history_cache_inflight = None;
            self.history_cache = None;
            return;
        };
        let Some(page) = Self::display_log_page_for_repo(repo) else {
            self.history_cache_inflight = None;
            self.history_cache = None;
            return;
        };

        let base_request = self.history_base_cache_request_for_repo(repo, page.as_ref());
        let decoration_request =
            self.history_decoration_cache_request_for_repo(repo, page.as_ref());
        let request_for_task = HistoryCacheBuildRequest {
            base_request: base_request.clone(),
            decoration_request: decoration_request.clone(),
        };

        if self.pending_history_cache.as_ref().is_some_and(|cache| {
            cache.base.request == base_request && cache.decorations.request == decoration_request
        }) {
            return;
        }
        let cache_ok = self.history_cache.as_ref().is_some_and(|cache| {
            cache.base.request == base_request && cache.decorations.request == decoration_request
        });
        if cache_ok {
            self.history_cache_inflight = None;
            return;
        }
        if self.history_cache_inflight.as_ref() == Some(&request_for_task) {
            return;
        }

        let base_reuse = self
            .history_cache
            .as_ref()
            .filter(|cache| cache.base.request == base_request)
            .map(|cache| cache.base.clone());
        let head_branch = match &repo.head_branch {
            Loadable::Ready(h) => Some(h.clone()),
            _ => None,
        };
        let branches = repo.history_branches();
        let remote_branches = repo.history_remote_branches();
        let tags = if self.history_show_tags {
            match &repo.tags {
                Loadable::Ready(t) => Arc::clone(t),
                _ => Arc::new(Vec::new()),
            }
        } else {
            Arc::new(Vec::new())
        };
        let stashes = match &repo.stashes {
            Loadable::Ready(s) => Arc::clone(s),
            _ => Arc::new(Vec::new()),
        };

        self.history_cache_seq = self.history_cache_seq.wrapping_add(1);
        let seq = self.history_cache_seq;
        self.history_cache_inflight = Some(request_for_task.clone());

        cx.spawn(
            async move |view: WeakEntity<HistoryView>, cx: &mut gpui::AsyncApp| {
                let request_for_update = request_for_task.clone();
                let base_request_for_build = request_for_task.base_request.clone();
                let decoration_request_for_build = request_for_task.decoration_request.clone();

                let build_rebuild = move || {
                    let base = base_reuse.unwrap_or_else(|| {
                        build_history_base_cache_styled(
                            base_request_for_build,
                            page.as_ref(),
                            head_branch.as_deref(),
                            branches.as_ref(),
                            remote_branches.as_ref(),
                            stashes.as_ref(),
                        )
                    });
                    let decorations = build_history_decoration_cache(
                        decoration_request_for_build,
                        page.as_ref(),
                        &base,
                        head_branch.as_deref(),
                        branches.as_ref(),
                        remote_branches.as_ref(),
                        tags.as_ref(),
                    );

                    HistoryCache {
                        page,
                        base,
                        decorations,
                    }
                };

                let rebuild: HistoryCache =
                    if crate::ui_runtime::current().uses_background_compute() {
                        smol::unblock(build_rebuild).await
                    } else {
                        build_rebuild()
                    };

                let _ = view.update(cx, |this, cx| {
                    if this.history_cache_seq != seq {
                        return;
                    }
                    if this.history_cache_inflight.as_ref() != Some(&request_for_update) {
                        return;
                    }
                    if this.active_repo_id() != Some(request_for_update.base_request.repo_id) {
                        return;
                    }

                    let current_matches = this
                        .active_repo()
                        .and_then(|repo| {
                            let page = Self::display_log_page_for_repo(repo)?;
                            Some(
                                this.history_base_cache_request_for_repo(repo, &page)
                                    == request_for_update.base_request
                                    && this.history_decoration_cache_request_for_repo(repo, &page)
                                        == request_for_update.decoration_request,
                            )
                        })
                        .unwrap_or(false);
                    if !current_matches {
                        this.history_cache_inflight = None;
                        cx.notify();
                        return;
                    }

                    this.history_cache_inflight = None;
                    this.replace_history_cache(rebuild);
                    cx.notify();
                });
            },
        )
        .detach();
    }

    fn replace_history_cache(&mut self, rebuild: HistoryCache) {
        // Keep input handlers on the source that was actually displayed until
        // render can install the page, its row plan, and its viewport together.
        self.pending_history_cache = Some(rebuild);
    }

    fn apply_pending_history_cache(&mut self) {
        if self.scroll_interaction.borrow().dragging {
            return;
        }
        let Some(rebuild) = self.pending_history_cache.take() else {
            return;
        };
        let current_matches = self
            .active_repo()
            .and_then(|repo| {
                let page = Self::display_log_page_for_repo(repo)?;
                Some(
                    self.history_base_cache_request_for_repo(repo, &page) == rebuild.base.request
                        && self.history_decoration_cache_request_for_repo(repo, &page)
                            == rebuild.decorations.request,
                )
            })
            .unwrap_or(false);
        if current_matches {
            self.history_cache = Some(rebuild);
        }
    }
}

#[cfg(test)]
mod tests;
