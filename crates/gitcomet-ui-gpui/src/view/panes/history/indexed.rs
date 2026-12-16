use super::indexed_graph::IndexedGraph;
use super::*;
use crate::view::caches::{
    HISTORY_AUTHOR_RUN_MAX_LINK_ROWS, HistoryAuthorRunRow, HistoryListRow,
    history_author_run_interiors,
};
use gitcomet_core::domain::WorktreeDirtySummary;
use gitcomet_core::history_index::{HISTORY_BLOCK_SIZE, HistoryIndexHandle};
use gitcomet_core::services::CancellationToken;
use gitcomet_state::history_filter::HistoryFilterMsg;
use gitcomet_state::indexed_history::{HistoryViewport, IndexedHistoryMsg as Event};
use std::rc::Rc;

type DecorationsByRow = Arc<FxHashMap<usize, HistoryDecorationRowVm>>;
type PreparedDecorations = ((bool, u64), DecorationsByRow);

pub(in crate::view) struct Presentation {
    pub key: HistoryBaseCacheRequest,
    pub graph: Arc<IndexedGraph>,
    pub head: Option<String>,
    pub branches: Arc<Vec<Branch>>,
    pub remotes: Arc<Vec<RemoteBranch>>,
    pub stashes: Arc<Vec<StashEntry>>,
    pub head_branch: Option<String>,
    decorations: std::sync::Mutex<Option<PreparedDecorations>>,
    stash_rows: FxHashMap<usize, usize>,
}

fn empty_decoration() -> HistoryDecorationRowVm {
    static EMPTY: std::sync::OnceLock<HistoryDecorationRowVm> = std::sync::OnceLock::new();
    EMPTY
        .get_or_init(|| HistoryDecorationRowVm {
            branches_text: Default::default(),
            tag_names: Arc::from([]),
            branch_chips: Arc::from([]),
            ref_items: Arc::from([]),
            lane_branch: None,
        })
        .clone()
}

impl Presentation {
    fn window_selection(
        &self,
        key: &WindowKey,
        decorations: &FxHashMap<usize, HistoryDecorationRowVm>,
        cancellation: &CancellationToken,
    ) -> gitcomet_core::services::Result<Option<HistoryLaneSelection>> {
        let Some((row, worktree_color)) = key.selection else {
            return Ok(None);
        };
        let lane = self
            .graph
            .selected_lane(row, worktree_color, key.start, cancellation)?;
        Ok(history_lane_selection(
            lane,
            self.head_branch.as_deref(),
            |row| decorations.get(&row),
        ))
    }

    fn window_base(
        &self,
        request: HistoryBaseCacheRequest,
        page: &LogPage,
        rows: &[history_graph::GraphRow],
        row_vms: Vec<HistoryBaseRowVm>,
    ) -> HistoryBaseCache {
        HistoryBaseCache {
            request,
            visible_indices: HistoryVisibleIndices::all(page.commits.len()),
            visible_ix_by_commit: Arc::new(
                page.commits
                    .iter()
                    .enumerate()
                    .map(|(ix, commit)| (commit.id.clone(), ix))
                    .collect(),
            ),
            graph_rows: rows.into(),
            graph_routes: self.graph.routes.clone(),
            row_vms,
        }
    }

    fn decorations(&self, revision: (bool, u64), tags: &[Tag]) -> DecorationsByRow {
        let mut cache = self.decorations.lock().unwrap();
        if let Some((key, rows)) = &*cache
            && *key == revision
        {
            return rows.clone();
        }
        gitcomet_core::history_perf::record(gitcomet_core::history_perf::Work::DecorationBuild);
        let head = self.head.as_deref();
        let branch = self.head_branch.as_deref();
        let (mut texts, head_text) =
            build_history_branch_text_by_target(&self.branches, &self.remotes, branch, head);
        let (mut chips, head_chips) =
            build_history_branch_chips_by_target(&self.branches, &self.remotes, branch, head);
        let (mut refs, head_refs) =
            build_history_branch_ref_items_by_target(&self.branches, &self.remotes, branch, head);
        if let Some(head) = head {
            if let Some(text) = head_text {
                texts.insert(head, text);
            }
            if let Some(value) = head_chips {
                chips.insert(head, value);
            }
            if let Some(refs_value) = head_refs {
                refs.insert(head, refs_value);
            }
        }
        let tags = build_history_tag_names_by_target(tags);
        let mut rows = FxHashMap::default();
        for (id, text) in texts {
            if let Some(row) = self.graph.projection.position(id) {
                rows.entry(row)
                    .or_insert_with(empty_decoration)
                    .branches_text = text;
            }
        }
        for (id, value) in chips {
            if let Some(row) = self.graph.projection.position(id) {
                rows.entry(row)
                    .or_insert_with(empty_decoration)
                    .branch_chips = value;
            }
        }
        for (id, value) in refs {
            if let Some(row) = self.graph.projection.position(id) {
                rows.entry(row).or_insert_with(empty_decoration).ref_items = value;
            }
        }
        for (id, names) in tags {
            if let Some(row) = self.graph.projection.position(id) {
                let row = rows.entry(row).or_insert_with(empty_decoration);
                row.ref_items =
                    history_ref_items_from_displayed_refs(&names, row.ref_items.clone());
                row.tag_names = names;
            }
        }
        let rows = Arc::new(rows);
        *cache = Some((revision, rows.clone()));
        rows
    }
}

#[derive(Clone)]
pub(in crate::view) struct WindowCache {
    pub start: usize,
    pub cache: HistoryCache,
    pub loaded: Vec<bool>,
    pub labels: Arc<[Option<SharedString>]>,
    pub selected_lane: Option<HistoryLaneSelection>,
    decorations: DecorationsByRow,
    key: WindowKey,
    // Keep pointer-based dependency identities alive for the lifetime of the cache.
    presentation: Arc<Presentation>,
    _blocks: Vec<Arc<gitcomet_core::history_index::HistoryRange>>,
}

impl WindowCache {
    fn select_cached_row(
        &mut self,
        selection: Option<(usize, Option<history_graph::LaneColorIx>)>,
    ) {
        let lane = selection.and_then(|(anchor, worktree_color)| {
            let row = self
                .cache
                .base
                .graph_rows
                .get(anchor.checked_sub(self.start)?)?;
            let lane = self
                .presentation
                .graph
                .lane_for_row(anchor, row, worktree_color);
            Some(lane.relative_to(self.start))
        });
        self.selected_lane =
            history_lane_selection(lane, self.presentation.head_branch.as_deref(), |row| {
                self.decorations.get(&row)
            });
        self.key.selection = self.selected_lane.as_ref().and(selection);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WindowKey {
    presentation: usize,
    start: usize,
    end: usize,
    blocks: Vec<(usize, usize)>,
    selection: Option<(usize, Option<history_graph::LaneColorIx>)>,
    tags_rev: u64,
    tags_visible: bool,
}

struct PendingPresentation {
    presentation: Arc<Presentation>,
    old_presentation: Option<usize>,
    nearest_survivors: Option<Vec<u32>>,
    mapping: bool,
    cancellation: CancellationToken,
    window: Option<WindowCache>,
}

impl Drop for PendingPresentation {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

pub(super) struct IndexedPosition {
    pub(super) current: Option<usize>,
    /// The selection is a commit the projection does not hold.
    unlisted_commit: bool,
    total: usize,
}

impl IndexedPosition {
    pub(super) fn destination(
        &self,
        plan: &HistoryListPlan,
        direction: i8,
        rows: usize,
        paging: bool,
        step: super::HistoryStep,
    ) -> Option<usize> {
        // A commit with no row has no neighbour. The arms below would read
        // it as no selection and enter near row 0.
        if step == super::HistoryStep::CommitRow && self.unlisted_commit {
            return None;
        }
        let last = self.total - 1;
        let row = match self.current {
            // Home/End (`rows == usize::MAX`) go to the list edge, even with no selection.
            None if rows == usize::MAX => {
                if direction.is_negative() {
                    0
                } else {
                    last
                }
            }
            // A page key enters the list at its first row.
            None if paging => 0,
            current => {
                let current = current.unwrap_or(0);
                if direction.is_negative() {
                    current.saturating_sub(rows)
                } else {
                    current.saturating_add(rows)
                }
            }
        }
        .min(last);
        match step {
            super::HistoryStep::AnyRow => Some(row),
            super::HistoryStep::CommitRow => plan.commit_row_from(row, direction, self.total),
        }
    }
}

#[derive(Default)]
pub(in crate::view) struct IndexedViewState {
    pub presentation: Option<Arc<Presentation>>,
    pending: Option<PendingPresentation>,
    building: Option<(HistoryBaseCacheRequest, CancellationToken)>,
    pub window: Option<Rc<WindowCache>>,
    window_building: Option<(WindowKey, CancellationToken)>,
    requested_blocks: Option<(gitcomet_core::services::HistorySnapshot, HistoryViewport)>,
    pub plan: HistoryListPlan,
    pub worktrees: Arc<Vec<WorktreeDirtySummary>>,
    plan_key: Option<(usize, u64, bool)>,
}

pub(super) struct RetainedTab {
    state: IndexedViewState,
    viewport: Option<super::scroll::LogicalViewport>,
}

impl RetainedTab {
    fn can_retain(state: &IndexedViewState, repo: &RepoState) -> bool {
        !repo.is_backend_parked()
            && repo
                .history_state
                .indexed
                .index
                .as_ref()
                .is_some_and(|index| {
                    state
                        .presentation
                        .as_ref()
                        .is_some_and(|shown| Arc::ptr_eq(index, &shown.graph.projection.index))
                })
    }
}

impl IndexedViewState {
    fn sync_selection(
        &mut self,
        shown: &Arc<Presentation>,
        selection: Option<(usize, Option<history_graph::LaneColorIx>)>,
    ) {
        if let Some(window) = self.window.as_mut()
            && window.key.selection != selection
            && Arc::ptr_eq(&window.presentation, shown)
            && let Some(cache) = Rc::get_mut(window)
        {
            cache.select_cached_row(selection);
        }
        if let Some((_, token)) = self.window_building.take_if(|(request, _)| {
            request.presentation == Arc::as_ptr(shown) as usize && request.selection != selection
        }) {
            token.cancel();
        }
    }

    fn repo_id(&self) -> Option<RepoId> {
        self.presentation
            .as_ref()
            .map(|shown| shown.key.repo_id)
            .or_else(|| {
                self.pending
                    .as_ref()
                    .map(|pending| pending.presentation.key.repo_id)
            })
            .or_else(|| self.building.as_ref().map(|(key, _)| key.repo_id))
    }

    fn cancel_pending_presentation(&mut self) {
        if let Some((_, token)) = self.building.take() {
            token.cancel();
        }
        self.pending = None;
    }

    fn cancel_pending_work(&mut self) {
        self.cancel_pending_presentation();
        if let Some((_, token)) = self.window_building.take() {
            token.cancel();
        }
        self.requested_blocks = None;
    }
}

impl Drop for IndexedViewState {
    fn drop(&mut self) {
        self.cancel_pending_work();
    }
}

/// Raw blocks the visible rows in `range` map into, in row order. Steps from
/// block boundary to block boundary through the projection instead of mapping
/// every row, so a frame's bookkeeping costs one lookup per block.
fn push_blocks_for_visible_range(
    projection: &gitcomet_core::history_index::HistoryProjection,
    range: std::ops::Range<usize>,
    blocks: &mut Vec<usize>,
) {
    let mut row = range.start;
    while row < range.end {
        let Some(raw) = projection.raw_position(row) else {
            break;
        };
        let block = raw / HISTORY_BLOCK_SIZE * HISTORY_BLOCK_SIZE;
        if !blocks.contains(&block) {
            blocks.push(block);
        }
        row = projection
            .visible_position_at_or_after(block + HISTORY_BLOCK_SIZE)
            .max(row + 1);
    }
}

fn viewport_blocks(
    projection: &gitcomet_core::history_index::HistoryProjection,
    rows: std::ops::Range<usize>,
    logical: &super::scroll::LogicalViewport,
) -> HistoryViewport {
    let screen = logical.visible_range().len().max(1);
    let (ahead, behind) = if logical.down { (2, 1) } else { (1, 2) };
    let older = rows.end..(rows.end + ahead * screen).min(projection.len());
    let newer = rows.start.saturating_sub(behind * screen)..rows.start;
    let mut blocks = Vec::new();
    push_blocks_for_visible_range(projection, rows, &mut blocks);
    let visible_count = blocks.len();
    for range in if logical.down {
        [older, newer]
    } else {
        [newer, older]
    } {
        push_blocks_for_visible_range(projection, range, &mut blocks);
    }
    HistoryViewport {
        blocks,
        visible_count,
    }
}

fn window_commit_range(
    shown: &Presentation,
    plan: &HistoryListPlan,
    logical: &super::scroll::LogicalViewport,
) -> (usize, usize) {
    let visible = logical.visible_range();
    let to_commit = |list| match plan.row_at(list) {
        Some(
            HistoryListRow::Commit { visible_ix }
            | HistoryListRow::WorktreeUncommitted { visible_ix, .. },
        ) => visible_ix,
        _ => 0,
    };
    let first = to_commit(visible.start).min(shown.graph.projection.len());
    let last = to_commit(visible.end.saturating_sub(1))
        .saturating_add(1)
        .min(shown.graph.projection.len());
    (first, last)
}

impl HistoryView {
    /// Observe the published index and the visible text window without starting
    /// loads. A scrollbar moving over placeholder rows is not a completed jump.
    pub(in crate::view) fn scenario_indexed_window(&self) -> Option<(usize, usize, usize, bool)> {
        let shown = self.indexed.presentation.as_ref()?;
        let scroll = self.scroll_interaction.borrow();
        let logical = scroll.logical.as_ref()?;
        let (first, last) = window_commit_range(shown, &self.indexed.plan, logical);
        let loaded = self.indexed.window.as_ref().is_some_and(|window| {
            Arc::ptr_eq(&window.presentation, shown)
                && window.start <= first
                && (first..last).all(|row| window.loaded.get(row - window.start) == Some(&true))
        });
        Some((shown.graph.projection.len(), first, last, loaded))
    }

    pub(super) fn indexed_is_building(&self) -> bool {
        self.indexed.building.is_some() || self.indexed.pending.is_some()
    }
    fn index_key(&self, repo: &RepoState, index: &HistoryIndexHandle) -> HistoryBaseCacheRequest {
        HistoryBaseCacheRequest {
            repo_id: repo.id,
            history_scope: repo.history_state.history_scope,
            log_source: Arc::as_ptr(index) as usize,
            history_author_filter: repo.history_state.history_author_filter.clone(),
            history_focus: repo.history_state.history_focus.clone(),
            head_branch_rev: repo.head_branch_rev,
            detached_head_commit: lane_colors::detached_head(repo).cloned(),
            head_branch_target: Self::attached_head_target_for_repo(repo),
            branches_rev: repo.branches_rev,
            remote_branches: HistoryRemoteBranchesKey::of(repo),
            stashes_rev: repo.stashes_rev,
            graph_style: self.history_graph_refs(repo).style.clone(),
        }
    }

    /// Release cold owners even while this pane is hidden and never renders.
    pub(super) fn prune_retained_indexed_history(&mut self) {
        self.retained_indexed_tabs.retain(|id, retained| {
            self.state
                .repos
                .iter()
                .any(|repo| repo.id == *id && RetainedTab::can_retain(&retained.state, repo))
        });
        if self.indexed.repo_id().is_some_and(|id| {
            self.state
                .repos
                .iter()
                .find(|repo| repo.id == id)
                .is_none_or(|repo| repo.is_backend_parked())
        }) {
            self.indexed = Default::default();
            self.scroll_interaction.borrow_mut().logical = None;
        }
    }

    pub(super) fn ensure_indexed_history(&mut self, cx: &mut gpui::Context<Self>) {
        self.prune_retained_indexed_history();
        let Some(repo) = self.active_repo() else {
            self.indexed = Default::default();
            self.scroll_interaction.borrow_mut().logical = None;
            return;
        };
        let repo_id = repo.id;
        if let Some(previous_id) = self.indexed.repo_id().filter(|id| *id != repo_id) {
            self.update_history_row_hover(None, None, cx);
            let mut state = std::mem::take(&mut self.indexed);
            state.cancel_pending_work();
            let viewport = self.scroll_interaction.borrow_mut().logical.take();
            if self
                .state
                .repos
                .iter()
                .any(|repo| repo.id == previous_id && RetainedTab::can_retain(&state, repo))
            {
                self.retained_indexed_tabs
                    .insert(previous_id, RetainedTab { state, viewport });
            }
        }
        if self.indexed.presentation.is_none()
            && let Some(retained) = self.retained_indexed_tabs.remove(&repo_id)
            && self.active_repo().is_some_and(|repo| {
                repo.history_state
                    .indexed
                    .index
                    .as_ref()
                    .is_some_and(|index| {
                        Some(&index.snapshot) == repo.history_state.log_snapshot.as_ref()
                            && retained
                                .state
                                .presentation
                                .as_ref()
                                .is_some_and(|shown| shown.key == self.index_key(repo, index))
                    })
            })
        {
            self.update_history_row_hover(None, None, cx);
            self.indexed = retained.state;
            self.scroll_interaction.borrow_mut().logical = retained.viewport;
        }
        if self
            .history_cache
            .as_ref()
            .is_some_and(|cache| cache.base.request.repo_id != repo_id)
        {
            self.history_cache = None;
            self.history_cache_inflight = None;
        }
        let repo = self.active_repo().unwrap();
        if self.indexed.presentation.as_ref().is_some_and(|shown| {
            shown.key.repo_id != repo_id
                || shown.key.history_scope != repo.history_state.history_scope
                || shown.key.history_author_filter != repo.history_state.history_author_filter
                || shown.key.history_focus != repo.history_state.history_focus
        }) {
            self.indexed = Default::default();
            self.scroll_interaction.borrow_mut().logical = None;
        }
        let repo = self.active_repo().unwrap();
        if matches!(repo.history_state.log, Loadable::Ready(_))
            && repo.history_state.log_snapshot.is_some()
            && (repo.history_state.indexed.requested != repo.history_state.log_snapshot
                || repo.history_state.indexed.epoch != repo.load_epoch)
        {
            self.store
                .dispatch(Msg::IndexedHistory(Event::Ensure { repo_id }));
        }
        let Some(index) = repo
            .history_state
            .indexed
            .index
            .as_ref()
            .filter(|index| Some(&index.snapshot) == repo.history_state.log_snapshot.as_ref())
            .cloned()
        else {
            if self.indexed.presentation.is_some() {
                self.indexed.cancel_pending_presentation();
            } else {
                self.indexed.cancel_pending_work();
            }
            return;
        };
        let key = self.index_key(repo, &index);
        if self
            .indexed
            .presentation
            .as_ref()
            .is_some_and(|shown| shown.key == key)
            || self
                .indexed
                .pending
                .as_ref()
                .is_some_and(|pending| pending.presentation.key == key)
            || self
                .indexed
                .building
                .as_ref()
                .is_some_and(|(request, _)| request == &key)
        {
            return;
        }
        let branches = match &repo.branches {
            Loadable::Ready(rows) => rows.clone(),
            _ => Arc::new(Vec::new()),
        };
        let remotes = repo.history_remote_branches();
        let stashes = match &repo.stashes {
            Loadable::Ready(rows) => rows.clone(),
            _ => Arc::new(Vec::new()),
        };
        let head_branch = match &repo.head_branch {
            Loadable::Ready(head) => Some(head.clone()),
            _ => None,
        };
        let head = resolve_history_head_target(
            key.detached_head_commit.as_ref(),
            head_branch.as_deref(),
            &branches,
        )
        .map(str::to_owned);
        if let Some((_, cancellation)) = self.indexed.building.take() {
            cancellation.cancel();
        }
        let previous = self.indexed.presentation.clone();
        let cancellation = CancellationToken::new();
        let completion_cancellation = cancellation.clone();
        self.indexed.building = Some((key.clone(), cancellation.clone()));
        cx.spawn(async move |view, cx| {
            let task_key = key.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let reusable = previous.as_ref().filter(|old| {
                        Arc::ptr_eq(&old.graph.projection.index, &index)
                            && old.head == head
                            && old.head_branch == head_branch
                            && old.branches == branches
                            && old.remotes == remotes
                            && old.stashes == stashes
                            && old.key.graph_style == task_key.graph_style
                    });
                    let graph = match reusable {
                        Some(old) => old.graph.clone(),
                        None => Arc::new(IndexedGraph::build_styled_reusing(
                            index,
                            &branches,
                            &remotes,
                            &stashes,
                            head_branch.as_deref(),
                            head.as_deref(),
                            &cancellation,
                            previous.as_ref().map(|old| old.graph.as_ref()),
                            &task_key.graph_style,
                        )?),
                    };
                    let presentation = Arc::new(Presentation {
                        key: task_key,
                        stash_rows: stashes
                            .iter()
                            .enumerate()
                            .filter_map(|(ix, stash)| {
                                graph
                                    .projection
                                    .position(stash.id.as_ref())
                                    .map(|row| (row, ix))
                            })
                            .collect(),
                        graph,
                        head,
                        branches,
                        remotes,
                        stashes,
                        head_branch,
                        decorations: Default::default(),
                    });
                    Ok::<_, gitcomet_core::error::Error>(PendingPresentation {
                        presentation,
                        old_presentation: previous.as_ref().map(|old| Arc::as_ptr(old) as usize),
                        nearest_survivors: None,
                        mapping: false,
                        cancellation,
                        window: None,
                    })
                })
                .await;
            if completion_cancellation.is_cancelled() {
                return;
            }
            let _ = view.update(cx, |this, cx| {
                if this
                    .indexed
                    .building
                    .as_ref()
                    .is_none_or(|(request, _)| request != &key)
                {
                    return;
                }
                this.indexed.building = None;
                if let Ok(presentation) = result {
                    this.indexed.pending = Some(presentation);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn apply_indexed_history(&mut self, cx: &mut gpui::Context<Self>) {
        if self.scroll_interaction.borrow().dragging {
            return;
        }
        let Some(mut pending) = self.indexed.pending.take() else {
            return;
        };
        let next = pending.presentation.clone();
        let Some(repo) = self.active_repo() else {
            return;
        };
        if repo.id != next.key.repo_id
            || repo
                .history_state
                .indexed
                .index
                .as_ref()
                .is_none_or(|index| self.index_key(repo, index) != next.key)
        {
            return;
        }
        let height = self
            .scroll_interaction
            .borrow()
            .row_height(crate::view::rows::history_row_height(self.ui_scale()));
        let (old_top, within, viewport) =
            if let Some(logical) = &self.scroll_interaction.borrow().logical {
                (logical.top, logical.within, logical.viewport)
            } else {
                let scroll = self.history_scroll.0.borrow();
                let offset = f64::from(f32::from(-scroll.base_handle.offset().y)).max(0.0);
                (
                    (offset / height).floor() as usize,
                    offset % height,
                    scroll
                        .last_item_size
                        .map_or(600.0, |size| f64::from(f32::from(size.item.height))),
                )
            };
        let old_plan = if self.indexed.presentation.is_some() {
            self.indexed.plan.clone()
        } else {
            self.ensure_history_list_plan()
        };
        let anchor = match old_plan.row_at(old_top) {
            Some(
                HistoryListRow::Commit { visible_ix }
                | HistoryListRow::WorktreeUncommitted { visible_ix, .. },
            ) => self
                .indexed
                .presentation
                .as_ref()
                .and_then(|shown| shown.graph.projection.commit_id(visible_ix))
                .or_else(|| {
                    self.history_cache.as_ref().and_then(|cache| {
                        cache
                            .base
                            .visible_indices
                            .get(visible_ix)
                            .and_then(|raw| cache.page.commits.get(raw))
                            .map(|commit| commit.id.clone())
                    })
                }),
            _ => None,
        };
        let synthetic_path = match old_plan.row_at(old_top) {
            Some(HistoryListRow::WorktreeUncommitted { worktree_ix, .. }) => {
                let dirty = if self.indexed.presentation.is_some() {
                    Some(self.indexed.worktrees.as_slice())
                } else {
                    self.active_repo()
                        .and_then(|repo| match &repo.worktree_dirty {
                            Loadable::Ready(rows) => Some(rows.as_slice()),
                            _ => None,
                        })
                };
                dirty
                    .and_then(|rows| rows.get(worktree_ix))
                    .map(|summary| summary.path.clone())
            }
            _ => None,
        };
        if anchor
            .as_ref()
            .is_some_and(|id| next.graph.projection.position(id.as_ref()).is_none())
            && pending.nearest_survivors.is_none()
            && let Some(old) = self.indexed.presentation.clone()
            && pending.old_presentation == Some(Arc::as_ptr(&old) as usize)
        {
            if !pending.mapping {
                pending.mapping = true;
                let replacement = next.clone();
                let cancellation = pending.cancellation.clone();
                cx.spawn(async move |view, cx| {
                    let identity = Arc::as_ptr(&replacement) as usize;
                    let mapped = cx
                        .background_executor()
                        .spawn(async move {
                            old.graph
                                .projection
                                .nearest_survivors(&replacement.graph.projection, &cancellation)
                        })
                        .await;
                    let _ = view.update(cx, |this, cx| {
                        if let Some(pending) = &mut this.indexed.pending
                            && Arc::as_ptr(&pending.presentation) as usize == identity
                        {
                            pending.mapping = false;
                            if let Ok(mapped) = mapped {
                                pending.nearest_survivors = Some(mapped);
                            }
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            self.indexed.pending = Some(pending);
            return;
        }
        let survivor = anchor
            .as_ref()
            .and_then(|id| next.graph.projection.position(id.as_ref()))
            .or_else(|| {
                if pending.old_presentation
                    != self
                        .indexed
                        .presentation
                        .as_ref()
                        .map(|old| Arc::as_ptr(old) as usize)
                {
                    return None;
                }
                let Some(
                    HistoryListRow::Commit { visible_ix }
                    | HistoryListRow::WorktreeUncommitted { visible_ix, .. },
                ) = old_plan.row_at(old_top)
                else {
                    return None;
                };
                pending
                    .nearest_survivors
                    .as_ref()
                    .and_then(|rows| rows.get(visible_ix))
                    .copied()
                    .filter(|&row| row != gitcomet_core::history_index::MISSING_PARENT)
                    .map(|row| row as usize)
            });
        let show_summary = self.ensure_history_worktree_summary_cache().0;
        let repo = self.active_repo().unwrap();
        let dirty = match &repo.worktree_dirty {
            Loadable::Ready(rows) => rows.clone(),
            _ => Arc::new(Vec::new()),
        };
        let plan_key = (
            Arc::as_ptr(&next) as usize,
            repo.worktree_dirty_rev,
            show_summary,
        );
        let anchors = dirty
            .iter()
            .enumerate()
            .filter_map(|(worktree_ix, summary)| {
                Some(HistoryWorktreeRowAnchor {
                    visible_ix: next
                        .graph
                        .projection
                        .position(summary.head.as_ref()?.as_ref())?,
                    worktree_ix,
                })
            })
            .collect();
        let plan = HistoryListPlan::new(show_summary, anchors);
        let mut logical = super::scroll::LogicalViewport::new(
            plan.list_len(next.graph.projection.len()),
            height,
            viewport,
        );
        let top = synthetic_path
            .as_ref()
            .and_then(|path| dirty.iter().position(|summary| &summary.path == path))
            .and_then(|ix| plan.list_ix_for_worktree(ix))
            .or_else(|| survivor.map(|visible| plan.list_ix_for_visible(visible)))
            .unwrap_or(old_top);
        logical.set_position(top as f64 * height + within);
        let (first, last) = window_commit_range(&next, &plan, &logical);
        let ready = pending.window.as_ref().is_some_and(|window| {
            window.start <= first
                && window.start + window.loaded.len() >= last
                && (first..last).all(|row| {
                    window.loaded[row - window.start]
                        || next
                            .graph
                            .projection
                            .commit_id(row)
                            .is_none_or(|id| self.cached_history_commit(&id).is_none())
                })
        });
        if !ready {
            // Keep the existing rows interactive until the replacement graph and
            // viewport can be published together. Re-evaluate the latest anchor
            // on every frame; a user may scroll while this work is in flight.
            self.indexed.pending = Some(pending);
            self.prepare_window_for(next, plan, dirty, logical, true, cx);
            return;
        }
        if let Some(old) = self
            .indexed
            .presentation
            .as_ref()
            .map(|old| Arc::clone(&old.graph))
        {
            self.carry_history_find_matches(&old, &next.graph);
        }
        self.indexed.presentation = Some(next.clone());
        self.store.dispatch(Msg::IndexedHistory(Event::Publish {
            repo_id: next.key.repo_id,
            index: next.graph.projection.index.clone(),
        }));
        self.indexed.window = pending.window.take().map(Rc::new);
        self.indexed
            .window_building
            .take()
            .inspect(|(_, token)| token.cancel());
        self.indexed.requested_blocks = None;
        self.indexed.plan = plan;
        self.indexed.worktrees = dirty;
        self.indexed.plan_key = Some(plan_key);
        self.scroll_interaction.borrow_mut().logical = Some(logical);
        // The bootstrap page is no longer a presentation or a selection index.
        self.history_cache_seq = self.history_cache_seq.wrapping_add(1);
        self.history_cache_inflight = None;
        self.history_cache = None;
        self.pending_history_cache = None;
        super::scroll::trace(&self.scroll_interaction.borrow(), "snapshot-published");
        self.presented_history = None;
        // The same row rank can name a different commit in the new snapshot.
        self.update_history_row_hover(None, None, cx);
    }

    pub(super) fn sync_indexed_plan(&mut self, cx: &mut gpui::Context<Self>) {
        if self.scroll_interaction.borrow().dragging {
            return;
        }
        let Some(shown) = self.indexed.presentation.clone() else {
            return;
        };
        let show_summary = self.ensure_history_worktree_summary_cache().0;
        let Some(repo) = self.active_repo() else {
            return;
        };
        let key = (
            Arc::as_ptr(&shown) as usize,
            repo.worktree_dirty_rev,
            show_summary,
        );
        if self.indexed.plan_key == Some(key) {
            return;
        }
        let dirty = match &repo.worktree_dirty {
            Loadable::Ready(rows) => rows.clone(),
            _ => Arc::new(Vec::new()),
        };
        let anchors = dirty
            .iter()
            .enumerate()
            .filter_map(|(worktree_ix, summary)| {
                let visible_ix = shown
                    .graph
                    .projection
                    .position(summary.head.as_ref()?.as_ref())?;
                Some(HistoryWorktreeRowAnchor {
                    visible_ix,
                    worktree_ix,
                })
            })
            .collect();
        let plan = HistoryListPlan::new(show_summary, anchors);
        if let Some(logical) = &mut self.scroll_interaction.borrow_mut().logical {
            let next_top = match self.indexed.plan.row_at(logical.top) {
                Some(HistoryListRow::Commit { visible_ix }) => {
                    Some(plan.list_ix_for_visible(visible_ix))
                }
                Some(HistoryListRow::WorktreeUncommitted { worktree_ix, .. }) => self
                    .indexed
                    .worktrees
                    .get(worktree_ix)
                    .and_then(|old| dirty.iter().position(|new| new.path == old.path))
                    .and_then(|ix| plan.list_ix_for_worktree(ix)),
                Some(HistoryListRow::WorkingTreeSummary)
                    if plan.show_working_tree_summary_row() =>
                {
                    Some(0)
                }
                _ => None,
            };
            logical.total = plan.list_len(shown.graph.projection.len());
            logical.set_position(
                next_top.unwrap_or(logical.top) as f64 * logical.height + logical.within,
            );
        }
        self.indexed.plan = plan;
        self.indexed.worktrees = dirty;
        self.indexed.plan_key = Some(key);
        self.update_history_row_hover(None, None, cx);
    }

    pub(super) fn prepare_indexed_window(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(shown) = self.indexed.presentation.clone() else {
            return;
        };
        let Some(logical) = self.scroll_interaction.borrow().logical.clone() else {
            return;
        };
        self.prepare_window_for(
            shown,
            self.indexed.plan.clone(),
            self.indexed.worktrees.clone(),
            logical,
            false,
            cx,
        );
    }

    fn cached_history_commit(&self, id: &CommitId) -> Option<&Commit> {
        let (cache, window) = if let Some(window) = &self.indexed.window {
            (&window.cache, Some(window))
        } else {
            (self.history_cache.as_ref()?, None)
        };
        let visible = *cache.base.visible_ix_by_commit.get(id)?;
        if window.is_some_and(|window| !window.loaded.get(visible).copied().unwrap_or(false)) {
            return None;
        }
        cache
            .page
            .commits
            .get(cache.base.visible_indices.get(visible)?)
    }

    fn indexed_lane_selection(
        &self,
        repo: &RepoState,
        shown: &Presentation,
        worktrees: &[WorktreeDirtySummary],
    ) -> Option<(usize, Option<history_graph::LaneColorIx>)> {
        if !self.history_highlight_commit_chain
            || repo.history_state.multi_selection.row_count() > 1
        {
            return None;
        }
        let refs = self.history_graph_refs(repo);
        let (row, color) = match self.history_navigation_selection(repo)? {
            HistoryPrimarySelection::Commit(id) => {
                (shown.graph.projection.position(id.as_ref())?, None)
            }
            HistoryPrimarySelection::WorkingTree => (
                shown.graph.projection.position(shown.head.as_deref()?)?,
                refs.colors.current_worktree(repo),
            ),
            HistoryPrimarySelection::Worktree(path) => {
                let summary = worktrees.iter().find(|summary| summary.path == path)?;
                (
                    shown
                        .graph
                        .projection
                        .position(summary.head.as_ref()?.as_ref())?,
                    refs.colors.linked_worktree(summary),
                )
            }
        };
        Some((row, color))
    }

    fn prepare_window_for(
        &mut self,
        shown: Arc<Presentation>,
        plan: HistoryListPlan,
        worktrees: Arc<Vec<WorktreeDirtySummary>>,
        logical: super::scroll::LogicalViewport,
        handoff: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(repo) = self.active_repo_index.get(&self.state) else {
            return;
        };
        let selection = self.indexed_lane_selection(repo, &shown, &worktrees);
        if !handoff {
            self.indexed.sync_selection(&shown, selection);
            if self.indexed.pending.is_some() && !self.scroll_interaction.borrow().dragging {
                return;
            }
        }
        let (first, last) = window_commit_range(&shown, &plan, &logical);
        let viewport = viewport_blocks(&shown.graph.projection, first..last, &logical);
        let snapshot = shown.graph.projection.index.snapshot.clone();
        if self
            .indexed
            .requested_blocks
            .as_ref()
            .is_none_or(|(old_snapshot, old_blocks)| {
                old_snapshot != &snapshot || old_blocks != &viewport
            })
        {
            self.indexed.requested_blocks = Some((snapshot.clone(), viewport.clone()));
            self.store
                .dispatch(Msg::IndexedHistory(Event::RequestViewport {
                    repo_id: shown.key.repo_id,
                    snapshot: snapshot.clone(),
                    viewport,
                    retry: false,
                }));
        }
        let start = first / HISTORY_BLOCK_SIZE * HISTORY_BLOCK_SIZE;
        let end = (last.div_ceil(HISTORY_BLOCK_SIZE) * HISTORY_BLOCK_SIZE)
            .min(shown.graph.projection.len());
        // Author runs of the edge rows depend on commits just outside the window.
        let context = start.saturating_sub(HISTORY_AUTHOR_RUN_MAX_LINK_ROWS)
            ..(end + HISTORY_AUTHOR_RUN_MAX_LINK_ROWS).min(shown.graph.projection.len());
        let key = WindowKey {
            presentation: Arc::as_ptr(&shown) as usize,
            start,
            end,
            blocks: {
                let indexed = &repo.history_state.indexed;
                let mut raw_blocks = Vec::new();
                push_blocks_for_visible_range(
                    &shown.graph.projection,
                    context.clone(),
                    &mut raw_blocks,
                );
                let current =
                    indexed.range_index.as_ref().map(|index| &index.snapshot) == Some(&snapshot);
                raw_blocks
                    .into_iter()
                    .map(|block| {
                        let identity = current
                            .then(|| indexed.ranges.get(&block))
                            .flatten()
                            .map_or(0, |range| Arc::as_ptr(range) as usize);
                        (block, identity)
                    })
                    .collect()
            },
            selection,
            tags_visible: self.history_show_tags,
            tags_rev: if self.history_show_tags {
                repo.tags_rev
            } else {
                0
            },
        };
        if (!handoff
            && self
                .indexed
                .window
                .as_ref()
                .is_some_and(|window| window.key == key))
            || self
                .indexed
                .window_building
                .as_ref()
                .is_some_and(|(request, _)| request == &key)
        {
            return;
        }
        // Seed only this target window by immutable object ID. Missing objects
        // remain placeholders; an existing visible commit never regresses to one.
        let old_window = self
            .indexed
            .window
            .as_ref()
            .map(|window| window.as_ref().clone());
        let bootstrap = self.history_cache.as_ref().map(|cache| cache.page.clone());
        let ranges = repo.history_state.indexed.ranges.clone();
        let range_snapshot = repo
            .history_state
            .indexed
            .range_index
            .as_ref()
            .map(|index| index.snapshot.clone());
        let tags = if self.history_show_tags {
            match &repo.tags {
                Loadable::Ready(rows) => rows.clone(),
                _ => Arc::new(Vec::new()),
            }
        } else {
            Arc::new(Vec::new())
        };
        if let Some((_, token)) = self.indexed.window_building.take() {
            token.cancel();
        }
        let cancellation = CancellationToken::new();
        let completion_cancellation = cancellation.clone();
        self.indexed.window_building = Some((key.clone(), cancellation.clone()));
        cx.spawn(async move |view, cx| {
            let task_key = key.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut old_window = old_window;
                    if old_window.as_ref().is_some_and(|old| {
                        old.key.presentation == task_key.presentation
                            && old.key.start == task_key.start
                            && old.key.end == task_key.end
                            && old.key.blocks == task_key.blocks
                    }) {
                        // Selection and tag visibility do not change commit text.
                        // Retain the page, formatted text and geometry verbatim.
                        let mut cached = old_window.take().unwrap();
                        cancellation.check_cancelled()?;
                        let revision = (task_key.tags_visible, task_key.tags_rev);
                        let sparse = shown.decorations(revision, &tags);
                        if cached.key.selection != selection {
                            cached.selected_lane =
                                shown.window_selection(&task_key, &sparse, &cancellation)?;
                        }
                        if (cached.key.tags_visible, cached.key.tags_rev) != revision {
                            cached.cache.decorations.row_vms = (start..end)
                                .map(|row| {
                                    sparse.get(&row).cloned().unwrap_or_else(empty_decoration)
                                })
                                .collect();
                            cached.cache.decorations.request.tags_rev = task_key.tags_rev;
                            cached.decorations = sparse;
                        }
                        cached.key = task_key;
                        return Ok(cached);
                    }
                    let seed: FxHashMap<_, _> = old_window
                        .iter()
                        .flat_map(|window| window.cache.page.commits.iter().zip(&window.loaded))
                        .filter(|(_, loaded)| **loaded)
                        .map(|(commit, _)| commit)
                        .chain(bootstrap.iter().flat_map(|page| &page.commits))
                        .map(|commit| (commit.id.clone(), commit.clone()))
                        .collect();
                    let graph = shown.graph.window(context.clone(), &cancellation)?;
                    let window_rows = start - context.start..end - context.start;
                    gitcomet_core::history_perf::record(
                        gitcomet_core::history_perf::Work::TextWindowBuild,
                    );
                    let mut loaded = Vec::with_capacity(context.len());
                    let mut commits = Vec::with_capacity(context.len());
                    for row in context.clone() {
                        cancellation.check_cancelled()?;
                        let raw = shown.graph.projection.raw_position(row).unwrap();
                        let block = raw / HISTORY_BLOCK_SIZE * HISTORY_BLOCK_SIZE;
                        let fallback_id = std::cell::OnceCell::new();
                        let id = || {
                            fallback_id.get_or_init(|| {
                                shown.graph.projection.index.commit_id(raw).unwrap()
                            })
                        };
                        let commit = (range_snapshot.as_ref() == Some(&snapshot))
                            .then(|| {
                                ranges
                                    .get(&block)
                                    .and_then(|range| range.commits.get(raw - block))
                            })
                            .flatten()
                            .or_else(|| seed.get(id()));
                        loaded.push(commit.is_some());
                        commits.push(commit.cloned().unwrap_or_else(|| Commit {
                            id: id().clone(),
                            parent_ids: Default::default(),
                            summary: Arc::from(""),
                            author: Arc::from(""),
                            time: std::time::UNIX_EPOCH,
                        }));
                    }
                    let after = commits.split_off(window_rows.end);
                    let before = commits.drain(..window_rows.start).collect::<Vec<_>>();
                    let loaded = loaded[window_rows.clone()].to_vec();
                    let page = Arc::new(LogPage {
                        commits,
                        next_cursor: None,
                    });
                    let mut request = shown.key.clone();
                    request.log_source = Arc::as_ptr(&page) as usize;
                    request.detached_head_commit = shown
                        .head
                        .as_ref()
                        .map(|head| CommitId(head.clone().into()));
                    let is_stash_row = |row: usize| {
                        shown.stash_rows.contains_key(&row)
                            || shown.graph.projection.index.is_probable_stash(
                                shown.graph.projection.raw_position(row).unwrap(),
                            )
                    };
                    let mut row_vms: Vec<_> = page
                        .commits
                        .iter()
                        .enumerate()
                        .map(|(ix, commit)| {
                            if let Some(old) = &old_window
                                && old.cache.base.request.repo_id == shown.key.repo_id
                                && old.cache.base.request.branches_rev == shown.key.branches_rev
                                && old.cache.base.request.stashes_rev == shown.key.stashes_rev
                                && old.cache.base.request.head_branch_rev
                                    == shown.key.head_branch_rev
                                && old.cache.base.request.detached_head_commit
                                    == request.detached_head_commit
                                && let Some(&old_ix) =
                                    old.cache.base.visible_ix_by_commit.get(&commit.id)
                                && old.cache.page.commits.get(old_ix) == Some(commit)
                            {
                                return old.cache.base.row_vms[old_ix].clone();
                            }
                            let stash = shown
                                .stash_rows
                                .get(&(start + ix))
                                .map(|&ix| &shown.stashes[ix]);
                            let is_stash = stash.is_some() || is_stash_row(start + ix);
                            let summary = if is_stash {
                                gitcomet_core::history_find::stash_row_summary(
                                    stash.map(|stash| stash.message.as_ref()),
                                    &commit.summary,
                                )
                            } else {
                                &commit.summary
                            };
                            HistoryBaseRowVm {
                                author: HistoryAuthorVm::new(commit.author.clone().into()),
                                author_run_interior: false,
                                summary: HistoryTextVm::new(
                                    if summary == commit.summary.as_ref() {
                                        commit.summary.clone().into()
                                    } else {
                                        SharedString::new(summary)
                                    },
                                ),
                                when: HistoryWhenVm::deferred(commit.time),
                                short_sha: HistoryShortShaVm::new(commit.id.as_ref()),
                                is_head: shown.head.as_deref() == Some(commit.id.as_ref()),
                                is_stash,
                            }
                        })
                        .collect();
                    let context_commits = before.iter().chain(&page.commits).chain(&after);
                    let row_of: FxHashMap<_, _> = context_commits
                        .clone()
                        .enumerate()
                        .map(|(ix, commit)| (&commit.id, ix))
                        .collect();
                    let run_rows = context_commits
                        .zip(graph.rows.iter())
                        .enumerate()
                        .map(|(ix, (commit, graph))| HistoryAuthorRunRow {
                            commit,
                            graph,
                            is_stash: if window_rows.contains(&ix) {
                                row_vms[ix - window_rows.start].is_stash
                            } else {
                                is_stash_row(context.start + ix)
                            },
                        })
                        .collect::<Vec<_>>();
                    let interiors =
                        history_author_run_interiors(&run_rows, |id| row_of.get(id).copied());
                    for (row, interior) in row_vms.iter_mut().zip(&interiors[window_rows.clone()]) {
                        row.author_run_interior = *interior;
                    }
                    let base = shown.window_base(
                        request.clone(),
                        &page,
                        &graph.rows[window_rows.clone()],
                        row_vms,
                    );
                    let sparse =
                        shown.decorations((task_key.tags_visible, task_key.tags_rev), &tags);
                    let decorations = HistoryDecorationCache {
                        request: HistoryDecorationCacheRequest {
                            base_request: request,
                            head_branch_rev: shown.key.head_branch_rev,
                            detached_head_commit: shown
                                .head
                                .as_ref()
                                .map(|head| CommitId(head.clone().into())),
                            branches_rev: shown.key.branches_rev,
                            remote_branches: shown.key.remote_branches.clone(),
                            tags_rev: task_key.tags_rev,
                        },
                        row_vms: (start..end)
                            .map(|row| sparse.get(&row).cloned().unwrap_or_else(empty_decoration))
                            .collect(),
                        // Indexed attribution is already carried in graph.labels.
                        branch_names: Arc::from([]),
                    };
                    Ok::<_, gitcomet_core::error::Error>(WindowCache {
                        start,
                        cache: HistoryCache {
                            page,
                            base,
                            decorations,
                        },
                        loaded,
                        labels: graph.labels[window_rows].into(),
                        selected_lane: shown.window_selection(&task_key, &sparse, &cancellation)?,
                        decorations: sparse,
                        presentation: shown,
                        _blocks: task_key
                            .blocks
                            .iter()
                            .filter_map(|(start, identity)| {
                                ranges
                                    .get(start)
                                    .filter(|range| Arc::as_ptr(range) as usize == *identity)
                                    .cloned()
                            })
                            .collect(),
                        key: task_key,
                    })
                })
                .await;
            if completion_cancellation.is_cancelled() {
                return;
            }
            let _ = view.update(cx, |this, cx| {
                if this
                    .indexed
                    .window_building
                    .as_ref()
                    .is_none_or(|(request, _)| request != &key)
                {
                    return;
                }
                this.indexed.window_building = None;
                if let Ok(window) = result {
                    if handoff {
                        if let Some(pending) = &mut this.indexed.pending
                            && Arc::as_ptr(&pending.presentation) as usize == key.presentation
                        {
                            pending.window = Some(window);
                        }
                    } else {
                        this.indexed.window = Some(Rc::new(window));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl HistoryView {
    pub(super) fn indexed_history_body(
        &mut self,
        focused: bool,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        let logical = self
            .scroll_interaction
            .borrow()
            .logical
            .clone()
            .expect("indexed viewport");
        let row_height = crate::view::rows::history_row_height(self.ui_scale());
        let range = logical.visible_range();
        // All physical coordinates remain local to the viewport. GPUI's f32
        // Pixels never represents millions of row heights.
        let rows = Self::render_history_rows(
            self,
            range.clone(),
            Some((logical.height, logical.within)),
            focused,
            cx,
        );
        let interaction = self.scroll_interaction.clone();
        let shown_repo = self.indexed.presentation.as_ref().map(|p| p.key.repo_id);
        let view = cx.entity().downgrade();
        let measure = gpui::canvas(
            move |bounds, window, _cx| {
                let mut state = interaction.borrow_mut();
                state.viewport_bounds = shown_repo.map(|repo_id| (repo_id, bounds));
                // Rows step by the height layout gives them, or they drift 1px apart.
                let row = f64::from(f32::from(window.pixel_snap(row_height)));
                state.snapped_row_height = Some((row_height, row));
                if let Some(logical) = &mut state.logical {
                    let height = f64::from(f32::from(bounds.size.height));
                    if logical.viewport != height || logical.height != row {
                        let position = logical.top as f64 * row + logical.within.min(row);
                        logical.viewport = height;
                        logical.height = row;
                        logical.set_position(position);
                        let view = view.clone();
                        window.on_next_frame(move |_, cx| {
                            let _ = view.update(cx, |_, cx| cx.notify());
                        });
                    }
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        div()
            .id("history_main_scroll_container")
            .debug_selector(|| "indexed_history_viewport".to_owned())
            .relative()
            .h_full()
            .min_h(px(0.0))
            .overflow_hidden()
            .child(
                div()
                    .id("history_main")
                    .relative()
                    .h_full()
                    .mr(super::history_scrollbar_gutter())
                    .overflow_hidden()
                    .on_scroll_wheel(cx.listener(Self::history_wheel))
                    .child(measure)
                    .children(rows),
            )
            .child(
                components::Scrollbar::new(
                    "history_main_scrollbar",
                    super::scroll::HistoryScrollDriver {
                        view: cx.entity().downgrade(),
                        handle: self.history_scroll.clone(),
                        interaction: self.scroll_interaction.clone(),
                    },
                )
                .always_visible()
                .focus_on_press(self.history_panel_focus_handle.clone())
                .render(AppTheme::current(cx)),
            )
    }

    pub(in crate::view) fn retry_indexed_window(
        &self,
        repo_id: RepoId,
        snapshot: gitcomet_core::services::HistorySnapshot,
        block: Option<usize>,
    ) {
        let viewport = self
            .indexed
            .requested_blocks
            .as_ref()
            .filter(|(current, _)| current == &snapshot)
            .map_or_else(
                || HistoryViewport {
                    blocks: block.into_iter().collect(),
                    visible_count: usize::from(block.is_some()),
                },
                |(_, viewport)| viewport.clone(),
            );
        self.store
            .dispatch(Msg::IndexedHistory(Event::RequestViewport {
                repo_id,
                snapshot,
                viewport,
                retry: true,
            }));
    }

    pub(in crate::view) fn select_indexed_commit(
        &self,
        repo_id: RepoId,
        commit_id: CommitId,
        mode: gitcomet_state::msg::CommitSelectMode,
    ) -> bool {
        let Some(shown) = self
            .indexed
            .presentation
            .as_ref()
            .filter(|shown| shown.key.repo_id == repo_id)
        else {
            return false;
        };
        self.store.dispatch(Msg::IndexedHistory(Event::Select {
            request_id: None,
            repo_id,
            commit_id,
            mode,
            projection: shown.graph.projection.clone(),
        }));
        true
    }

    pub(super) fn scroll_indexed_to(&mut self, row: usize, center: bool) {
        if let Some(logical) = &mut self.scroll_interaction.borrow_mut().logical {
            let top = row as f64 * logical.height;
            let position = if center {
                top - (logical.viewport - logical.height) / 2.0
            } else if top < logical.position() {
                top
            } else if top + logical.height > logical.position() + logical.viewport {
                top + logical.height - logical.viewport
            } else {
                logical.position()
            };
            logical.set_position(position);
        }
    }

    /// Select the commit on a visible row of the indexed list the way
    /// clicking it would, and bring it into view: centred when
    /// `center_if_hidden` and it is off screen, otherwise scrolled only as far
    /// as needed.
    pub(in crate::view) fn select_indexed_commit_row(
        &mut self,
        repo_id: RepoId,
        visible_ix: usize,
        center_if_hidden: bool,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(id) = self
            .indexed
            .presentation
            .as_ref()
            .filter(|shown| shown.key.repo_id == repo_id)
            .and_then(|shown| shown.graph.projection.commit_id(visible_ix))
        else {
            return false;
        };
        let list_ix = self.indexed.plan.list_ix_for_visible(visible_ix);
        self.select_history_commit(
            repo_id,
            id,
            gitcomet_state::msg::CommitSelectMode::Single,
            None,
        );
        self.cancel_history_scroll_reveal();
        let center = center_if_hidden && !self.indexed_row_in_view(list_ix);
        self.scroll_indexed_to(list_ix, center);
        cx.notify();
        true
    }

    fn indexed_row_in_view(&self, row: usize) -> bool {
        self.scroll_interaction
            .borrow()
            .logical
            .as_ref()
            .is_some_and(|logical| {
                let top = row as f64 * logical.height;
                top >= logical.position()
                    && top + logical.height <= logical.position() + logical.viewport
            })
    }

    pub(super) fn indexed_position(&self) -> Option<IndexedPosition> {
        let shown = self.indexed.presentation.as_ref()?;
        let repo = self.active_repo()?;
        let plan = &self.indexed.plan;
        let selection = self.history_navigation_selection(repo);
        let current = match &selection {
            Some(HistoryPrimarySelection::Commit(id)) => shown
                .graph
                .projection
                .position(id.as_ref())
                .map(|row| plan.list_ix_for_visible(row)),
            Some(HistoryPrimarySelection::WorkingTree) => Some(0),
            Some(HistoryPrimarySelection::Worktree(path)) => Some(
                self.indexed
                    .worktrees
                    .iter()
                    .position(|summary| summary.path == *path)
                    .and_then(|ix| plan.list_ix_for_worktree(ix))?,
            ),
            None => None,
        };
        let unlisted_commit =
            current.is_none() && matches!(selection, Some(HistoryPrimarySelection::Commit(_)));
        let total = plan.list_len(shown.graph.projection.len());
        (total > 0).then_some(IndexedPosition {
            current,
            unlisted_commit,
            total,
        })
    }

    pub(super) fn select_indexed_by_rows(
        &mut self,
        direction: i8,
        rows: usize,
        paging: bool,
        step: super::HistoryStep,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(position) = self.indexed_position() else {
            return false;
        };
        let Some(row) = position.destination(&self.indexed.plan, direction, rows, paging, step)
        else {
            return false;
        };
        // Holding a key at either end must not re-select the same row.
        if position.current == Some(row) {
            return true;
        }
        let Some(repo_id) = self.active_repo_id() else {
            return false;
        };
        match self.indexed.plan.row_at(row) {
            Some(HistoryListRow::Commit { visible_ix }) => {
                return self.select_indexed_commit_row(repo_id, visible_ix, false, cx);
            }
            Some(HistoryListRow::WorkingTreeSummary) => {
                self.select_working_tree_summary_row(repo_id, cx)
            }
            Some(HistoryListRow::WorktreeUncommitted { worktree_ix, .. }) => {
                if let Some(summary) = self.indexed.worktrees.get(worktree_ix) {
                    let path = summary.path.clone();
                    let request_id = Some(self.note_history_selection(
                        repo_id,
                        HistoryPrimarySelection::Worktree(path.clone()),
                    ));
                    self.store.dispatch(Msg::SelectWorktreeUncommitted {
                        request_id,
                        repo_id,
                        path,
                    });
                }
            }
            _ => return false,
        }
        self.cancel_history_scroll_reveal();
        self.scroll_indexed_to(row, false);
        cx.notify();
        true
    }

    pub(super) fn reveal_indexed(&mut self, cx: &mut gpui::Context<Self>) -> bool {
        let Some(shown) = self.indexed.presentation.as_ref() else {
            return false;
        };
        let Some(pending) = self.pending_history_reveal.clone() else {
            return true;
        };
        if Some(pending.repo_id) != self.active_repo_id() {
            self.cancel_history_scroll_reveal();
            return true;
        }
        if pending.repo_id != shown.key.repo_id {
            return true;
        }
        if let Some(visible) = shown
            .graph
            .projection
            .index
            .resolve_reference(pending.commit_id.as_ref())
            .and_then(|row| shown.graph.projection.visible_position(row))
        {
            let row = pending
                .worktree_path()
                .and_then(|path| {
                    self.indexed
                        .worktrees
                        .iter()
                        .position(|summary| summary.path == path)
                })
                .and_then(|ix| self.indexed.plan.list_ix_for_worktree(ix))
                .unwrap_or_else(|| self.indexed.plan.list_ix_for_visible(visible));
            let resolved_id = shown.graph.projection.commit_id(visible).unwrap();
            if let HistoryRevealTarget::LinkedWorktree(path) = &pending.target {
                self.store.dispatch(Msg::SelectWorktreeUncommitted {
                    request_id: None,
                    repo_id: pending.repo_id,
                    path: path.clone(),
                });
            } else if pending.target != HistoryRevealTarget::OpeningTip {
                self.select_indexed_commit(
                    pending.repo_id,
                    resolved_id,
                    gitcomet_state::msg::CommitSelectMode::Single,
                );
            }
            self.scroll_indexed_to(row, true);
            self.cancel_history_scroll_reveal();
            cx.notify();
        } else {
            let (repo_focused, snapshot_current) =
                self.active_repo().map_or((false, false), |repo| {
                    (
                        !repo.history_state.history_focus.is_empty(),
                        repo.history_state.log_snapshot.as_ref()
                            == Some(&shown.graph.projection.index.snapshot),
                    )
                });
            match indexed_reveal_miss(
                pending.fallback_scope,
                shown.key.history_scope,
                !shown.key.history_focus.is_empty(),
                repo_focused,
                snapshot_current,
            ) {
                IndexedRevealMiss::ClearFocus => self.store.dispatch(HistoryFilterMsg::SetFocus {
                    repo_id: pending.repo_id,
                    focus: Default::default(),
                }),
                IndexedRevealMiss::WidenScope(scope) => {
                    self.retry_missed_reveal(&pending, Some(scope));
                }
                IndexedRevealMiss::NotFound => {
                    if self.retry_missed_reveal(&pending, None) {
                        return true;
                    }
                    if let HistoryRevealTarget::Tag(tag) = &pending.target {
                        self.note_tag_not_in_log(tag, cx);
                    }
                    self.cancel_history_scroll_reveal();
                }
                IndexedRevealMiss::Wait => {}
            }
        }
        true
    }
}

/// What an indexed reveal does when the shown log lacks its commit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum IndexedRevealMiss {
    /// A focus walks only its own refs in every scope: drop it first, as the
    /// paged log does.
    ClearFocus,
    WidenScope(LogScope),
    /// Every scope was searched, unfocused, and the whole log is indexed.
    NotFound,
    /// The log that could hold it is still being indexed.
    Wait,
}

fn indexed_reveal_miss(
    fallback_scope: Option<LogScope>,
    shown_scope: LogScope,
    shown_focused: bool,
    repo_focused: bool,
    snapshot_current: bool,
) -> IndexedRevealMiss {
    if fallback_scope.is_some() && shown_focused {
        return if repo_focused {
            IndexedRevealMiss::ClearFocus
        } else {
            IndexedRevealMiss::Wait
        };
    }
    match fallback_scope.filter(|scope| *scope != shown_scope) {
        Some(scope) => IndexedRevealMiss::WidenScope(scope),
        None if snapshot_current => IndexedRevealMiss::NotFound,
        None => IndexedRevealMiss::Wait,
    }
}

#[cfg(test)]
mod reveal_miss_tests {
    use super::*;

    /// A commit the focus hides is not "on no branch": the focus goes first,
    /// then the scope widens, and only a whole unfocused log says not found.
    #[test]
    fn a_focus_is_cleared_before_a_reveal_gives_up() {
        let all = Some(LogScope::AllBranches);
        assert_eq!(
            indexed_reveal_miss(all, LogScope::AllBranches, true, true, true),
            IndexedRevealMiss::ClearFocus
        );
        assert_eq!(
            indexed_reveal_miss(all, LogScope::AllBranches, true, false, true),
            IndexedRevealMiss::Wait,
            "the unfocused log is on its way"
        );
        assert_eq!(
            indexed_reveal_miss(all, LogScope::CurrentBranch, false, false, true),
            IndexedRevealMiss::WidenScope(LogScope::AllBranches)
        );
        assert_eq!(
            indexed_reveal_miss(all, LogScope::AllBranches, false, false, true),
            IndexedRevealMiss::NotFound
        );
        assert_eq!(
            indexed_reveal_miss(all, LogScope::AllBranches, false, false, false),
            IndexedRevealMiss::Wait
        );
        assert_eq!(
            indexed_reveal_miss(None, LogScope::CurrentBranch, true, true, true),
            IndexedRevealMiss::NotFound,
            "a reveal with no fallback stays in the log it was asked in"
        );
    }
}

#[cfg(test)]
mod cache_regressions {
    use super::*;
    use gitcomet_core::history_index::HistoryIndexBuilder;
    use gitcomet_core::history_perf::{self, Work};
    use gitcomet_core::services::HistorySnapshot;

    fn block_index(count: usize) -> HistoryIndexHandle {
        let mut builder =
            HistoryIndexBuilder::new(HistorySnapshot("blocks".into()), LogScope::AllBranches, 20)
                .unwrap();
        for row in 0..count {
            let mut id = [0u8; 20];
            id[..8].copy_from_slice(&(row as u64 + 1).to_be_bytes());
            builder.push(&id, std::iter::empty(), false).unwrap();
        }
        builder.finish(&CancellationToken::new()).unwrap()
    }

    #[test]
    fn scrolling_into_a_prefetched_block_changes_its_priority() {
        let index = block_index(2 * HISTORY_BLOCK_SIZE);
        let projection = gitcomet_core::history_index::HistoryProjection::new(index, Vec::new());
        let screen = HISTORY_BLOCK_SIZE / 4;
        let mut logical =
            super::super::scroll::LogicalViewport::new(projection.len(), 1.0, (screen - 1) as f64);
        logical.set_position((HISTORY_BLOCK_SIZE - screen) as f64);
        let before = viewport_blocks(&projection, logical.visible_range(), &logical);
        logical.set_position(logical.position() + 1.0);
        let after = viewport_blocks(&projection, logical.visible_range(), &logical);
        assert_eq!(before.blocks, [0, HISTORY_BLOCK_SIZE]);
        assert_eq!(before.blocks, after.blocks);
        assert_eq!((before.visible_count, after.visible_count), (1, 2));
    }

    #[test]
    fn block_stepping_matches_a_row_by_row_scan_across_hidden_rows() {
        let count = 5_000usize;
        let index = block_index(count);
        let mut random = 0x1234_5678_9abc_def1u64;
        let mut next = move || {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random
        };
        for hidden_count in [0usize, 1, 37, 900] {
            let hidden: Vec<u32> = (0..hidden_count)
                .map(|_| (next() % count as u64) as u32)
                .collect();
            let projection =
                gitcomet_core::history_index::HistoryProjection::new(index.clone(), hidden);
            for _ in 0..200 {
                let start = (next() % projection.len() as u64) as usize;
                let end = (start + (next() % 700) as usize).min(projection.len() + 3);
                let mut expected = Vec::new();
                for row in start..end {
                    if let Some(raw) = projection.raw_position(row) {
                        let block = raw / HISTORY_BLOCK_SIZE * HISTORY_BLOCK_SIZE;
                        if !expected.contains(&block) {
                            expected.push(block);
                        }
                    }
                }
                let mut actual = Vec::new();
                push_blocks_for_visible_range(&projection, start..end, &mut actual);
                assert_eq!(
                    actual, expected,
                    "hidden={hidden_count} range={start}..{end}"
                );
            }
        }
    }

    #[test]
    fn indexed_history_warm_decorations_do_not_rebuild_ref_maps() {
        let mut builder =
            HistoryIndexBuilder::new(HistorySnapshot("refs".into()), LogScope::AllBranches, 20)
                .unwrap();
        for row in 0..100u8 {
            builder.push(&[row; 20], std::iter::empty(), false).unwrap();
        }
        let index = builder.finish(&CancellationToken::new()).unwrap();
        let head = index.commit_id(0).unwrap();
        let branches = Arc::new(vec![Branch {
            name: "main".into(),
            target: head.clone(),
            upstream: None,
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        }]);
        let graph = Arc::new(
            IndexedGraph::build(
                index,
                &branches,
                &[],
                &[],
                Some("main"),
                Some(head.as_ref()),
                &CancellationToken::new(),
            )
            .unwrap(),
        );
        let key = HistoryBaseCacheRequest {
            repo_id: RepoId(1),
            history_scope: LogScope::AllBranches,
            log_source: 0,
            history_author_filter: None,
            history_focus: Default::default(),
            head_branch_rev: 1,
            detached_head_commit: None,
            head_branch_target: Some(head.clone()),
            branches_rev: 1,
            remote_branches: HistoryRemoteBranchesKey {
                rev: 1,
                hidden: Default::default(),
            },
            stashes_rev: 1,
            graph_style: Default::default(),
        };
        let presentation = Presentation {
            key,
            graph,
            head: Some(head.as_ref().into()),
            branches,
            remotes: Arc::new(Vec::new()),
            stashes: Arc::new(Vec::new()),
            head_branch: Some("main".into()),
            decorations: Default::default(),
            stash_rows: Default::default(),
        };
        let tags: Vec<_> = (0..40_000)
            .map(|row| Tag {
                name: format!("v{row}"),
                target: presentation.graph.projection.commit_id(row % 100).unwrap(),
                created: None,
            })
            .collect();
        let _capture = history_perf::capture();
        let first = presentation.decorations((true, 0), &tags);
        assert_eq!(history_perf::count(Work::DecorationBuild), 1);
        for _ in 0..10 {
            assert!(Arc::ptr_eq(
                &first,
                &presentation.decorations((true, 0), &tags)
            ));
        }
        assert_eq!(history_perf::count(Work::DecorationBuild), 1);
        assert_eq!(first.len(), 100);
        assert_eq!(first[&0].tag_names.len(), 400);
        let before = presentation
            .graph
            .window(0..40, &CancellationToken::new())
            .unwrap();
        let hidden = presentation.decorations((false, 0), &[]);
        assert!(hidden.values().all(|row| row.tag_names.is_empty()));
        let after = presentation
            .graph
            .window(0..40, &CancellationToken::new())
            .unwrap();
        assert!(Arc::ptr_eq(&before.rows, &after.rows));
        assert_eq!(history_perf::count(Work::DecorationBuild), 2);
    }
}

#[cfg(test)]
mod cancellation_tests {
    use super::super::tests::{install_index, refresh};
    use super::*;

    fn finish_background_before_publication(cx: &gpui::VisualTestContext) {
        while cx.dispatcher.scheduler().pending_task_counts().1 == 0 {
            assert!(
                cx.dispatcher.tick(false),
                "history computation must be queued"
            );
        }
        while cx.dispatcher.tick(true) {}
    }

    #[gpui::test]
    fn cancelled_graph_completion_preserves_a_same_key_replacement(cx: &mut gpui::TestAppContext) {
        let (index, commits) = refresh::indexed_fixture(500);
        let (view, cx, mut state, store) = refresh::mount(
            cx,
            Arc::new(LogPage {
                commits: commits[..200].to_vec(),
                next_cursor: None,
            }),
        );
        install_index(&mut state, index);
        store.replace_snapshot_for_test(Arc::new(state.clone()));
        let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
        cx.update(|_, app| {
            history.update(app, |history, cx| {
                history.state = Arc::new(state);
                history.ensure_indexed_history(cx);
            })
        });
        finish_background_before_publication(cx);
        cx.update(|_, app| {
            history.update(app, |history, _| {
                let (key, cancelled) = history.indexed.building.as_ref().unwrap().clone();
                cancelled.cancel();
                history.indexed.building = Some((key, CancellationToken::new()));
            })
        });
        cx.run_until_parked();
        cx.update(|_, app| {
            let history = history.read(app);
            assert!(
                history.indexed.building.is_some(),
                "cancelled completion must not clear its replacement"
            );
            assert!(
                history.indexed.pending.is_none(),
                "cancelled graph must not be published"
            );
        });
    }

    fn indexed_history(
        cx: &mut gpui::TestAppContext,
    ) -> (gpui::Entity<HistoryView>, &mut gpui::VisualTestContext) {
        let (index, commits) = refresh::indexed_fixture(500);
        let (view, cx, mut state, store) = refresh::mount(
            cx,
            Arc::new(LogPage {
                commits: commits[..200].to_vec(),
                next_cursor: None,
            }),
        );
        install_index(&mut state, index);
        store.replace_snapshot_for_test(Arc::new(state.clone()));
        let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
        cx.update(|_, app| {
            history.update(app, |history, cx| {
                history.state = Arc::new(state);
                history.ensure_indexed_history(cx);
            })
        });
        cx.run_until_parked();
        cx.update(|_, app| history.update(app, |history, cx| history.apply_indexed_history(cx)));
        cx.run_until_parked();
        cx.update(|_, app| history.update(app, |history, cx| history.apply_indexed_history(cx)));
        (history, cx)
    }

    #[gpui::test]
    fn displayed_selection_changes_while_a_new_window_loads(cx: &mut gpui::TestAppContext) {
        let (history, cx) = indexed_history(cx);
        let (next, _) = refresh::indexed_fixture(510);
        cx.update(|_, app| {
            history.update(app, |history, cx| {
                let mut state = (*history.state).clone();
                install_index(&mut state, next);
                history.state = Arc::new(state);
                history.scroll_interaction.borrow_mut().dragging = true;
                history.ensure_indexed_history(cx);
            });
        });
        cx.run_until_parked();
        cx.update(|_, app| {
            history.update(app, |history, cx| {
                history.scroll_interaction.borrow_mut().dragging = false;
                history.apply_indexed_history(cx);
                let pending = history.indexed.pending.as_ref().unwrap();
                let mapping = pending.cancellation.clone();
                let loading = history.indexed.window_building.as_ref().unwrap().1.clone();
                let window = history.indexed.window.as_ref().unwrap();
                assert!(window.selected_lane.is_none());
                let id = window.cache.page.commits[1].id.clone();
                let mut state = (*history.state).clone();
                state.repos[0].history_state.selected_commit = Some(id);
                history.state = Arc::new(state);
                history.prepare_indexed_window(cx);
                let window = history.indexed.window.as_ref().unwrap();
                assert!(window.selected_lane.is_some());
                assert!(!mapping.is_cancelled());
                assert!(!loading.is_cancelled());
            });
        });
    }

    #[gpui::test]
    fn returning_to_a_visible_row_cancels_the_offscreen_request(cx: &mut gpui::TestAppContext) {
        let (history, cx) = indexed_history(cx);
        cx.update(|_, app| {
            history.update(app, |history, cx| {
                let select =
                    |history: &mut HistoryView, cx: &mut gpui::Context<HistoryView>, ix| {
                        let shown = history.indexed.presentation.as_ref().unwrap();
                        let mut state = (*history.state).clone();
                        state.repos[0].history_state.selected_commit =
                            shown.graph.projection.commit_id(ix);
                        history.state = Arc::new(state);
                        history.prepare_indexed_window(cx);
                        history
                            .indexed
                            .window
                            .as_ref()
                            .unwrap()
                            .selected_lane
                            .clone()
                    };
                let first = select(history, cx, 1).unwrap();
                assert!(history.indexed.window_building.is_none());
                assert!(select(history, cx, 450).is_none());
                let task = history.indexed.window_building.as_ref().unwrap().1.clone();
                assert_eq!(select(history, cx, 1), Some(first));
                assert!(task.is_cancelled());
                assert!(history.indexed.window_building.is_none());
            });
        });
    }

    #[gpui::test]
    fn cancelled_window_completion_preserves_a_same_key_replacement(cx: &mut gpui::TestAppContext) {
        let (history, cx) = indexed_history(cx);
        let shown = cx.update(|_, app| {
            history.update(app, |history, cx| {
                let shown = history
                    .indexed
                    .window
                    .clone()
                    .expect("initial indexed window");
                {
                    let mut scroll = history.scroll_interaction.borrow_mut();
                    let logical = scroll.logical.as_mut().unwrap();
                    logical.set_position(300.0 * logical.height);
                }
                history.prepare_indexed_window(cx);
                shown
            })
        });
        finish_background_before_publication(cx);
        cx.update(|_, app| {
            history.update(app, |history, cx| {
                let (key, cancelled) = history.indexed.window_building.as_ref().unwrap().clone();
                let mut state = (*history.state).clone();
                state.repos[0].history_state.log_snapshot = None;
                history.state = Arc::new(state);
                history.ensure_indexed_history(cx);
                assert!(
                    !cancelled.is_cancelled(),
                    "waiting for a new index must keep the displayed window's work"
                );
                cancelled.cancel();
                history.indexed.window_building = Some((key, CancellationToken::new()));
            })
        });
        cx.run_until_parked();
        cx.update(|_, app| {
            let history = history.read(app);
            assert!(
                history.indexed.window_building.is_some(),
                "cancelled completion must not clear its replacement"
            );
            assert!(
                Rc::ptr_eq(&shown, history.indexed.window.as_ref().unwrap()),
                "cancelled window must not replace the displayed window"
            );
        });
    }
}
