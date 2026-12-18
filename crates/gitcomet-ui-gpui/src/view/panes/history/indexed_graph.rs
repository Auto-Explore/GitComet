use super::*;
use crate::view::lane_colors::{CommitLanes, LanePriority, LaneSeed, NodeRuns, preferred_color};
use crate::view::rows::history_graph_paint::LaneStart;
use gitcomet_core::history_index::{HistoryIndexHandle, HistoryProjection, MISSING_PARENT};
use gitcomet_core::services::{CancellationToken, Result};

pub(super) const CHECKPOINT_STRIDE: usize = 1_024;

#[derive(Clone, Debug)]
struct Checkpoint {
    walk: Arc<history_graph::GraphCheckpoint>,
    labels: Vec<SavedLabel>,
}

#[derive(Clone, Debug)]
struct SavedLabel {
    column: u16,
    label: u16,
    seeded: u32,
}

impl Checkpoint {
    fn restore(&self) -> WalkState {
        let mut labels = SmallVec::new();
        for saved in &self.labels {
            labels.resize(usize::from(saved.column) + 1, None);
            labels[usize::from(saved.column)] = Some((saved.label, saved.seeded));
        }
        WalkState {
            walk: self.walk.restore(),
            labels,
        }
    }
}

struct WalkState {
    walk: history_graph::GraphWalk,
    labels: cache_build::LaneLabels,
}

impl WalkState {
    fn checkpoint(&self, reusable: Option<&Checkpoint>) -> Checkpoint {
        let mut labels = Vec::with_capacity(self.labels.iter().flatten().count());
        labels.extend(self.labels.iter().enumerate().filter_map(|(col, label)| {
            label.map(|(label, seeded)| SavedLabel {
                column: col as u16,
                label,
                seeded,
            })
        }));
        Checkpoint {
            walk: reusable
                .map(|old| old.walk.clone())
                .unwrap_or_else(|| Arc::new(self.walk.checkpoint())),
            labels,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct WindowBounds {
    display: std::ops::Range<usize>,
    context: std::ops::Range<usize>,
}

#[derive(Clone)]
struct GeometryWindow {
    bounds: WindowBounds,
    rows: Arc<[history_graph::GraphRow]>,
    author_lanes: Arc<[Option<history_graph::AuthorLane>]>,
}

type SelectedSpan = (
    (usize, Option<history_graph::LaneColorIx>),
    Option<crate::view::rows::history_graph_paint::SelectedLane>,
);

/// Rows reachable from one integration branch tip. Reachability depends only
/// on the topology and the tip row, so rebuilds of the same index share it.
#[derive(Clone)]
struct Containment {
    label: u16,
    tip: u32,
    bits: Arc<[u64]>,
}

/// The rows reachable from the row `tip`, a bit for each row of the index.
fn reachable_rows(
    index: &HistoryIndexHandle,
    tip: u32,
    cancellation: &CancellationToken,
) -> Result<Arc<[u64]>> {
    gitcomet_core::history_perf::record(gitcomet_core::history_perf::Work::ContainmentWalk);
    let mut bits = vec![0u64; index.len().div_ceil(64)];
    let mut stack = vec![tip];
    let mut visits = 0usize;
    while let Some(raw) = stack.pop() {
        if raw == MISSING_PARENT {
            continue;
        }
        let raw = raw as usize;
        let mask = 1u64 << (raw % 64);
        if bits[raw / 64] & mask != 0 {
            continue;
        }
        bits[raw / 64] |= mask;
        stack.extend_from_slice(index.parents(raw));
        visits += 1;
        if visits.is_multiple_of(CHECKPOINT_STRIDE) {
            cancellation.check_cancelled()?;
        }
    }
    Ok(bits.into())
}

fn indexed_dotted_rows(
    index: &HistoryIndexHandle,
    tips: &FxHashSet<usize>,
    cancellation: &CancellationToken,
) -> Result<Arc<[bool]>> {
    let mut dotted = vec![true; index.len()];
    let mut pending: Vec<_> = tips.iter().copied().collect();
    let mut visited = 0usize;
    while let Some(row) = pending.pop() {
        if std::mem::replace(&mut dotted[row], false) {
            pending.extend(
                index
                    .parents(row)
                    .iter()
                    .filter(|&&parent| parent != MISSING_PARENT)
                    .map(|&parent| parent as usize),
            );
            visited += 1;
            if visited.is_multiple_of(CHECKPOINT_STRIDE) {
                cancellation.check_cancelled()?;
            }
        }
    }
    Ok(dotted.into())
}

/// Stash helper commits are absent from both the log and its lane coordinates.
fn history_projection(
    index: HistoryIndexHandle,
    stashes: &[StashEntry],
    cancellation: &CancellationToken,
) -> Result<HistoryProjection> {
    let mut hidden = Vec::new();
    let mut hide_helpers = |raw| -> Result<()> {
        cancellation.check_cancelled()?;
        hidden.extend(index.parents(raw).iter().skip(1).copied());
        Ok(())
    };
    if stashes.is_empty() {
        for &raw in index.probable_stash_rows() {
            hide_helpers(raw as usize)?;
        }
    } else {
        for stash in stashes {
            if let Some(raw) = index.position(stash.id.as_ref()) {
                hide_helpers(raw)?;
            }
        }
    }
    Ok(HistoryProjection::new(index, hidden))
}

pub(in crate::view) struct IndexedGraph {
    pub projection: HistoryProjection,
    pub(super) commit_lanes: Arc<CommitLanes>,
    pub(super) routes: Arc<history_graph::MergeRoutes>,
    checkpoints: Vec<Checkpoint>,
    /// Each branch tip's row and the colour its lane takes, in every scope.
    tip_colors: FxHashMap<usize, history_graph::LaneColorIx>,
    priority: LanePriority,
    /// The rows of the branch heads the scope draws, each starting a lane
    /// of its own.
    branch_heads: FxHashSet<usize>,
    main: Option<(usize, history_graph::LaneColorIx)>,
    line_tips: FxHashSet<usize>,
    dotted_rows: Arc<[bool]>,
    geometry_cache: Arc<std::sync::Mutex<Option<GeometryWindow>>>,
    direct_labels: FxHashMap<usize, u16>,
    branch_names: Vec<SharedString>,
    containment: Vec<Containment>,
    lane_spans: Arc<LaneSpans>,
    window_cache: std::sync::Mutex<Option<(WindowBounds, GraphWindow)>>,
    selection_cache: Arc<std::sync::Mutex<Option<SelectedSpan>>>,
}

#[derive(Default, Debug, Eq, PartialEq)]
struct LaneSpans {
    columns: Vec<Vec<LaneSpan>>,
    joins: Vec<(u32, history_graph::GraphEdge)>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct LaneSpan {
    first: u32,
    start: LaneStart,
    last: u32,
    color: history_graph::LaneColorIx,
}

#[derive(Clone)]
pub(in crate::view) struct GraphWindow {
    pub rows: Arc<[history_graph::GraphRow]>,
    pub labels: Arc<[Option<SharedString>]>,
    /// Compact connectivity for author initials, including both margins.
    pub author_lanes: Arc<[Option<history_graph::AuthorLane>]>,
}

impl LaneSpans {
    fn change(
        &mut self,
        col: usize,
        row: usize,
        lane: history_graph::LanePaint,
        len: usize,
        start: LaneStart,
    ) {
        let columns = &mut self.columns;
        columns.resize_with(columns.len().max(col + 1), Vec::new);
        let spans = &mut columns[col];
        if let Some(last) = spans.last_mut().filter(|span| span.last as usize >= row) {
            if lane.is_active() && start != LaneStart::Merge && last.color == lane.color_ix {
                return;
            }
            if last.first as usize == row {
                spans.pop();
            } else {
                last.last = row as u32 - 1;
            }
        }
        if lane.is_active() && row < len {
            spans.push(LaneSpan {
                first: row as u32,
                start,
                last: len as u32 - 1,
                color: lane.color_ix,
            });
        }
    }
}

impl IndexedGraph {
    #[cfg(test)]
    pub(super) fn cached_rows_for_test(&self) -> Arc<[history_graph::GraphRow]> {
        self.window_cache
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .1
            .rows
            .clone()
    }

    #[cfg(any(test, feature = "benchmarks"))]
    pub fn checkpoint_bytes(&self) -> usize {
        self.checkpoints.capacity() * std::mem::size_of::<Checkpoint>()
            + self
                .checkpoints
                .iter()
                .map(|checkpoint| {
                    checkpoint.walk.estimated_bytes()
                        + checkpoint.labels.capacity() * std::mem::size_of::<SavedLabel>()
                })
                .sum::<usize>()
    }

    /// Retained bytes of the selected-lane spans and sidebar icon lookups,
    /// including each column's vector header.
    #[cfg(any(test, feature = "benchmarks"))]
    pub fn lane_span_bytes(&self) -> usize {
        let nodes = match self.commit_lanes.as_ref() {
            CommitLanes::Indexed { nodes, .. } => std::mem::size_of_val(nodes.as_ref()),
            CommitLanes::Paged { .. } => 0,
        };
        nodes
            + self.lane_spans.columns.capacity() * std::mem::size_of::<Vec<LaneSpan>>()
            + self.lane_spans.joins.capacity()
                * std::mem::size_of::<(u32, history_graph::GraphEdge)>()
            + self
                .lane_spans
                .columns
                .iter()
                .map(|spans| spans.capacity() * std::mem::size_of::<LaneSpan>())
                .sum::<usize>()
    }

    /// Unused elements retained by the checkpoints, as element counts.
    #[cfg(test)]
    pub fn checkpoint_capacity_slack(&self) -> usize {
        self.checkpoints.capacity() - self.checkpoints.len()
            + self
                .checkpoints
                .iter()
                .map(|checkpoint| {
                    checkpoint.walk.lane_capacity_slack() + checkpoint.labels.capacity()
                        - checkpoint.labels.len()
                })
                .sum::<usize>()
    }

    #[cfg(any(test, feature = "benchmarks"))]
    pub fn build(
        index: HistoryIndexHandle,
        branches: &[Branch],
        remotes: &[RemoteBranch],
        stashes: &[StashEntry],
        head_branch: Option<&str>,
        head_id: Option<&str>,
        cancellation: &CancellationToken,
    ) -> Result<Self> {
        Self::build_reusing(
            index,
            branches,
            remotes,
            stashes,
            head_branch,
            head_id,
            cancellation,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    #[cfg(any(test, feature = "benchmarks"))]
    pub fn build_reusing(
        index: HistoryIndexHandle,
        branches: &[Branch],
        remotes: &[RemoteBranch],
        stashes: &[StashEntry],
        head_branch: Option<&str>,
        head_id: Option<&str>,
        cancellation: &CancellationToken,
        previous: Option<&Self>,
    ) -> Result<Self> {
        Self::build_styled_reusing(
            index,
            branches,
            remotes,
            stashes,
            head_branch,
            head_id,
            cancellation,
            previous,
            &HistoryGraphStyle::for_branches(branches, remotes),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn build_styled_reusing(
        index: HistoryIndexHandle,
        branches: &[Branch],
        remotes: &[RemoteBranch],
        stashes: &[StashEntry],
        head_branch: Option<&str>,
        head_id: Option<&str>,
        cancellation: &CancellationToken,
        previous: Option<&Self>,
        style: &HistoryGraphStyle,
    ) -> Result<Self> {
        let line_tips: FxHashSet<_> = style
            .remote_tips
            .iter()
            .filter_map(|id| index.position(id.as_ref()))
            .collect();
        let dotted_rows = match previous {
            Some(old)
                if Arc::ptr_eq(&old.projection.index, &index) && old.line_tips == line_tips =>
            {
                old.dotted_rows.clone()
            }
            _ => indexed_dotted_rows(&index, &line_tips, cancellation)?,
        };
        let projection = history_projection(index, stashes, cancellation)?;
        let branch_heads: FxHashSet<usize> =
            graph_branch_heads(projection.index.mode, branches, remotes)
                .filter_map(|id| projection.position(id))
                .collect();
        let tip_colors: FxHashMap<usize, history_graph::LaneColorIx> = style
            .tip_colors
            .by_commit
            .iter()
            .filter_map(|(id, color)| Some((projection.position(id)?, *color)))
            .collect();
        let (mut refs, head_refs) =
            build_history_branch_ref_items_by_target(branches, remotes, head_branch, head_id);
        if let (Some(head), Some(items)) = (head_id, head_refs) {
            refs.insert(head, items);
        }
        let tracked = branches
            .iter()
            .filter(|branch| branch.upstream.is_some())
            .map(|branch| branch.name.as_str())
            .collect();
        let mut names = Vec::new();
        let mut name_indices = FxHashMap::default();
        let mut direct_labels = FxHashMap::default();
        for (id, items) in refs {
            let Some(row) = projection.position(id) else {
                continue;
            };
            if let Some(name) = history_row_attribution_branch(&items, &tracked)
                && let Some(label) = intern_branch_name(&mut names, &mut name_indices, name)
            {
                direct_labels.insert(row, label);
            }
        }
        let mut containment = Vec::new();
        for (name, tip) in integration_branch_tips(branches, remotes) {
            let Some(raw) = projection.index.position(tip.as_ref()) else {
                continue;
            };
            let Some(label) = intern_branch_name(&mut names, &mut name_indices, &name) else {
                continue;
            };
            let reused = previous
                .filter(|old| Arc::ptr_eq(&old.projection.index, &projection.index))
                .and_then(|old| old.containment.iter().find(|old| old.tip == raw as u32))
                .map(|old| old.bits.clone());
            let bits = match reused {
                Some(bits) => bits,
                None => reachable_rows(&projection.index, raw as u32, cancellation)?,
            };
            containment.push(Containment {
                label,
                tip: raw as u32,
                bits,
            });
        }
        let main = head_id
            .and_then(|id| {
                projection
                    .position(id)
                    .map(|row| style.tip_colors.first_lane(row, id))
            })
            .or_else(|| {
                projection
                    .commit_id(0)
                    .map(|id| style.tip_colors.first_lane(0, id.as_ref()))
            });
        // Ref names/decorations can change without changing lane geometry. A new
        // head position (even at an existing commit) must invalidate geometry.
        let reusable = previous.filter(|old| {
            Arc::ptr_eq(&old.projection.index, &projection.index)
                && old.projection == projection
                && old.branch_heads == branch_heads
                && old.tip_colors == tip_colors
                && old.priority == style.tip_colors.priority
                && old.main == main
        });
        // Attribution is a function of the geometry inputs plus these three, so
        // when they all match the previous checkpoints already carry the labels
        // and the row replay can be skipped outright.
        let styled_geometry = reusable.filter(|old| {
            Arc::ptr_eq(&old.dotted_rows, &dotted_rows) || old.dotted_rows == dotted_rows
        });
        let labels_reusable = styled_geometry.filter(|old| {
            old.direct_labels == direct_labels
                && old.branch_names == names
                && old.containment.len() == containment.len()
                && old
                    .containment
                    .iter()
                    .zip(&containment)
                    .all(|(old, new)| old.label == new.label && old.tip == new.tip)
        });
        let mut graph = Self {
            commit_lanes: reusable
                .map(|old| old.commit_lanes.clone())
                .unwrap_or_else(|| {
                    Arc::new(CommitLanes::Indexed {
                        projection: projection.clone(),
                        nodes: Box::default(),
                    })
                }),
            projection,
            routes: styled_geometry
                .map(|old| old.routes.clone())
                .unwrap_or_default(),
            checkpoints: Vec::new(),
            tip_colors,
            priority: style.tip_colors.priority.clone(),
            branch_heads,
            main,
            line_tips,
            dotted_rows,
            geometry_cache: styled_geometry
                .map(|old| old.geometry_cache.clone())
                .unwrap_or_default(),
            direct_labels,
            branch_names: names,
            containment,
            lane_spans: reusable
                .map(|old| old.lane_spans.clone())
                .unwrap_or_default(),
            window_cache: Default::default(),
            selection_cache: styled_geometry
                .map(|old| old.selection_cache.clone())
                .unwrap_or_default(),
        };
        if let Some(old) = labels_reusable {
            graph.checkpoints = old.checkpoints.clone();
        } else {
            graph.build_checkpoints(reusable.is_none(), styled_geometry, cancellation)?;
        }
        cancellation.check_cancelled()?;
        Ok(graph)
    }

    fn build_checkpoints(
        &mut self,
        build_lanes: bool,
        styled_geometry: Option<&Self>,
        cancellation: &CancellationToken,
    ) -> Result<()> {
        let mut state = WalkState {
            walk: history_graph::GraphWalk::new(self.main),
            labels: SmallVec::new(),
        };
        if build_lanes && let Some((_, color)) = self.main {
            Arc::get_mut(&mut self.lane_spans)
                .unwrap()
                .columns
                .push(vec![LaneSpan {
                    first: 0,
                    start: LaneStart::Tip,
                    last: self.projection.len() as u32 - 1,
                    color,
                }]);
        }
        self.checkpoints
            .reserve_exact(self.projection.len().div_ceil(CHECKPOINT_STRIDE));
        let mut routes = styled_geometry
            .is_none()
            .then(history_graph::MergeRouteBuilder::default);
        let mut nodes = build_lanes.then(NodeRuns::default);
        for row in 0..self.projection.len() {
            if row.is_multiple_of(CHECKPOINT_STRIDE) {
                cancellation.check_cancelled()?;
                let saved = styled_geometry.map(|old| &old.checkpoints[row / CHECKPOINT_STRIDE]);
                self.checkpoints.push(state.checkpoint(saved));
            }
            if self
                .plain_step(row, &mut state, routes.as_mut(), nodes.as_mut())
                .is_some()
            {
                continue;
            }
            let (transition, _) = self.step(row, &mut state, false);
            if let Some(nodes) = &mut nodes {
                nodes.record(
                    &self.projection.index,
                    self.projection.raw_position(row).expect("graph row"),
                    transition.paint.node_col,
                    transition.paint.node_color_ix,
                );
            }
            if let Some(routes) = &mut routes {
                routes.visit(row, &transition, &state.walk);
            }
            if !build_lanes {
                continue;
            }
            let spans = Arc::get_mut(&mut self.lane_spans).expect("new geometry");
            let len = self.projection.len();
            for (col, lane) in transition.now {
                spans.change(col, row, lane, len, LaneStart::Tip);
            }
            if let Some(edge) = transition.paint.node_join() {
                spans.joins.push((row as u32, edge));
            }
            for (col, lane) in transition.next {
                let start = if transition.paint.starts_side_parent(
                    col,
                    lane,
                    self.main.map(|(_, color)| color),
                ) {
                    LaneStart::Merge
                } else {
                    LaneStart::Node
                };
                spans.change(col, row + 1, lane, len, start);
            }
        }
        if let Some(routes) = routes {
            self.routes = routes.finish();
        }
        if let Some(runs) = nodes {
            let Some(CommitLanes::Indexed { nodes, .. }) = Arc::get_mut(&mut self.commit_lanes)
            else {
                unreachable!("new indexed graph");
            };
            *nodes = runs.finish();
        }
        Ok(())
    }

    /// A row's place in the index and its visible parents below it.
    fn parents(&self, row: usize) -> (usize, SmallVec<[usize; 4]>, bool) {
        // One raw lookup per row; the parents map through the projection directly.
        let raw = self.projection.raw_position(row).expect("graph row");
        let raw_parents = self.projection.index.parents(raw);
        let parents = raw_parents
            .iter()
            .filter_map(|&parent| self.projection.visible_position(parent as usize))
            .filter(|&parent| parent > row)
            .collect();
        (raw, parents, raw_parents.len() > 1)
    }

    fn seed(&self, row: usize) -> LaneSeed {
        if let Some(&color) = self.tip_colors.get(&row) {
            return LaneSeed::Branch(color);
        }
        let raw = self.projection.raw_position(row).expect("graph row");
        let id = self.projection.index.id_bytes(raw).expect("indexed commit");
        LaneSeed::Commit(preferred_color(id))
    }

    fn step(
        &self,
        row: usize,
        state: &mut WalkState,
        materialize: bool,
    ) -> (history_graph::GraphTransition, Option<u16>) {
        let (raw, parents, merge) = self.parents(row);
        let transition = state.walk.styled_transition(
            row,
            &parents,
            merge,
            materialize,
            history_graph::GraphRowStyle {
                branch_head: self.branch_heads.contains(&row),
                dotted: self.dotted_rows[raw],
                tip_color: self.tip_colors.get(&row).copied(),
            },
            &self.priority,
            |row| self.seed(row),
        );
        let paint = &transition.paint;
        let label = self.label(
            row,
            raw,
            state,
            usize::from(paint.node_col),
            &paint.joins_in,
            &transition.next,
            transition.next_len,
        );
        (transition, label)
    }

    /// [`Self::step`] for a row nobody paints, where it is one that
    /// [`history_graph::GraphWalk::plain_step`] takes: `Some` with the row's
    /// label and continuing lane.
    fn plain_step(
        &self,
        row: usize,
        state: &mut WalkState,
        routes: Option<&mut history_graph::MergeRouteBuilder>,
        nodes: Option<&mut NodeRuns>,
    ) -> Option<(Option<u16>, history_graph::AuthorLane)> {
        if self.tip_colors.contains_key(&row) || self.branch_heads.contains(&row) {
            return None;
        }
        let (raw, parents, is_merge) = self.parents(row);
        if is_merge {
            return None;
        }
        let (col, color) = state
            .walk
            .plain_step(row, &parents, self.dotted_rows[raw])?;
        if let Some(routes) = routes {
            routes.arrive(row, col, col as u16, color);
        }
        if let Some(nodes) = nodes {
            nodes.record(&self.projection.index, raw, col as u16, color);
        }
        let width = state.walk.width();
        Some((
            self.label(row, raw, state, col, &[], &[], width),
            history_graph::AuthorLane {
                column: col as u16,
                color_ix: color,
            },
        ))
    }

    /// The branch a row is attributed to, from the lanes that reach its
    /// node, and with it the labels of the lanes that leave the row.
    fn label(
        &self,
        row: usize,
        raw: usize,
        state: &mut WalkState,
        node: usize,
        joins_in: &[history_graph::GraphEdge],
        next: &[(usize, history_graph::LanePaint)],
        next_len: usize,
    ) -> Option<u16> {
        let contained = self
            .containment
            .iter()
            .find(|set| set.bits[raw / 64] & (1u64 << (raw % 64)) != 0)
            .map(|set| set.label);
        let direct = contained.or_else(|| self.direct_labels.get(&row).copied());
        cache_build::advance_lane_labels(
            &mut state.labels,
            direct.map(|label| (label, row as u32)),
            node,
            joins_in,
            next_len,
            next.iter().copied(),
        )
    }

    pub(super) fn has_reserved_head(&self) -> bool {
        self.main.is_some_and(|(row, _)| row > 0)
    }

    pub fn selected_lane(
        &self,
        anchor: usize,
        worktree_color: Option<history_graph::LaneColorIx>,
        window_start: usize,
        cancellation: &CancellationToken,
    ) -> Result<Option<crate::view::rows::history_graph_paint::SelectedLane>> {
        let key = (anchor, worktree_color);
        let cached = self.selection_cache.lock().unwrap().clone();
        let absolute = if let Some((_, lane)) = cached.filter(|(cached_key, _)| *cached_key == key)
        {
            lane
        } else {
            let lane = self.selected_lane_absolute(anchor, worktree_color, cancellation)?;
            *self.selection_cache.lock().unwrap() = Some((key, lane.clone()));
            lane
        };
        Ok(absolute.map(|lane| lane.relative_to(window_start)))
    }

    fn selected_lane_absolute(
        &self,
        anchor: usize,
        worktree_color: Option<history_graph::LaneColorIx>,
        cancellation: &CancellationToken,
    ) -> Result<Option<crate::view::rows::history_graph_paint::SelectedLane>> {
        cancellation.check_cancelled()?;
        // Never evict a viewport to resolve a selection. An anchor outside
        // the cached rows needs just one independently replayed row.
        let cached = self
            .window_cache
            .lock()
            .unwrap()
            .as_ref()
            .filter(|(key, _)| key.display.contains(&anchor))
            .map(|(key, window)| (window.rows.clone(), anchor - key.display.start));
        let (rows, offset) = if let Some(cached) = cached {
            cached
        } else {
            let bounds = WindowBounds {
                display: anchor..anchor + 1,
                context: anchor..anchor + 1,
            };
            let window = self.walk_window(&bounds, None, cancellation)?;
            (window.rows, 0)
        };
        Ok(rows
            .get(offset)
            .map(|row| self.lane_for_row(anchor, row, worktree_color)))
    }

    pub(super) fn lane_for_row(
        &self,
        anchor: usize,
        row: &history_graph::GraphRow,
        worktree_color: Option<history_graph::LaneColorIx>,
    ) -> crate::view::rows::history_graph_paint::SelectedLane {
        use crate::view::rows::history_graph_paint as paint;
        let color = worktree_color.unwrap_or(row.node_color_ix);
        paint::selected_lane_span(
            row,
            &self.routes,
            anchor,
            worktree_color,
            |col, start| {
                let spans = self.lane_spans.columns.get(col)?;
                let ix = spans.partition_point(|span| (span.last as usize) < start);
                spans
                    .get(ix)
                    .filter(|span| span.first as usize <= start && span.color == color)
                    .map(|span| (span.first as usize, span.last as usize, span.start))
            },
            |row| {
                let joins = &self.lane_spans.joins;
                let ix = joins
                    .binary_search_by_key(&(row as u32), |(row, _)| *row)
                    .ok()?;
                Some(joins[ix].1)
            },
        )
    }

    #[cfg(any(test, feature = "benchmarks"))]
    pub fn window(
        &self,
        range: std::ops::Range<usize>,
        cancellation: &CancellationToken,
    ) -> Result<GraphWindow> {
        self.window_with_context(range.clone(), range, cancellation)
    }

    pub(super) fn window_with_context(
        &self,
        display: std::ops::Range<usize>,
        context: std::ops::Range<usize>,
        cancellation: &CancellationToken,
    ) -> Result<GraphWindow> {
        cancellation.check_cancelled()?;
        debug_assert!(context.start <= display.start && display.end <= context.end);
        let bounds = WindowBounds { display, context };
        if let Some((_, window)) = self
            .window_cache
            .lock()
            .unwrap()
            .as_ref()
            .filter(|(key, _)| *key == bounds)
        {
            return Ok(window.clone());
        }
        let geometry = self
            .geometry_cache
            .lock()
            .unwrap()
            .as_ref()
            .filter(|cached| cached.bounds == bounds)
            .cloned();
        let window = self.walk_window(&bounds, geometry, cancellation)?;
        *self.geometry_cache.lock().unwrap() = Some(GeometryWindow {
            bounds: bounds.clone(),
            rows: window.rows.clone(),
            author_lanes: window.author_lanes.clone(),
        });
        *self.window_cache.lock().unwrap() = Some((bounds, window.clone()));
        Ok(window)
    }

    /// Replay from a checkpoint as usual, retaining dense lanes and labels
    /// only for display rows. The context on either side decides initials.
    fn walk_window(
        &self,
        bounds: &WindowBounds,
        geometry: Option<GeometryWindow>,
        cancellation: &CancellationToken,
    ) -> Result<GraphWindow> {
        let start = bounds.context.start;
        let end = bounds.context.end.min(self.projection.len());
        let display = bounds.display.start..bounds.display.end.min(end);
        let mut labels = Vec::with_capacity(display.len());
        let mut rows = Vec::new();
        let mut author_lanes = Vec::new();
        if start < end {
            if geometry.is_none() {
                rows.reserve_exact(display.len());
                author_lanes.reserve_exact(end - start);
            }
            let checkpoint = start / CHECKPOINT_STRIDE;
            let mut state = self.checkpoints[checkpoint].restore();
            for row in checkpoint * CHECKPOINT_STRIDE..end {
                if row.is_multiple_of(128) {
                    cancellation.check_cancelled()?;
                }
                let paint = geometry.is_none() && display.contains(&row);
                let (label, lane) = if !paint
                    && let Some((label, lane)) = self.plain_step(row, &mut state, None, None)
                {
                    (label, Some(lane))
                } else {
                    let (transition, label) = self.step(row, &mut state, paint);
                    let lane = transition.paint.author_lane();
                    if paint {
                        rows.push(transition.paint);
                    }
                    (label, lane)
                };
                if row >= start && geometry.is_none() {
                    author_lanes.push(lane);
                }
                if display.contains(&row) {
                    labels.push(
                        label
                            .and_then(|label| self.branch_names.get(usize::from(label)))
                            .cloned(),
                    );
                }
            }
        }
        let (rows, author_lanes) = match geometry {
            Some(cached) => (cached.rows, cached.author_lanes),
            None => (rows.into(), author_lanes.into()),
        };
        Ok(GraphWindow {
            rows,
            labels: labels.into(),
            author_lanes,
        })
    }
}

/// Benchmark entry points use the same index, checkpoints and windows as the UI.
#[cfg(any(test, feature = "benchmarks"))]
pub struct IndexedHistoryFixture {
    count: usize,
    width: usize,
    hash_len: usize,
    index_peak_bytes: usize,
    graph: IndexedGraph,
}

#[cfg(any(test, feature = "benchmarks"))]
impl IndexedHistoryFixture {
    pub fn new(count: usize, width: usize, hash_len: usize) -> Self {
        let (index, index_peak_bytes) = Self::index(count, width, hash_len);
        let graph =
            IndexedGraph::build(index, &[], &[], &[], None, None, &CancellationToken::new())
                .unwrap();
        Self {
            count,
            width,
            hash_len,
            index_peak_bytes,
            graph,
        }
    }
    fn id(row: usize) -> [u8; 32] {
        let mut id = [0; 32];
        let mut seed = row as u64;
        for chunk in id.as_chunks_mut::<8>().0 {
            seed = seed.wrapping_add(0x9e3779b97f4a7c15);
            let mut value = seed;
            value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
            chunk.copy_from_slice(&(value ^ (value >> 31)).to_be_bytes());
        }
        id
    }
    fn index(count: usize, width: usize, hash_len: usize) -> (HistoryIndexHandle, usize) {
        use gitcomet_core::{history_index::HistoryIndexBuilder, services::HistorySnapshot};
        let mut builder = HistoryIndexBuilder::new(
            HistorySnapshot("indexed-benchmark".into()),
            LogScope::AllBranches,
            hash_len,
        )
        .unwrap();
        for row in 0..count {
            let parents: SmallVec<[[u8; 32]; 2]> = [row + width.max(1), row + 1]
                .into_iter()
                .enumerate()
                .filter(|&(ix, parent)| parent < count && (ix == 0 || (width > 1 && row % 37 == 0)))
                .map(|(_, row)| Self::id(row))
                .collect();
            builder
                .push(
                    &Self::id(row)[..hash_len],
                    parents.iter().map(|id| &id[..hash_len]),
                    false,
                )
                .unwrap();
        }
        let peak = builder.estimated_peak_bytes();
        (builder.finish(&CancellationToken::new()).unwrap(), peak)
    }
    pub fn build_index(&self) -> usize {
        Self::index(self.count, self.width, self.hash_len)
            .0
            .estimated_bytes()
    }
    pub fn build_graph(&self) -> usize {
        let graph = IndexedGraph::build(
            self.graph.projection.index.clone(),
            &[],
            &[],
            &[],
            None,
            None,
            &CancellationToken::new(),
        )
        .unwrap();
        graph.checkpoint_bytes()
    }
    pub fn window(&self, start: usize, rows: usize, selection: Option<usize>) -> usize {
        let start = start.min(self.count.saturating_sub(rows));
        let window = self
            .graph
            .window(
                start..(start + rows).min(self.count),
                &CancellationToken::new(),
            )
            .unwrap();
        if let Some(anchor) = selection {
            std::hint::black_box(
                self.graph
                    .selected_lane(anchor, None, start, &CancellationToken::new())
                    .unwrap(),
            );
        }
        std::hint::black_box(&window);
        window.rows.len()
    }
    pub fn retained_bytes(&self) -> usize {
        self.graph.projection.index.estimated_bytes()
    }
    pub fn estimated_index_peak_bytes(&self) -> usize {
        self.index_peak_bytes
    }
    pub fn checkpoint_bytes(&self) -> usize {
        self.graph.checkpoint_bytes()
    }
    pub fn lane_span_bytes(&self) -> usize {
        self.graph.lane_span_bytes()
    }
    pub fn clear_window(&self) {
        *self.graph.window_cache.lock().unwrap() = None;
        *self.graph.geometry_cache.lock().unwrap() = None;
    }
}

#[cfg(test)]
mod geometry_reuse_regressions {
    use super::*;

    #[test]
    fn indexed_history_reuses_geometry_when_tip_positions_and_colours_stay_the_same() {
        let fixture = IndexedHistoryFixture::new(2000, 64, 20);
        let index = fixture.graph.projection.index.clone();
        let cancel = CancellationToken::new();
        let head = index.commit_id(0).unwrap();
        let mut branches = vec![Branch {
            name: "feature".into(),
            target: head.clone(),
            upstream: None,
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        }];
        let first = IndexedGraph::build(
            index.clone(),
            &branches,
            &[],
            &[],
            Some("feature"),
            Some(head.as_ref()),
            &cancel,
        )
        .unwrap();
        let window = first.window(0..40, &cancel).unwrap();
        let same_color = "feature-19";
        assert_eq!(
            preferred_color(b"feature"),
            preferred_color(same_color.as_bytes())
        );
        branches[0].name = same_color.into();
        let next = IndexedGraph::build_reusing(
            index.clone(),
            &branches,
            &[],
            &[],
            Some(same_color),
            Some(head.as_ref()),
            &cancel,
            Some(&first),
        )
        .unwrap();
        assert!(Arc::ptr_eq(&first.lane_spans, &next.lane_spans));
        assert!(Arc::ptr_eq(&first.commit_lanes, &next.commit_lanes));
        assert!(Arc::ptr_eq(&first.routes, &next.routes));
        assert!(Arc::ptr_eq(
            &first.checkpoints[0].walk,
            &next.checkpoints[0].walk
        ));
        let renamed = next.window(0..40, &cancel).unwrap();
        assert!(Arc::ptr_eq(&window.rows, &renamed.rows));
        assert_eq!(
            renamed.labels[0].as_ref().map(|name| name.as_ref()),
            Some(same_color)
        );
        branches[0].name = "renamed".into();
        let recoloured = IndexedGraph::build_reusing(
            index.clone(),
            &branches,
            &[],
            &[],
            Some("renamed"),
            Some(head.as_ref()),
            &cancel,
            Some(&next),
        )
        .unwrap();
        let updated = recoloured.window(0..40, &cancel).unwrap();
        assert!(!Arc::ptr_eq(&next.commit_lanes, &recoloured.commit_lanes));
        assert_ne!(window.rows[0].node_color_ix, updated.rows[0].node_color_ix);
        assert_eq!(updated.rows[0].node_color_ix, preferred_color(b"renamed"));
        branches.push(Branch {
            name: "new".into(),
            target: index.commit_id(65).unwrap(),
            upstream: None,
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        });
        let changed = IndexedGraph::build_reusing(
            index,
            &branches,
            &[],
            &[],
            Some("renamed"),
            Some(head.as_ref()),
            &cancel,
            Some(&recoloured),
        )
        .unwrap();
        assert!(!Arc::ptr_eq(&recoloured.lane_spans, &changed.lane_spans));
        assert!(!Arc::ptr_eq(
            &recoloured.checkpoints[0].walk,
            &changed.checkpoints[0].walk
        ));
    }
}

#[cfg(test)]
mod benchmark_tests;
#[cfg(test)]
mod performance_regression_tests;
#[cfg(test)]
mod reuse_regression_tests;
#[cfg(test)]
mod tests;
