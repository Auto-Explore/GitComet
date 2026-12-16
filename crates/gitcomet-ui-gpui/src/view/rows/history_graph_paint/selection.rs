use super::{LaneColumns, band_node_for, history_graph};
use smallvec::SmallVec;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct LaneRun {
    pub col: u16,
    pub from_merge: bool,
    pub color_ix: history_graph::LaneColorIx,
    pub first_row: usize,
    pub last_row: usize,
}

impl LaneRun {
    fn contains(self, row: usize, col: u16, color: history_graph::LaneColorIx) -> bool {
        self.col == col && self.color_ix == color && (self.first_row..=self.last_row).contains(&row)
    }

    fn contains_point(self, point: history_graph::LanePoint) -> bool {
        self.contains(point.row as usize, point.col, point.color)
            && !(self.from_merge && point.row as usize == self.first_row)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct SelectedLane {
    pub primary: LaneRun,
    parents: Option<Arc<[history_graph::MergeParent]>>,
    window_start: usize,
}

impl SelectedLane {
    pub fn for_row(
        graph: &history_graph::GraphRow,
        routes: &history_graph::MergeRoutes,
        anchor: usize,
        on_branch: Option<bool>,
        resolve: impl FnOnce(usize, usize, history_graph::LaneColorIx) -> LaneRun,
    ) -> Self {
        let primary = if let Some(on_branch) = on_branch {
            let band = band_node_for(graph, on_branch);
            resolve(anchor, band.lane_col(graph), band.color_ix)
        } else {
            resolve(anchor, usize::from(graph.node_col), graph.node_color_ix)
        };
        let parents = (graph.is_merge && on_branch.is_none()).then(|| {
            let parents: SmallVec<[_; 2]> = routes.parents(anchor, graph).collect();
            Arc::from(parents.as_slice())
        });
        Self {
            primary,
            parents,
            window_start: 0,
        }
    }

    pub fn relative_to(self, window_start: usize) -> Self {
        Self {
            window_start,
            ..self
        }
    }

    #[cfg(test)]
    pub(super) fn span(
        col: usize,
        color_ix: history_graph::LaneColorIx,
        first_row: usize,
        last_row: usize,
    ) -> Self {
        Self {
            primary: LaneRun {
                col: col as u16,
                color_ix,
                first_row,
                last_row,
                from_merge: false,
            },
            parents: None,
            window_start: 0,
        }
    }

    pub(super) fn contains_segment(
        &self,
        segment: history_graph::LaneSegment,
        gaps: usize,
    ) -> bool {
        let primary = self.primary.contains_point(segment.point);
        let Some(parents) = &self.parents else {
            return primary;
        };
        (primary && segment.follows(self.primary.col))
            || parents.iter().any(|parent| parent.contains(segment, gaps))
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
        let primary = |col| pinned(col).is_some_and(|s| self.primary.contains_point(s.point));
        let col = usize::from(self.primary.col);
        if primary(col) {
            return Some(col);
        }
        if let Some(parents) = &self.parents {
            parents.iter().find_map(|parent| {
                let col = usize::from(parent.via);
                parent
                    .contains(pinned(col)?, columns.merge_gaps)
                    .then_some(col)
            })
        } else {
            layout
                .rejoining_columns(self.primary.col)
                .find(|&col| primary(col))
        }
    }

    pub(super) fn on_primary(
        &self,
        row_ix: usize,
        col: usize,
        color: history_graph::LaneColorIx,
    ) -> bool {
        self.primary
            .contains(self.window_start + row_ix, col as u16, color)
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
    graph_rows: &[history_graph::GraphRow],
    routes: &history_graph::MergeRoutes,
    anchor_row: usize,
    on_branch: Option<bool>,
) -> Option<SelectedLane> {
    let graph = graph_rows.get(anchor_row)?;
    Some(SelectedLane::for_row(
        graph,
        routes,
        anchor_row,
        on_branch,
        |anchor, col, color| page_run(graph_rows, anchor, col, color),
    ))
}

fn page_run(
    graph_rows: &[history_graph::GraphRow],
    anchor_row: usize,
    col: usize,
    color: history_graph::LaneColorIx,
) -> LaneRun {
    let handed_on = |row: &history_graph::GraphRow| {
        row.is_merge
            && row
                .joins_in
                .iter()
                .any(|edge| usize::from(edge.from_col) == col)
    };
    let continues = |row_ix: usize| {
        graph_rows
            .get(row_ix)
            .and_then(|row| row.lanes_now.get(col))
            .is_some_and(|lane| lane.incoming() && lane.color_ix == color)
    };
    let mut first = anchor_row;
    while first > 0 && continues(first) && !handed_on(&graph_rows[first]) {
        first -= 1;
    }
    let mut last = anchor_row;
    while !handed_on(&graph_rows[last]) && continues(last + 1) {
        last += 1;
    }
    let origin = &graph_rows[first];
    let from_merge = col != usize::from(origin.node_col)
        && (handed_on(origin)
            || origin
                .lanes_next
                .get(col)
                .is_some_and(|lane| lane.starts_at_node()));
    LaneRun {
        col: col as u16,
        color_ix: color,
        first_row: first,
        last_row: last,
        from_merge,
    }
}
