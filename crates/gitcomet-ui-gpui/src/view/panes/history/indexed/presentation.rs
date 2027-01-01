//! The refs, graph and labels that must move together when a new indexed
//! snapshot is ready. Building them runs outside the UI thread.

use super::{
    HistoryBaseCache, HistoryBaseCacheRequest, HistoryBaseRowVm, HistoryDecorationCache,
    HistoryDecorationCacheRequest, HistoryDecorationRowVm, HistoryLaneSelection,
    HistoryVisibleIndices, IndexedGraph, WindowKey, history_lane_selection,
};
use crate::view::caches::{
    build_history_branch_chips_by_target, build_history_branch_ref_items_by_target,
    build_history_branch_text_by_target, build_history_tag_names_by_target,
    history_ref_items_from_displayed_refs,
};
use crate::view::{history_graph, lane_colors::BranchLaneColors};
use gitcomet_core::domain::{Branch, LogPage, RemoteBranch, StashEntry, Tag};
use gitcomet_core::history_index::HistoryIndexHandle;
use gitcomet_core::services::{CancellationToken, Result};
use gitcomet_state::model::RepoState;
use rustc_hash::FxHashMap;
use std::sync::Arc;

pub(super) type DecorationsByRow = Arc<FxHashMap<usize, HistoryDecorationRowVm>>;
type PreparedDecorations = ((bool, u64), DecorationsByRow);

#[derive(Eq, PartialEq)]
pub(super) struct PresentationRefs {
    pub(super) colors: Arc<BranchLaneColors>,
    pub(super) branches: Arc<Vec<Branch>>,
    pub(super) remotes: Arc<Vec<RemoteBranch>>,
    pub(super) stashes: Arc<Vec<StashEntry>>,
    pub(super) head_branch: Option<String>,
}

impl PresentationRefs {
    pub(super) fn capture(repo: &RepoState, colors: Arc<BranchLaneColors>) -> Self {
        Self {
            colors,
            branches: repo.branches.ready().cloned().unwrap_or_default(),
            remotes: repo.history_remote_branches(),
            stashes: repo.stashes.ready().cloned().unwrap_or_default(),
            head_branch: repo.head_branch.ready().cloned(),
        }
    }
}

pub(in crate::view) struct Presentation {
    pub key: HistoryBaseCacheRequest,
    pub graph: Arc<IndexedGraph>,
    pub head: Option<String>,
    pub(super) refs: PresentationRefs,
    decorations: std::sync::Mutex<Option<PreparedDecorations>>,
    pub(super) stash_rows: FxHashMap<usize, usize>,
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
    pub(in crate::view::panes::history) fn find_request(
        &self,
        query: gitcomet_core::history_find::HistoryFindQuery,
    ) -> gitcomet_state::history_find::HistoryFindRequest {
        gitcomet_state::history_find::HistoryFindRequest {
            query,
            projection: self.graph.projection.clone(),
            stashes_rev: self.key.stashes_rev,
            stashes: self.refs.stashes.clone(),
        }
    }

    pub(super) fn build(
        key: HistoryBaseCacheRequest,
        index: HistoryIndexHandle,
        refs: PresentationRefs,
        previous: Option<&Self>,
        cancellation: &CancellationToken,
    ) -> Result<Self> {
        let head = match refs.head_branch.as_deref() {
            Some("HEAD") => key.detached_head_commit.as_ref(),
            Some(_) => key.head_branch_target.as_ref(),
            None => None,
        }
        .map(|id| id.as_ref().to_owned());
        let reusable = previous.filter(|old| {
            Arc::ptr_eq(&old.graph.projection.index, &index)
                && old.head == head
                && old.key.graph_style == key.graph_style
                && old.refs == refs
        });
        let graph = match reusable {
            Some(old) => old.graph.clone(),
            None => Arc::new(IndexedGraph::build_styled_reusing(
                index,
                &refs.branches,
                &refs.remotes,
                &refs.stashes,
                refs.head_branch.as_deref(),
                head.as_deref(),
                cancellation,
                previous.map(|old| old.graph.as_ref()),
                &key.graph_style,
            )?),
        };
        Ok(Self::new(key, graph, head, refs))
    }

    pub(super) fn new(
        key: HistoryBaseCacheRequest,
        graph: Arc<IndexedGraph>,
        head: Option<String>,
        refs: PresentationRefs,
    ) -> Self {
        let stash_rows = refs
            .stashes
            .iter()
            .enumerate()
            .filter_map(|(ix, stash)| {
                graph
                    .projection
                    .position(stash.id.as_ref())
                    .map(|row| (row, ix))
            })
            .collect();
        Self {
            key,
            graph,
            head,
            refs,
            stash_rows,
            decorations: Default::default(),
        }
    }

    pub(super) fn window_decorations(
        &self,
        request: HistoryBaseCacheRequest,
        window: &WindowKey,
        sparse: &DecorationsByRow,
    ) -> HistoryDecorationCache {
        HistoryDecorationCache {
            reserved_head: self.reserved_head().map(str::to_owned),
            request: HistoryDecorationCacheRequest {
                branch_colors: self.refs.colors.clone(),
                head_branch_rev: self.key.head_branch_rev,
                detached_head_commit: request.detached_head_commit.clone(),
                base_request: request,
                branches_rev: self.key.branches_rev,
                remote_branches: self.key.remote_branches.clone(),
                tags_rev: window.tags_rev,
            },
            row_vms: (window.start..window.end)
                .map(|row| sparse.get(&row).cloned().unwrap_or_else(empty_decoration))
                .collect(),
            // Indexed attribution is already carried in graph.labels.
            branch_names: Arc::from([]),
        }
    }

    pub(super) fn reserved_head(&self) -> Option<&str> {
        self.refs
            .head_branch
            .as_deref()
            .filter(|_| self.graph.has_reserved_head())
    }

    pub(super) fn window_selection(
        &self,
        key: &WindowKey,
        decorations: &FxHashMap<usize, HistoryDecorationRowVm>,
        cancellation: &CancellationToken,
    ) -> Result<Option<HistoryLaneSelection>> {
        let Some((row, worktree_color)) = key.selection else {
            return Ok(None);
        };
        let lane = self
            .graph
            .selected_lane(row, worktree_color, key.start, cancellation)?;
        Ok(history_lane_selection(lane, self.reserved_head(), |row| {
            decorations.get(&row)
        }))
    }

    pub(super) fn window_base(
        &self,
        request: HistoryBaseCacheRequest,
        page: &LogPage,
        rows: Arc<[history_graph::GraphRow]>,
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
            graph_rows: rows,
            commit_lanes: self.graph.commit_lanes.clone(),
            graph_routes: self.graph.routes.clone(),
            row_vms,
        }
    }

    pub(super) fn decorations(&self, revision: (bool, u64), tags: &[Tag]) -> DecorationsByRow {
        let mut cache = self.decorations.lock().unwrap();
        if let Some((key, rows)) = &*cache
            && *key == revision
        {
            return rows.clone();
        }
        gitcomet_core::history_perf::record(gitcomet_core::history_perf::Work::DecorationBuild);
        let head = self.head.as_deref();
        let branch = self.refs.head_branch.as_deref();
        let (mut texts, head_text) = build_history_branch_text_by_target(
            &self.refs.branches,
            &self.refs.remotes,
            branch,
            head,
        );
        let (mut chips, head_chips) = build_history_branch_chips_by_target(
            &self.refs.branches,
            &self.refs.remotes,
            branch,
            head,
        );
        let (mut refs, head_refs) = build_history_branch_ref_items_by_target(
            &self.refs.branches,
            &self.refs.remotes,
            branch,
            head,
        );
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
