use super::{GraphEdge, GraphRow, GraphTransition, GraphWalk, LaneColorIx};
use crate::view::HISTORY_GRAPH_FULL_WIDTH_LANES;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct LanePoint {
    pub row: u32,
    pub col: u16,
    pub color: LaneColorIx,
}

#[derive(Clone, Copy)]
pub(in crate::view) struct LaneSegment {
    pub point: LanePoint,
    path: SegmentPath,
}

#[derive(Clone, Copy)]
enum SegmentPath {
    Lane { via: u16, boundary: u32 },
    Shared { start: u32 },
}

impl LaneSegment {
    pub fn follows(self, col: u16) -> bool {
        matches!(self.path, SegmentPath::Lane { via, .. } if via == col)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct MergeParent {
    pub point: LanePoint,
    pub via: u16,
    start: u32,
    gap: Option<u16>,
}

impl MergeParent {
    pub fn contains(&self, segment: LaneSegment, available_gaps: usize) -> bool {
        match segment.path {
            SegmentPath::Lane { via, boundary } => {
                self.via == via
                    && self.start < boundary
                    && boundary <= self.point.row
                    && self
                        .gap
                        .is_none_or(|gap| usize::from(gap) >= available_gaps)
            }
            SegmentPath::Shared { start } => self.start == start && self.point == segment.point,
        }
    }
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
    rejoins: Vec<(u16, u16)>,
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
    pub segment: LaneSegment,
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
    pub fn parents<'a>(
        &'a self,
        row: usize,
        graph: &'a GraphRow,
    ) -> impl Iterator<Item = MergeParent> + 'a {
        let start = row as u32;
        let new_lanes = graph
            .from_node_cols
            .iter()
            .copied()
            .filter(|&col| col != graph.node_col);
        let reused = graph.reused_columns(|col| graph.lanes_next.get(col).copied());
        let direct = std::iter::once(graph.node_col)
            .chain(new_lanes)
            .chain(reused)
            .map(|col| (col, None));
        let shared = graph.shared_parent_edges().map(move |edge| {
            let col = edge.to_col;
            let gap = self.gaps.iter().position(|links| {
                let first = links.partition_point(|edge| edge.start < start);
                links
                    .get(first)
                    .is_some_and(|edge| edge.start == start && edge.target == col)
            });
            (col, gap.map(|gap| gap as u16))
        });
        direct.chain(shared).filter_map(move |(via, gap)| {
            self.span(usize::from(via), start + 1)
                .map(|span| MergeParent {
                    point: span.parent(),
                    start,
                    via,
                    gap,
                })
        })
    }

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
    pub fn row_index(&self) -> usize {
        self.row as usize
    }

    pub fn rejoining_columns(&self, parent_col: u16) -> impl Iterator<Item = usize> + '_ {
        let pairs = &self.routes.rejoins;
        let first = pairs.partition_point(|&(parent, _)| parent < parent_col);
        pairs[first..]
            .iter()
            .take_while(move |&&(parent, _)| parent == parent_col)
            .map(|&(_, col)| usize::from(col))
    }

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
                        segment: LaneSegment {
                            path: SegmentPath::Shared { start: edge.start },
                            point: self
                                .routes
                                .span(usize::from(edge.target), edge.end)
                                .expect("a separated merge ends at its parent")
                                .parent(),
                        },
                        dotted: edge.dotted,
                        starts: edge.start == row,
                        ends: edge.end == row,
                    })
            })
    }

    fn lane(&self, col: usize, color: LaneColorIx, boundary: u32) -> LaneSegment {
        let point = self
            .routes
            .span(col, boundary)
            .filter(|span| !span.shared_only)
            .map_or(
                LanePoint {
                    row: self.row,
                    col: col as u16,
                    color,
                },
                MergeSpan::parent,
            );
        LaneSegment {
            point,
            path: SegmentPath::Lane {
                via: col as u16,
                boundary,
            },
        }
    }

    pub fn incoming(&self, col: usize, color: LaneColorIx) -> LaneSegment {
        self.lane(col, color, self.row)
    }

    pub fn outgoing(&self, col: usize, color: LaneColorIx) -> LaneSegment {
        self.lane(col, color, self.row + 1)
    }

    pub fn shared_parent(&self, edge: &GraphEdge) -> LaneSegment {
        let point = self
            .routes
            .span(usize::from(edge.to_col), self.row + 1)
            .map_or(
                LanePoint {
                    row: self.row,
                    col: edge.to_col,
                    color: edge.color_ix,
                },
                MergeSpan::parent,
            );
        LaneSegment {
            point,
            path: SegmentPath::Shared { start: self.row },
        }
    }
}

#[derive(Default)]
pub(in crate::view) struct MergeRouteBuilder {
    pending: Vec<Option<(u32, bool)>>,
    routes: MergeRoutes,
    shared: Vec<SharedRoute>,
}

struct SharedRoute {
    start: u32,
    end: u32,
    edge: GraphEdge,
    dotted: bool,
    matches_style: bool,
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
            // Activating the reserved HEAD updates its colour in the
            // frontier. The shared edge below already routes that parent.
            if lane.is_active() && !lane.reserved() {
                self.begin(row, col, false);
            }
        }
        // The indexed walk only materializes changed columns here.
        for edge in paint.shared_parent_edges_with(|col| {
            let ix = transition
                .next
                .binary_search_by_key(&col, |&(col, _)| col)
                .ok()?;
            Some(transition.next[ix].1)
        }) {
            let col = usize::from(edge.to_col);
            let first = self.begin(row, col, true);
            if col.max(usize::from(edge.from_col)) < HISTORY_GRAPH_FULL_WIDTH_LANES
                && let Some((end, dotted)) = walk.shared_parent(col, first)
            {
                self.shared.push(SharedRoute {
                    start: row as u32,
                    end,
                    edge: *edge,
                    dotted: paint.node_dotted,
                    matches_style: first && dotted == paint.node_dotted,
                });
            }
        }
    }

    fn route_shared(&mut self, route: SharedRoute) {
        let SharedRoute {
            start,
            end,
            edge,
            dotted,
            matches_style,
        } = route;
        let from = usize::from(edge.from_col);
        let to = usize::from(edge.to_col);
        if matches_style
            && self
                .routes
                .span(to, end)
                .is_some_and(|span| span.parent_col == edge.to_col && span.color == edge.color_ix)
        {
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
        if !shared_only && col != usize::from(parent_col) {
            self.routes.rejoins.push((parent_col, col as u16));
        }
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

    pub fn finish(mut self) -> Arc<MergeRoutes> {
        for route in std::mem::take(&mut self.shared) {
            self.route_shared(route);
        }
        let pairs = &mut self.routes.rejoins;
        pairs.sort_unstable();
        pairs.dedup();
        pairs.shrink_to_fit();
        Arc::new(self.routes)
    }
}

#[test]
fn rejoining_columns_depend_on_distinct_routes_instead_of_history_length() {
    let mut routes = MergeRouteBuilder::default();
    routes.begin(0, 3, false);
    for row in 1..=1000 {
        routes.begin(row, 2, false);
        routes.arrive(row + 1, 2, 0, 4);
    }
    routes.arrive(1002, 3, 1, 5);
    let layout = routes.finish().row(2);
    assert!(layout.rejoining_columns(0).eq([2]));
    assert!(layout.rejoining_columns(1).eq([3]));
    assert!(layout.rejoining_columns(2).next().is_none());
}
