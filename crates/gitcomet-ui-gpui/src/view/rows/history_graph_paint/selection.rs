use super::{band_node_for, history_graph};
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
    parents: Option<Arc<[LaneRun]>>,
    window_start: usize,
}

impl SelectedLane {
    pub fn for_row(
        graph: &history_graph::GraphRow,
        routes: &history_graph::MergeRoutes,
        anchor: usize,
        on_branch: Option<bool>,
        resolve: impl Fn(usize, usize, history_graph::LaneColorIx) -> LaneRun,
    ) -> Self {
        let primary = if let Some(on_branch) = on_branch {
            let band = band_node_for(graph, on_branch);
            resolve(anchor, band.lane_col(graph), band.color_ix)
        } else {
            resolve(anchor, usize::from(graph.node_col), graph.node_color_ix)
        };
        let mut selected = Self {
            primary,
            parents: None,
            window_start: 0,
        };
        if graph.is_merge && on_branch.is_none() {
            let mut parents = SmallVec::<[LaneRun; 2]>::new();
            for point in routes.parents(anchor, graph) {
                if !primary.contains_point(point) {
                    parents.push(resolve(
                        point.row as usize,
                        usize::from(point.col),
                        point.color,
                    ));
                }
            }
            if !parents.is_empty() {
                selected.parents = Some(Arc::from(parents.as_slice()));
            }
        }
        selected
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

    fn runs(&self) -> impl Iterator<Item = &LaneRun> {
        std::iter::once(&self.primary).chain(self.parents.as_deref().unwrap_or_default())
    }

    pub(super) fn contains_point(&self, point: history_graph::LanePoint) -> bool {
        self.runs().any(|lane| lane.contains_point(point))
    }

    pub(super) fn column_in(
        &self,
        layout: &history_graph::RowLayout,
        pin_col: usize,
        lanes: &[history_graph::LanePaint],
        point: impl Fn(usize, u8) -> history_graph::LanePoint,
    ) -> Option<usize> {
        if pin_col >= lanes.len() {
            return None;
        }
        self.runs().find_map(|run| {
            std::iter::once(usize::from(run.col))
                .chain(layout.rejoining_columns(run.col))
                .find(|&col| {
                    col >= pin_col
                        && lanes.get(col).is_some_and(|lane| {
                            lane.is_active() && run.contains_point(point(col, lane.color_ix))
                        })
                })
        })
    }

    pub fn covers(&self, row_ix: usize, col: usize, color_ix: history_graph::LaneColorIx) -> bool {
        let row = self.window_start + row_ix;
        self.runs()
            .any(|lane| lane.contains(row, col as u16, color_ix))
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
