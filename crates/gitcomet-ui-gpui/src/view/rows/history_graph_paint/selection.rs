//! A colour can belong to several live lanes. Track the selected column until
//! a join moves it, then use the new column for the rest of that run.

use crate::view::history_graph::{GraphEdge, GraphRow, LaneColorIx, LanePaint};
use crate::view::lane_colors::LaneTone;
use std::sync::Arc;

/// One uninterrupted column of `lanes_now`, inclusive, in absolute graph rows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Run {
    col: u16,
    first: usize,
    last: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct SelectedLane {
    pub(in crate::view) color_ix: LaneColorIx,
    runs: Arc<[Run]>,
    window_start: usize,
}

/// The selected lane can pass through a row without touching its node.
/// At a join the upper and lower halves can occupy different columns.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct LaneHighlight {
    pub(in crate::view) node: Option<LaneColorIx>,
    pub(super) incoming: Option<u16>,
    pub(super) outgoing: Option<u16>,
}

impl LaneHighlight {
    pub(in crate::view) fn tone(self, color: LaneColorIx) -> LaneTone {
        if self.node == Some(color) {
            LaneTone::Full
        } else {
            LaneTone::Washed
        }
    }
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
        self.column(row) == Some(col) || (continues && self.column(row + 1) == Some(col))
    }

    pub(in crate::view) fn on_row(&self, index: usize, row: &GraphRow) -> LaneHighlight {
        let index = self.window_start + index;
        let matches = |lanes: &[LanePaint], col: u16| {
            lanes
                .get(usize::from(col))
                .is_some_and(|lane| lane.is_active() && lane.color_ix == self.color_ix)
        };
        let column = self.column(index);
        // A selected worktree badge can sit on another branch's commit.
        // It must not light the incoming stroke of that other branch.
        let mut incoming = column.filter(|&col| matches(&row.lanes_now, col));
        // A lane born at a merge starts below the node, one row before
        // it first appears in lanes_now.
        let outgoing = self
            .column(index + 1)
            .filter(|&col| matches(&row.lanes_next, col));
        let at_node = column == Some(row.node_col)
            || outgoing == Some(row.node_col)
            || (row.node_color_ix == self.color_ix
                && !matches(&row.lanes_now, row.node_col)
                && row
                    .joins_in
                    .iter()
                    .any(|edge| Some(edge.from_col) == incoming));
        // A branch tip can start in a short fork beside the node and
        // continue below it in the node's column.
        if incoming.is_none() && outgoing == Some(row.node_col) {
            incoming = row
                .joins_in
                .iter()
                .find(|edge| {
                    edge.color_ix == self.color_ix
                        && row
                            .lanes_now
                            .get(usize::from(edge.from_col))
                            .is_some_and(|lane| !lane.incoming())
                })
                .map(|edge| edge.from_col);
        }
        LaneHighlight {
            node: at_node.then_some(self.color_ix),
            incoming,
            outgoing,
        }
    }

    /// The uncommitted changes connector sits above column zero of the log,
    /// even when the indexed window has scrolled past it.
    pub(in crate::view) fn summary(&self) -> LaneHighlight {
        LaneHighlight {
            node: (self.column(0) == Some(0)).then_some(self.color_ix),
            incoming: None,
            outgoing: None,
        }
    }
}

pub(in crate::view) fn selected_lane_at(
    graph_rows: &[GraphRow],
    anchor: usize,
    color: LaneColorIx,
) -> Option<SelectedLane> {
    let run = |col: usize, start: usize| {
        let lane = |row: usize| {
            graph_rows
                .get(row)?
                .lanes_now
                .get(col)
                .filter(|lane| lane.is_active() && lane.color_ix == color)
        };
        lane(start)?;
        let (mut first, mut last) = (start, start);
        while first > 0
            && lane(first).is_some_and(|lane| lane.incoming())
            && lane(first - 1).is_some()
        {
            first -= 1;
        }
        while lane(last + 1).is_some_and(|lane| lane.incoming()) {
            last += 1;
        }
        Some((first, last))
    };
    Some(selected_lane_span(
        graph_rows.get(anchor)?,
        anchor,
        color,
        run,
        |row| {
            let row = graph_rows.get(row)?;
            row.continuing_join(*row.lanes_next.get(usize::from(row.node_col))?)
        },
    ))
}

/// Both the paged and indexed logs supply column runs and the joins between them.
pub(in crate::view) fn selected_lane_span(
    row: &GraphRow,
    anchor: usize,
    color: LaneColorIx,
    run: impl Fn(usize, usize) -> Option<(usize, usize)>,
    join: impl Fn(usize) -> Option<GraphEdge>,
) -> SelectedLane {
    let run_at = |col: u16, start| {
        let (first, last) = run(usize::from(col), start)?;
        Some(Run { col, first, last })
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
            }]),
            window_start: 0,
        };
    };
    let mut runs = vec![initial];
    let mut above = initial;
    while above.first > 0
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
    while let Some(edge) = join(below.last)
        && edge.color_ix == color
        && edge.from_col == below.col
        && let Some(next) = run_at(edge.to_col, below.last + 1)
        && next.first == below.last + 1
    {
        runs.push(next);
        below = next;
    }
    SelectedLane {
        color_ix: color,
        runs: runs.into(),
        window_start: 0,
    }
}
