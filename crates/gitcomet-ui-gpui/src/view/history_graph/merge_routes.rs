use super::{GraphEdge, GraphTransition, GraphWalk, LaneColorIx};
use crate::view::HISTORY_GRAPH_FULL_WIDTH_LANES;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct LanePoint {
    pub row: u32,
    pub col: u16,
    pub color: LaneColorIx,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct MergeSpan {
    start: u32,
    end: u32,
    parent_col: u16,
    color: LaneColorIx,
    shared_only: bool,
}

impl MergeSpan {
    fn parent(&self) -> LanePoint {
        LanePoint {
            row: self.end,
            col: self.parent_col,
            color: self.color,
        }
    }
}

#[derive(Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct MergeRoutes {
    spans: Vec<Vec<MergeSpan>>,
    gaps: Vec<Vec<SharedEdge>>,
}

#[derive(Debug, Eq, PartialEq)]
struct SharedEdge {
    start: u32,
    end: u32,
    target: u16,
    dotted: bool,
}

pub(in crate::view) struct MergeLane {
    pub gap: usize,
    pub target: u16,
    pub parent: LanePoint,
    pub dotted: bool,
    pub starts: bool,
    pub ends: bool,
}

#[derive(Default)]
pub(in crate::view) struct RowLayout {
    row: u32,
    routes: Arc<MergeRoutes>,
}

impl MergeRoutes {
    pub fn row(self: &Arc<Self>, row: usize) -> RowLayout {
        RowLayout {
            row: row as u32,
            routes: self.clone(),
        }
    }

    fn span(&self, col: usize, boundary: u32) -> Option<&MergeSpan> {
        let spans = self.spans.get(col)?;
        let index = spans.partition_point(|span| span.end < boundary);
        spans.get(index).filter(|span| span.start < boundary)
    }
}

impl RowLayout {
    pub fn merge_lanes(&self, available_gaps: usize) -> impl Iterator<Item = MergeLane> + '_ {
        let row = self.row;
        self.routes
            .gaps
            .iter()
            .take(available_gaps)
            .enumerate()
            .flat_map(move |(gap, links)| {
                let first = links.partition_point(|edge| edge.end < row);
                links[first..]
                    .iter()
                    .take_while(move |edge| edge.start <= row)
                    .map(move |edge| MergeLane {
                        gap,
                        target: edge.target,
                        parent: self
                            .routes
                            .span(usize::from(edge.target), edge.end)
                            .expect("a separated merge ends at its parent")
                            .parent(),
                        dotted: edge.dotted,
                        starts: edge.start == row,
                        ends: edge.end == row,
                    })
            })
    }

    fn lane(&self, col: usize, color: LaneColorIx, boundary: u32) -> LanePoint {
        self.routes
            .span(col, boundary)
            .filter(|span| !span.shared_only)
            .map_or(
                LanePoint {
                    row: self.row,
                    col: col as u16,
                    color,
                },
                MergeSpan::parent,
            )
    }

    pub fn incoming(&self, col: usize, color: LaneColorIx) -> LanePoint {
        self.lane(col, color, self.row)
    }

    pub fn outgoing(&self, col: usize, color: LaneColorIx) -> LanePoint {
        self.lane(col, color, self.row + 1)
    }

    pub fn shared_parent(&self, edge: &GraphEdge) -> LanePoint {
        self.routes
            .span(usize::from(edge.to_col), self.row + 1)
            .map_or(
                LanePoint {
                    row: self.row,
                    col: edge.to_col,
                    color: edge.color_ix,
                },
                MergeSpan::parent,
            )
    }
}

#[derive(Default)]
pub(in crate::view) struct MergeRouteBuilder {
    pending: Vec<Option<(u32, bool)>>,
    routes: MergeRoutes,
}

impl MergeRouteBuilder {
    pub fn visit(&mut self, row: usize, transition: &GraphTransition, walk: &GraphWalk) {
        let paint = &transition.paint;
        if !self.pending.is_empty() {
            self.arrive(
                row,
                usize::from(paint.node_col),
                paint.node_col,
                paint.node_color_ix,
            );
            for edge in &paint.joins_in {
                self.arrive(
                    row,
                    usize::from(edge.from_col),
                    paint.node_col,
                    paint.node_color_ix,
                );
            }
        }
        if !paint.is_merge {
            return;
        }
        for &(col, lane) in &transition.next {
            if lane.is_active() {
                self.begin(row, col, false);
            }
        }
        for edge in paint.shared_parent_edges() {
            let col = usize::from(edge.to_col);
            let first = self.begin(row, col, true);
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
                dotted,
            });
            break;
        }
    }

    fn begin(&mut self, row: usize, col: usize, shared_only: bool) -> bool {
        if self.pending.len() <= col {
            self.pending.resize(col + 1, None);
        }
        if self.pending[col].is_some() {
            return false;
        }
        self.pending[col] = Some((row as u32, shared_only));
        true
    }

    pub fn arrive(&mut self, row: usize, col: usize, parent_col: u16, color: LaneColorIx) {
        let Some((start, shared_only)) = self.pending.get_mut(col).and_then(Option::take) else {
            return;
        };
        let spans = &mut self.routes.spans;
        if spans.len() <= col {
            spans.resize_with(col + 1, Vec::new);
        }
        spans[col].push(MergeSpan {
            start,
            end: row as u32,
            parent_col,
            color,
            shared_only,
        });
    }

    pub fn finish(self) -> Arc<MergeRoutes> {
        Arc::new(self.routes)
    }
}
