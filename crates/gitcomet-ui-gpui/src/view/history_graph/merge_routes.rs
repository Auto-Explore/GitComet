use super::{GraphTransition, LaneColorIx};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ColorSpan {
    start: u32,
    end: u32,
    color: LaneColorIx,
}

#[derive(Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct MergeRoutes {
    colors: Vec<Vec<ColorSpan>>,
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

    fn color(&self, col: usize, boundary: u32, fallback: LaneColorIx) -> LaneColorIx {
        let Some(spans) = self.colors.get(col) else {
            return fallback;
        };
        let index = spans.partition_point(|span| span.end < boundary);
        spans
            .get(index)
            .filter(|span| span.start < boundary)
            .map_or(fallback, |span| span.color)
    }
}

impl RowLayout {
    pub fn incoming(&self, col: usize, color: LaneColorIx) -> LaneColorIx {
        self.routes.color(col, self.row, color)
    }

    pub fn outgoing(&self, col: usize, color: LaneColorIx) -> LaneColorIx {
        self.routes.color(col, self.row + 1, color)
    }
}

#[derive(Default)]
pub(in crate::view) struct MergeRouteBuilder {
    pending: Vec<Option<(u32, LaneColorIx)>>,
    routes: MergeRoutes,
}

impl MergeRouteBuilder {
    pub fn visit(&mut self, row: usize, transition: &GraphTransition) {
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
                self.begin(row, col, lane.color_ix);
            }
        }
        for edge in &paint.edges_out {
            self.begin(row, usize::from(edge.to_col), edge.color_ix);
        }
    }

    fn begin(&mut self, row: usize, col: usize, color: LaneColorIx) {
        if self.pending.len() <= col {
            self.pending.resize(col + 1, None);
        }
        self.pending[col].get_or_insert((row as u32, color));
    }

    pub fn arrive(&mut self, row: usize, col: usize, color: LaneColorIx) {
        let Some((start, provisional)) = self.pending.get_mut(col).and_then(Option::take) else {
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
        });
    }

    pub fn finish(self) -> Arc<MergeRoutes> {
        Arc::new(self.routes)
    }
}
