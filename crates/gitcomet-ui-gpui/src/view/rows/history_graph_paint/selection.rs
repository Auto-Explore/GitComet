//! A lane can change columns at a join. Its runs use absolute graph rows so
//! the paged log and an indexed window follow the same path.

use super::{LaneColumns, history_graph};
use crate::view::history_graph::{
    GraphEdge, GraphRow, LaneColorIx, LaneSegment, MergeParent, MergeRoutes,
};
use smallvec::SmallVec;
use std::sync::Arc;

/// Where a run first seen in lanes_now came from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum LaneStart {
    /// A new tip, or the start of the log.
    Tip,
    /// The preceding node changed colour or column.
    Node,
    /// A side parent left a merge, possibly reusing an incoming column.
    Merge,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Run {
    col: u16,
    first: usize,
    last: usize,
    start: LaneStart,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct SelectedLane {
    pub(in crate::view) color_ix: LaneColorIx,
    runs: Arc<[Run]>,
    /// The last run can land on a node in another column without
    /// continuing below it.
    last_join: Option<u16>,
    parents: Option<Arc<[MergeParent]>>,
    window_start: usize,
}

impl SelectedLane {
    pub(in crate::view) fn relative_to(mut self, start: usize) -> Self {
        self.window_start = start;
        self
    }

    fn column(&self, row: usize) -> Option<u16> {
        let ix = self.runs.partition_point(|run| run.last < row);
        self.runs
            .get(ix)
            .filter(|run| run.first <= row)
            .map(|run| run.col)
    }

    /// An indexed branch tip can be outside the painted window. A fork
    /// can start at the tip and occupy its column only below the node.
    pub(in crate::view) fn at_tip(&self, row: usize, col: u16, continues: bool) -> bool {
        self.includes(row, col) || (continues && self.column(row + 1) == Some(col))
    }

    /// The branch at the top of the selected path. A side parent never owns
    /// the branch label on the merge that created it.
    pub(in crate::view) fn origin(&self) -> Option<(usize, u16)> {
        let run = self.runs.first()?;
        match run.start {
            LaneStart::Merge => None,
            LaneStart::Tip => Some((run.first, run.col)),
            LaneStart::Node => Some((run.first - 1, run.col)),
        }
    }

    fn includes(&self, row: usize, col: u16) -> bool {
        if self.last_join == Some(col) && self.runs.last().is_some_and(|run| run.last == row) {
            return true;
        }
        let ix = self.runs.partition_point(|run| run.last < row);
        self.runs.get(ix).is_some_and(|run| {
            run.col == col
                && (run.first <= row || (run.first == row + 1 && run.start == LaneStart::Node))
        }) || self
            .runs
            .get(ix + 1)
            .is_some_and(|run| run.col == col && run.first == row + 1)
    }

    /// The selected colour on this node can be a worktree's own badge
    /// colour, even when the commit at that point belongs to another branch.
    pub(in crate::view) fn primary_at(&self, row_ix: usize, col: u16) -> Option<LaneColorIx> {
        self.includes(self.window_start + row_ix, col)
            .then_some(self.color_ix)
    }

    /// Direct parents of a selected merge light their own branch chips.
    /// At a shared tip a worktree can instead light a different branch.
    pub(in crate::view) fn chip_color_at(
        &self,
        row_ix: usize,
        col: u16,
        highlighted_node: Option<LaneColorIx>,
    ) -> Option<LaneColorIx> {
        highlighted_node.or_else(|| self.primary_at(row_ix, col))
    }

    pub(in crate::view) fn on_summary(&self, color: LaneColorIx) -> bool {
        self.color_ix == color && self.column(0) == Some(0)
    }

    // A merge path uses its destination's color and point even when it
    // approaches from another column. Only the lane itself owns that point.
    fn follows_primary(&self, segment: LaneSegment) -> bool {
        let point = segment.point;
        segment.follows(point.col)
            && self.color_ix == point.color
            && self.includes(point.row as usize, point.col)
    }

    #[cfg(test)]
    pub(super) fn range(&self) -> (usize, usize) {
        (
            self.origin().map_or(self.runs[0].first, |(row, _)| row),
            self.runs.last().unwrap().last,
        )
    }

    #[cfg(test)]
    pub(super) fn span(col: usize, color_ix: LaneColorIx, first: usize, last: usize) -> Self {
        Self {
            color_ix,
            runs: Arc::from([Run {
                col: col as u16,
                first,
                last,
                start: LaneStart::Tip,
            }]),
            last_join: None,
            parents: None,
            window_start: 0,
        }
    }

    pub(super) fn contains_segment(&self, segment: LaneSegment, gaps: usize) -> bool {
        self.follows_primary(segment)
            || self
                .parents
                .as_deref()
                .is_some_and(|parents| parents.iter().any(|parent| parent.contains(segment, gaps)))
    }

    pub(super) fn column_in(
        &self,
        layout: &history_graph::RowLayout,
        columns: LaneColumns,
        lanes: &[history_graph::LanePaint],
        segment: impl Fn(usize, u8) -> history_graph::LaneSegment,
    ) -> Option<usize> {
        if columns.pin_col >= lanes.len() {
            return None;
        }
        let pinned = |col: usize| {
            let lane = lanes.get(col)?;
            (col >= columns.pin_col && lane.is_active()).then(|| segment(col, lane.color_ix))
        };
        let primary = |col| pinned(col).is_some_and(|s| self.follows_primary(s));
        // A merge path already carries its parent's colour above the row
        // where that parent takes over the column. Include the next run
        // and let the segment's endpoint decide which column is selected.
        let ix = self
            .runs
            .partition_point(|run| run.last < layout.row_index());
        let candidates = [
            self.runs.get(ix).map(|run| run.col),
            self.runs.get(ix + 1).map(|run| run.col).or(self.last_join),
        ];
        for col in candidates.into_iter().flatten().map(usize::from) {
            if primary(col) {
                return Some(col);
            }
        }
        self.parents.as_deref()?.iter().find_map(|parent| {
            let col = usize::from(parent.via);
            parent
                .contains(pinned(col)?, columns.merge_gaps)
                .then_some(col)
        })
    }

    pub(super) fn on_primary(
        &self,
        row_ix: usize,
        col: usize,
        color: history_graph::LaneColorIx,
    ) -> bool {
        let first = &self.runs[0];
        // A merge owns the node, but the outgoing half of its side column
        // belongs to the new lane. The incoming segment can belong to another.
        self.color_ix == color
            && (self.includes(self.window_start + row_ix, col as u16)
                || (first.start == LaneStart::Merge
                    && first.first == self.window_start + row_ix + 1
                    && usize::from(first.col) == col))
    }

    pub fn covers(&self, row_ix: usize, col: usize, color_ix: history_graph::LaneColorIx) -> bool {
        self.on_primary(row_ix, col, color_ix)
            || self
                .parents
                .as_deref()
                .unwrap_or_default()
                .iter()
                .any(|parent| {
                    let point = parent.point;
                    point.row as usize == self.window_start + row_ix
                        && usize::from(point.col) == col
                        && point.color == color_ix
                })
    }
}

pub(in crate::view) fn selected_lane_at(
    graph_rows: &[GraphRow],
    routes: &MergeRoutes,
    anchor: usize,
    worktree_color: Option<LaneColorIx>,
) -> Option<SelectedLane> {
    let graph = graph_rows.get(anchor)?;
    let color = worktree_color.unwrap_or(graph.node_color_ix);
    let run = |col: usize, start: usize| {
        let lane = |row: usize| {
            graph_rows
                .get(row)?
                .lanes_now
                .get(col)
                .filter(|lane| lane.is_active() && lane.color_ix == color)
        };
        let from_merge = |row: usize| {
            let origin = &graph_rows[row];
            origin
                .lanes_next
                .get(col)
                .is_some_and(|&lane| origin.starts_side_parent(col, lane))
        };
        lane(start)?;
        let (mut first, mut last) = (start, start);
        while first > 0
            && lane(first).is_some_and(|lane| lane.incoming())
            && !from_merge(first - 1)
            && lane(first - 1).is_some()
        {
            first -= 1;
        }
        while !from_merge(last) && lane(last + 1).is_some_and(|lane| lane.incoming()) {
            last += 1;
        }
        let origin = if first == 0 || !lane(first)?.incoming() {
            LaneStart::Tip
        } else if from_merge(first - 1) {
            LaneStart::Merge
        } else {
            LaneStart::Node
        };
        Some((first, last, origin))
    };
    Some(selected_lane_span(
        graph,
        routes,
        anchor,
        worktree_color,
        run,
        |row| graph_rows.get(row)?.node_join(),
    ))
}

/// Both the paged and indexed logs supply column runs and the joins between them.
pub(in crate::view) fn selected_lane_span(
    row: &GraphRow,
    routes: &MergeRoutes,
    anchor: usize,
    worktree_color: Option<LaneColorIx>,
    run: impl Fn(usize, usize) -> Option<(usize, usize, LaneStart)>,
    join: impl Fn(usize) -> Option<GraphEdge>,
) -> SelectedLane {
    let color = worktree_color.unwrap_or(row.node_color_ix);
    let parents = (row.is_merge && worktree_color.is_none()).then(|| {
        let parents: SmallVec<[_; 2]> = routes.parents(anchor, row).collect();
        Arc::from(parents.as_slice())
    });
    let run_at = |col: u16, ix| {
        let (first, last, start) = run(usize::from(col), ix)?;
        Some(Run {
            col,
            first,
            last,
            start,
        })
    };
    // Only the node and its edges can own this selection. A passing lane
    // can have the same colour, even in an earlier column.
    let col = row.node_col;
    let initial = run_at(col, anchor)
        .or_else(|| {
            row.lanes_next
                .get(usize::from(col))
                .filter(|lane| lane.is_active() && lane.color_ix == color)?;
            run_at(col, anchor + 1)
        })
        .or_else(|| {
            let edge = row.joins_in.iter().find(|edge| edge.color_ix == color)?;
            run_at(edge.from_col, anchor)
        });
    let Some(initial) = initial else {
        // A worktree sharing a tip may have only a badge on its anchor row.
        return SelectedLane {
            color_ix: color,
            runs: Arc::from([Run {
                col,
                first: anchor,
                last: anchor,
                start: LaneStart::Tip,
            }]),
            last_join: None,
            parents,
            window_start: 0,
        };
    };
    let mut runs = vec![initial];
    let mut above = initial;
    while above.start == LaneStart::Node
        && above.first > 0
        && let Some(edge) = join(above.first - 1)
        && edge.color_ix == color
        && edge.to_col == above.col
        && let Some(previous) = run_at(edge.from_col, above.first - 1)
        && previous.last == above.first - 1
    {
        runs.push(previous);
        above = previous;
    }
    runs.reverse();
    let mut below = initial;
    let mut last_join = None;
    while let Some(edge) = join(below.last)
        && edge.color_ix == color
        && edge.from_col == below.col
    {
        let next = run_at(edge.to_col, below.last + 1);
        // A fresh tip can reuse both the column and the colour of a lane
        // that ended at a root. Only a continuation connects the two runs.
        let Some(next) =
            next.filter(|run| run.start == LaneStart::Node && run.first == below.last + 1)
        else {
            // An unrelated lane sharing this colour may already be passing
            // through the node's column. Never steal its endpoint.
            if run_at(edge.to_col, below.last).is_none() {
                last_join = Some(edge.to_col);
            }
            break;
        };
        runs.push(next);
        below = next;
    }
    SelectedLane {
        color_ix: color,
        runs: runs.into(),
        last_join,
        parents,
        window_start: 0,
    }
}
