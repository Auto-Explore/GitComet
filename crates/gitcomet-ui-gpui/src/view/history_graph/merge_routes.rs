use super::{GraphEdge, GraphTransition, GraphWalk, LaneColorIx};
use crate::view::HISTORY_GRAPH_FULL_WIDTH_LANES;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ColorSpan {
    start: u32,
    end: u32,
    color: LaneColorIx,
    shared_only: bool,
}

#[derive(Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct MergeRoutes {
    colors: Vec<Vec<ColorSpan>>,
    gaps: Vec<Vec<SharedEdge>>,
}

#[derive(Debug, Eq, PartialEq)]
struct SharedEdge {
    start: u32,
    end: u32,
    target: u16,
    color: LaneColorIx,
    dotted: bool,
}

pub(in crate::view) struct MergeLane {
    pub gap: usize,
    pub target: u16,
    pub identity: LaneColorIx,
    pub color: LaneColorIx,
    pub dotted: bool,
    pub starts: bool,
    pub ends: bool,
}

#[derive(Default)]
pub(in crate::view) struct RowLayout {
    pub columns: usize,
    row: u32,
    routes: Arc<MergeRoutes>,
}

impl MergeRoutes {
    pub fn row(self: &Arc<Self>, row: usize, columns: usize) -> RowLayout {
        RowLayout {
            columns,
            row: row as u32,
            routes: self.clone(),
        }
    }

    fn span(&self, col: usize, boundary: u32) -> Option<&ColorSpan> {
        let spans = self.colors.get(col)?;
        let index = spans.partition_point(|span| span.end < boundary);
        spans.get(index).filter(|span| span.start < boundary)
    }

    fn lane_color(&self, col: usize, boundary: u32, fallback: LaneColorIx) -> LaneColorIx {
        self.span(col, boundary)
            .filter(|span| !span.shared_only)
            .map_or(fallback, |span| span.color)
    }
}

impl RowLayout {
    pub fn merge_lanes(
        &self,
        last: usize,
        room_for_vertical: bool,
    ) -> impl Iterator<Item = MergeLane> + '_ {
        let row = self.row;
        self.routes
            .gaps
            .iter()
            .take(if room_for_vertical { last } else { 0 })
            .enumerate()
            .flat_map(move |(gap, links)| {
                let first = links.partition_point(|edge| edge.end < row);
                links[first..]
                    .iter()
                    .take_while(move |edge| edge.start <= row)
                    .map(move |edge| MergeLane {
                        gap,
                        target: edge.target,
                        identity: edge.color,
                        color: self
                            .routes
                            .span(usize::from(edge.target), edge.end)
                            .map_or(edge.color, |span| span.color),
                        dotted: edge.dotted,
                        starts: edge.start == row,
                        ends: edge.end == row,
                    })
            })
    }

    pub fn incoming(&self, col: usize, color: LaneColorIx) -> LaneColorIx {
        self.routes.lane_color(col, self.row, color)
    }

    pub fn outgoing(&self, col: usize, color: LaneColorIx) -> LaneColorIx {
        self.routes.lane_color(col, self.row + 1, color)
    }

    pub fn shared_color(&self, edge: &GraphEdge) -> LaneColorIx {
        self.routes
            .span(usize::from(edge.to_col), self.row + 1)
            .map_or(edge.color_ix, |span| span.color)
    }
}

#[derive(Default)]
pub(in crate::view) struct MergeRouteBuilder {
    pending: Vec<Option<(u32, LaneColorIx, bool)>>,
    routes: MergeRoutes,
}

impl MergeRouteBuilder {
    pub fn visit(&mut self, row: usize, transition: &GraphTransition, walk: &GraphWalk) {
        let paint = &transition.paint;
        if !self.pending.is_empty() {
            self.arrive(row, usize::from(paint.node_col), paint.node_color_ix);
            for edge in &paint.joins_in {
                self.arrive(row, usize::from(edge.from_col), paint.node_color_ix);
            }
        }
        if !paint.is_merge {
            return;
        }
        for &(col, lane) in &transition.next {
            if lane.is_active() {
                self.begin(row, col, lane.color_ix, false);
            }
        }
        for edge in paint.shared_parent_edges() {
            let col = usize::from(edge.to_col);
            let first = self.begin(row, col, edge.color_ix, true);
            if let Some(parent) = walk.shared_parent(col, first) {
                self.separate(row as u32, parent, edge, paint.node_dotted);
            }
        }
    }

    fn separate(&mut self, start: u32, end: u32, edge: &GraphEdge, dotted: bool) {
        let from = usize::from(edge.from_col);
        let to = usize::from(edge.to_col);
        if from.max(to) >= HISTORY_GRAPH_FULL_WIDTH_LANES {
            return;
        }
        let gaps = &mut self.routes.gaps;
        for offset in 0..from.abs_diff(to) {
            let gap = if from < to {
                from + offset
            } else {
                from - offset - 1
            };
            if gaps.len() <= gap {
                gaps.resize_with(gap + 1, Vec::new);
            }
            if gaps[gap].last().is_some_and(|earlier| earlier.end > start) {
                continue;
            }
            gaps[gap].push(SharedEdge {
                start,
                end,
                target: edge.to_col,
                color: edge.color_ix,
                dotted,
            });
            break;
        }
    }

    fn begin(&mut self, row: usize, col: usize, color: LaneColorIx, shared_only: bool) -> bool {
        if self.pending.len() <= col {
            self.pending.resize(col + 1, None);
        }
        if self.pending[col].is_some() {
            return false;
        }
        self.pending[col] = Some((row as u32, color, shared_only));
        true
    }

    pub fn arrive(&mut self, row: usize, col: usize, color: LaneColorIx) {
        let Some((start, provisional, shared_only)) =
            self.pending.get_mut(col).and_then(Option::take)
        else {
            return;
        };
        if color == provisional {
            return;
        }
        let colors = &mut self.routes.colors;
        if colors.len() <= col {
            colors.resize_with(col + 1, Vec::new);
        }
        colors[col].push(ColorSpan {
            start,
            end: row as u32,
            color,
            shared_only,
        });
    }

    pub fn finish(self) -> Arc<MergeRoutes> {
        Arc::new(self.routes)
    }
}
