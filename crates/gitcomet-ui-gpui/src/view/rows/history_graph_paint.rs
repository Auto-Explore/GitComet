mod curves;

use super::*;
use curves::HalfRow;
use gpui::{App, Bounds, PaintQuad, Pixels, Window, point, px, size};
use smallvec::SmallVec;

/// Keep the last winner for each displayed geometry, visiting the selected
/// pass first in reverse order. Reversing the survivors preserves paint order
/// at intersections while retained storage is bounded by displayed geometry.
#[cfg(test)]
fn coalesced<T: Copy, K: Eq + std::hash::Hash>(
    items: impl DoubleEndedIterator<Item = T> + Clone,
    geometry: impl Fn(T) -> K,
    selected: impl Fn(T) -> bool,
) -> SmallVec<[T; 8]> {
    let mut seen = rustc_hash::FxHashSet::default();
    let mut winners = SmallVec::new();
    for pass in [true, false] {
        for item in items.clone().rev() {
            if selected(item) == pass && seen.insert(geometry(item)) {
                winners.push(item);
            }
        }
    }
    winners.reverse();
    winners
}

#[cfg(test)]
fn x_key(x: Pixels) -> u32 {
    f32::from(x).to_bits()
}

type LaneItem = (usize, history_graph::LanePaint);

fn coalesced_lanes(
    lanes: &[history_graph::LanePaint],
    pin_col: usize,
    selected: Option<usize>,
    include: impl Fn(usize, history_graph::LanePaint) -> bool,
    extra_tail: Option<LaneItem>,
) -> SmallVec<[LaneItem; 8]> {
    let displayed = pin_col.min(lanes.len());
    let mut winners: SmallVec<[LaneItem; 8]> = lanes[..displayed]
        .iter()
        .copied()
        .enumerate()
        .filter(|&(col, lane)| include(col, lane))
        .collect();
    let candidate = |col: usize| {
        let lane = *lanes.get(col)?;
        include(col, lane).then_some((col, lane))
    };
    let edge = selected
        .filter(|&col| col >= pin_col)
        .and_then(candidate)
        .or_else(|| (displayed..lanes.len()).rev().find_map(candidate));
    let mut tail = [edge, extra_tail];
    tail.sort_unstable_by_key(|item| item.map(|(col, _)| (Some(col) == selected, col)));
    winners.extend(tail.into_iter().flatten());
    winners
}

fn continuing_winners(
    row: &history_graph::GraphRow,
    pin_col: usize,
    node_pinned: bool,
    draw_reserved: bool,
    selected: Option<usize>,
    leaves_node: impl Fn(usize, history_graph::LanePaint) -> bool,
) -> SmallVec<[LaneItem; 8]> {
    let lanes = &row.lanes_next;
    let visible = |col, lane: history_graph::LanePaint| {
        lane.is_active() && (draw_reserved || !lane.reserved()) && !leaves_node(col, lane)
    };
    let edge_turn = |col: usize| {
        let lane = *lanes.get(col)?;
        (col >= pin_col && lane.starts_at_node() && visible(col, lane)).then_some((col, lane))
    };
    let turn = if node_pinned {
        None
    } else {
        selected.and_then(edge_turn).or_else(|| {
            row.from_node_cols
                .iter()
                .rev()
                .map(|&col| usize::from(col))
                .take_while(|&col| col >= pin_col)
                .find_map(edge_turn)
        })
    };
    coalesced_lanes(
        lanes,
        pin_col,
        selected,
        |col, lane| (col < pin_col || node_pinned || !lane.starts_at_node()) && visible(col, lane),
        turn,
    )
}

/// Shared with ref leaders and author hover regions, including the pinned edge
/// position used when the graph column cannot display every lane separately.
pub(super) fn graph_node_bounds(
    row: &history_graph::GraphRow,
    is_stash: bool,
    initials_reveal: f32,
    bounds: Bounds<Pixels>,
    grid: GraphGrid,
    scale: ui_scale::UiScale,
) -> Bounds<Pixels> {
    let diameter = if is_stash || row.is_merge {
        grid.icon_diameter(scale)
    } else {
        grid.even(super::history_node::author_diameter(scale, initials_reveal))
    };
    let x = grid.snap(bounds.left()) + grid.columns(bounds.size.width).x(usize::from(row.node_col));
    let (_, y, _) = grid.row_ys(bounds);
    Bounds::new(
        point(x - diameter * 0.5, y - diameter * 0.5),
        size(diameter, diameter),
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_history_graph(
    theme: AppTheme,
    row: &history_graph::GraphRow,
    layout: &history_graph::RowLayout,
    connector: Option<WorktreeConnector>,
    // Whether the HEAD lane's reserved run is drawn: only while the
    // uncommitted-changes row it leads up to is shown.
    draw_reserved: bool,
    is_stash_node: bool,
    selected_lane: Option<&SelectedLane>,
    // What the row is actually painted over, tints included. Node fills composite
    // their lane tint over it so they match hovered, selected and browsed rows.
    row_visual: history_canvas::HistoryRowVisual,
    author: &HistoryAuthorVm,
    initials_reveal: f32,
    selection: f32,
    bounds: Bounds<Pixels>,
    grid: GraphGrid,
    node_bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    if row.lanes_now.is_empty() {
        return;
    }

    let scale = ui_scale::UiScale::from_window(window).with_appearance(theme.metrics);
    let scaled_px = ui_scale::scaler(scale);

    let (y_top, y_center, y_bottom) = grid.row_ys(bounds);

    // Columns past the edge all land on the edge x, icons included.
    let columns = grid.columns(bounds.size.width);
    let lane = |segment| lane_segment_color(theme, segment, columns.merge_gaps, selected_lane);
    let edge_x = columns.edge;
    let left = grid.snap(bounds.left());

    let node_col = usize::from(row.node_col);
    let node_x = columns.x(node_col);
    let node_color = row_visual.lane;
    let row_background = row_visual.background;
    let radius = node_bounds.size.width * 0.5;
    let pinned_behind =
        |col| node_col >= columns.pin_col && col >= columns.pin_col && col != node_col;
    let paints_last = |col: usize, segment| {
        edge_paint_last(col >= columns.pin_col, || {
            selected_lane.is_some_and(|lane| lane.contains_segment(segment, columns.merge_gaps))
        })
    };
    let pin_col = columns.pin_col;

    let top = |col, color| incoming_segment(layout, connector, col, color);
    let connect_from_top_col = connector.map(|c| c.col);
    let enters_from_top = |col: usize, lane: history_graph::LanePaint| {
        lane.is_active()
            && (lane.incoming() && (draw_reserved || !lane.reserved())
                || connect_from_top_col == Some(col))
    };
    // Whether column `col` draws a vertical down from the top edge of this row.
    let has_incoming_vertical = |col: usize| {
        row.lanes_now
            .get(col)
            .is_some_and(|&lane| enters_from_top(col, lane))
            || connect_from_top_col == Some(col)
    };
    // A join whose source column also has an incoming vertical is drawn as one
    // continuous curve, so the plain vertical pass must not draw it twice. A join
    // collapsed onto one x is no bend; the vertical pass draws its lane.
    debug_assert!(row.joins_in.is_sorted_by_key(|edge| edge.from_col));
    let joins_node = |col| {
        !row.joins_in.is_empty()
            && row
                .joins_in
                .binary_search_by_key(&col, |edge| usize::from(edge.from_col))
                .is_ok()
    };
    let joins_out_of = |col: usize| !same_x(columns.x(col), node_x) && joins_node(col);

    let node = point(left + node_x, y_center);
    let (mut above, mut below) = HalfRow::pair(node, y_top, y_bottom, grid);
    let incoming = coalesced_lanes(
        &row.lanes_now,
        pin_col,
        selected_lane.and_then(|lane| lane.column_in(layout, columns, &row.lanes_now, top)),
        |col, lane| enters_from_top(col, lane) && !joins_out_of(col),
        None,
    );
    for (col, lane_paint) in incoming {
        let color = lane(top(col, lane_paint.color_ix));
        let dotted = lane_paint.dotted() || lane_paint.reserved() || !lane_paint.incoming();
        if pinned_behind(col) && !joins_node(col) {
            above.clear_node(radius, color, dotted, window);
        } else {
            above.vertical(left + columns.x(col), color, dotted);
        }
    }

    // Draw joins only when a lane actually reaches the node from above,
    // including linked-worktree connectors. Ref leaders already mark branch
    // tips, so the old horizontal fork stubs no longer need to be painted.
    for edge in &row.joins_in {
        let from = usize::from(edge.from_col);
        let x = columns.x(from);
        if has_incoming_vertical(from) && !same_x(x, node_x) {
            let segment = top(from, edge.color_ix);
            above.turn(
                left + x,
                lane(segment),
                row.lanes_now[from].dotted() || !row.lanes_now[from].incoming(),
                paints_last(from, segment),
            );
        }
    }

    // A merge hands each lane that reached it from another column on to one of
    // its parents, so such a lane joins the node and then carries on down its own
    // column. Above the centre line it has already turned into the node, which
    // leaves nothing on its column there: a straight run down from the centre
    // would start out of thin air, a flat-topped stub beside the join's curve.
    // It leaves the node the way it arrived instead, through a curve drawn with
    // the merge edges below. Only a merge hands lanes on (every other row ends the
    // lanes that join it), so ordinary rows skip the join scan for each lane.
    let leaves_node = |col: usize, lane: history_graph::LanePaint| {
        row.is_merge && !lane.starts_at_node() && joins_out_of(col)
    };

    // Continuations from current row to next row.
    let continuing = continuing_winners(
        row,
        pin_col,
        same_x(node_x, edge_x),
        draw_reserved,
        selected_lane.and_then(|lane| {
            lane.column_in(layout, columns, &row.lanes_next, |col, color| {
                layout.outgoing(col, color)
            })
        }),
        leaves_node,
    );
    for (out_col, lane_paint) in continuing {
        let x_out = columns.x(out_col);
        let segment = layout.outgoing(out_col, lane_paint.color_ix);
        let color = lane(segment);
        let dotted = lane_paint.dotted() || lane_paint.reserved();
        if lane_paint.starts_at_node() {
            below.turn(left + x_out, color, dotted, paints_last(out_col, segment));
        } else if pinned_behind(out_col)
            && !joins_node(out_col)
            && !row
                .shared_parent_edges()
                .any(|edge| usize::from(edge.to_col) == out_col)
        {
            below.clear_node(radius, color, dotted, window);
        } else {
            below.vertical(left + x_out, color, dotted);
        }
    }

    let mut separated = SmallVec::<[u16; 2]>::new();
    for link in layout.merge_lanes(columns.merge_gaps) {
        let x = left + grid.gap_x(link.gap);
        let color = lane(link.segment);
        if link.starts {
            separated.push(link.target);
            below.turn(x, color, link.dotted, false);
        } else if link.ends {
            above.turn(x, color, link.dotted, false);
        } else {
            above.vertical(x, color, link.dotted);
            below.vertical(x, color, link.dotted);
        }
    }

    for edge in row.shared_parent_edges() {
        if separated.contains(&edge.to_col) {
            continue;
        }
        let col = usize::from(edge.to_col);
        let x = columns.x(col);
        if !same_x(node_x, x) {
            let parent = layout.shared_parent(edge);
            below.turn(
                left + x,
                lane(parent),
                row.node_dotted,
                paints_last(col, parent),
            );
        }
    }
    for edge in &row.joins_in {
        let col = usize::from(edge.from_col);
        if let Some(&next) = row.lanes_next.get(col)
            && next.is_active()
            && (draw_reserved || !next.reserved())
            && row.is_merge
            && !next.starts_at_node()
            && !same_x(columns.x(col), node_x)
        {
            let parent = layout.outgoing(col, next.color_ix);
            below.turn(
                left + columns.x(col),
                lane(parent),
                row.node_dotted,
                paints_last(col, parent),
            );
        }
    }
    HalfRow::paint(&above, &below, window);

    // Within one paint layer gpui draws all quads before any path, so the
    // node (a quad) would sit under the lane lines no matter the call
    // order. A nested layer gives the node a strictly higher draw order;
    // its bounds include the author disc and its soft selection glow.
    let node_layer_half = radius + scaled_px(8.0);
    let node_layer_bounds = Bounds::new(
        point(left + node_x - node_layer_half, y_center - node_layer_half),
        size(node_layer_half * 2.0, node_layer_half * 2.0),
    );
    window.paint_layer(node_layer_bounds, |window| {
        super::history_node::paint_selection_glow(
            theme,
            node_bounds,
            bounds,
            node_color,
            selection,
            window,
        );
        if is_stash_node {
            paint_icon_node(
                ui_scale::UiScale::from_window(window).with_appearance(theme.metrics),
                node_bounds,
                icons::GIT_STASH_NODE_ICON_PATH,
                row_background,
                node_color,
                window,
                cx,
            );
        } else if row.is_merge {
            paint_icon_node(
                ui_scale::UiScale::from_window(window).with_appearance(theme.metrics),
                node_bounds,
                icons::GIT_MERGE_ICON_PATH,
                row_background,
                node_color,
                window,
                cx,
            );
        } else {
            history_canvas::paint_history_author_node(
                theme,
                node_bounds,
                row_visual,
                author,
                initials_reveal,
                row.node_dotted,
                window,
            );
        }
    });
}

/// The lane-coloured wash down the right edge of the graph column, tying a row's
/// node to the border on its message cell. Shared by the commit rows and the two
/// uncommitted-changes rows so all three fade identically.
pub(super) fn paint_graph_fade(
    color: gpui::Rgba,
    graph_bounds: Bounds<Pixels>,
    fade_width: Pixels,
    opacity: f32,
    window: &mut Window,
) {
    if graph_bounds.size.width <= px(0.0) || opacity <= 0.0 {
        return;
    }
    let fade_w = graph_bounds.size.width.min(fade_width);
    window.paint_quad(
        PaintQuad::new(Bounds::new(
            point(graph_bounds.right() - fade_w, graph_bounds.top()),
            size(fade_w, graph_bounds.size.height),
        ))
        .background(gpui::linear_gradient(
            90.0,
            gpui::linear_color_stop(with_alpha(color, 0.0), 0.0),
            gpui::linear_color_stop(with_alpha(color, opacity), 1.0),
        )),
    );
}

/// The worktree above can share a commit with another branch. Carry its
/// colour and lane across the row boundary until it meets the commit.
#[derive(Clone, Copy, Debug)]
pub(super) struct WorktreeConnector {
    col: usize,
    lane_col: usize,
    color: history_graph::LaneColorIx,
}

impl WorktreeConnector {
    fn summary(color: history_graph::LaneColorIx) -> Self {
        Self {
            col: 0,
            lane_col: 0,
            color,
        }
    }

    fn from_band(row: &history_graph::GraphRow, node: BandNode) -> Self {
        let col = usize::from(node.exit_col);
        // Where a band curves into an existing lane at its lower edge,
        // the next row continues the lane already passing through it.
        let color = row
            .lanes_now
            .get(col)
            .filter(|lane| lane.incoming())
            .map_or(node.color_ix, |lane| lane.color_ix);
        Self {
            col,
            lane_col: node.lane_col(row),
            color,
        }
    }
}

fn incoming_segment(
    layout: &history_graph::RowLayout,
    connector: Option<WorktreeConnector>,
    col: usize,
    color: history_graph::LaneColorIx,
) -> history_graph::LaneSegment {
    match connector {
        Some(above) if above.col == col => layout.incoming(above.lane_col, above.color),
        _ => layout.incoming(col, color),
    }
}

/// A stack of bands can contain both a detached and a branch worktree
/// at the same commit. Resolve the exit using the row directly above.
pub(super) fn worktree_connector(
    plan: &crate::view::caches::HistoryListPlan,
    graph_rows: &[history_graph::GraphRow],
    worktree_dirty: &[gitcomet_core::domain::WorktreeDirtySummary],
    list_ix: usize,
    graph_start: usize,
    summary_color: history_graph::LaneColorIx,
    colors: &crate::view::lane_colors::BranchLaneColors,
) -> Option<WorktreeConnector> {
    use crate::view::caches::HistoryListRow;

    match plan.row_at(list_ix.checked_sub(1)?)? {
        HistoryListRow::WorkingTreeSummary => Some(WorktreeConnector::summary(summary_color)),
        HistoryListRow::WorktreeUncommitted {
            visible_ix,
            worktree_ix,
        } => {
            let row = graph_rows.get(visible_ix.checked_sub(graph_start)?)?;
            let node = worktree_band_node(row, worktree_dirty.get(worktree_ix)?, colors);
            Some(WorktreeConnector::from_band(row, node))
        }
        HistoryListRow::Commit { .. } => None,
    }
}

mod selection;
pub(in crate::view) use selection::{
    LaneStart, SelectedLane, selected_lane_at, selected_lane_span,
};

pub(in crate::view) fn node_lane(
    theme: AppTheme,
    col: usize,
    color_ix: history_graph::LaneColorIx,
    row_ix: usize,
    selected: Option<&SelectedLane>,
) -> (gpui::Rgba, Option<bool>) {
    let related = selected.map(|lane| lane.covers(row_ix, col, color_ix));
    (lane_wash_color(theme, color_ix, related), related)
}

pub(super) fn lane_wash_color(
    theme: AppTheme,
    color_ix: history_graph::LaneColorIx,
    related: Option<bool>,
) -> gpui::Rgba {
    use crate::view::lane_colors::{LaneTone, lane_rgba};
    let tone = if related == Some(false) {
        LaneTone::Washed
    } else {
        LaneTone::Full
    };
    lane_rgba(theme, color_ix, tone)
}

fn lane_segment_color(
    theme: AppTheme,
    segment: history_graph::LaneSegment,
    gaps: usize,
    selected: Option<&SelectedLane>,
) -> gpui::Rgba {
    lane_wash_color(
        theme,
        segment.point.color,
        selected.map(|lane| lane.contains_segment(segment, gaps)),
    )
}

#[derive(Clone, Copy, Debug)]
pub(super) struct BandNodePaint {
    pub(super) list_ix: usize,
    pub(super) col: u16,
    pub(super) color: gpui::Rgba,
    pub(super) exit_col: u16,
}

/// The column and colour a band's node sits on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct BandNode {
    pub(in crate::view) col: u16,
    /// Column the node's connector leaves the band's bottom edge on. Differs
    /// from `col` when the node had to take a column of its own, in which case
    /// the band curves across into the commit below.
    pub(in crate::view) exit_col: u16,
    pub(in crate::view) color_ix: history_graph::LaneColorIx,
}

impl BandNode {
    pub(super) fn lane_col(self, row: &history_graph::GraphRow) -> usize {
        join_col(row, usize::from(self.exit_col), self.color_ix)
    }

    pub(super) fn lane_color(
        self,
        theme: AppTheme,
        row: &history_graph::GraphRow,
        row_ix: usize,
        selected: Option<&SelectedLane>,
    ) -> (gpui::Rgba, Option<bool>) {
        let related =
            selected.map(|lane| lane.on_primary(row_ix, self.lane_col(row), self.color_ix));
        (lane_wash_color(theme, self.color_ix, related), related)
    }
}

fn join_col(row: &history_graph::GraphRow, col: usize, color: history_graph::LaneColorIx) -> usize {
    // A paint-only fork belongs to the node unless it carries a separate
    // lane of its own. A second worktree at the tip can have a third colour
    // that exists only on the node's badge.
    if row.lanes_now.get(col).is_some_and(|lane| {
        !lane.incoming() && (row.node_color_ix == color || lane.color_ix != color)
    }) {
        usize::from(row.node_col)
    } else {
        col
    }
}

pub(super) fn worktree_band_node(
    row: &history_graph::GraphRow,
    summary: &gitcomet_core::domain::WorktreeDirtySummary,
    colors: &crate::view::lane_colors::BranchLaneColors,
) -> BandNode {
    let mut node = band_node_for(row, summary.branch.is_some() && !summary.detached);
    if let Some(color) = colors.linked_worktree(summary) {
        node.color_ix = color;
    }
    node
}

/// Where a worktree's uncommitted node belongs on the row it sits above.
///
/// A branch that has fallen behind does not own the lane its head commit is
/// drawn on — the graph gives it a lane of its own, born at that commit and
/// drawn as a whisker into the node (`history_graph.rs`, the `force_branch_head_lane`
/// fork). A worktree checked out on such a branch belongs on *that* lane, in its
/// colour; putting it on the commit's lane claims the work sits on the branch
/// that happens to own the column, which is a different branch entirely.
///
/// A fork lane is recognised the same way the painter recognises it: a join edge
/// whose source lane is born on this row rather than carried into it. There is
/// at most one such lane per row. `on_branch` is false for a detached worktree,
/// which has no branch to claim the fork.
pub(in crate::view) fn band_node_for(row: &history_graph::GraphRow, on_branch: bool) -> BandNode {
    let fork = on_branch.then(|| {
        row.joins_in.iter().find(|edge| {
            edge.from_col != edge.to_col
                && row
                    .lanes_now
                    .get(usize::from(edge.from_col))
                    .is_some_and(|lane| lane.is_active() && !lane.incoming())
        })
    });
    let (natural_col, color_ix) = match fork.flatten() {
        Some(edge) => (edge.from_col, edge.color_ix),
        None => (row.node_col, row.node_color_ix),
    };

    // Uncommitted changes are not a commit: nothing descends from them, so the
    // node must never sit on a lane that runs *past* it. On a lane carried in
    // from the row above it would read as a link in that lane's chain -- as if
    // the changes were an ancestor of whatever is above. A lane born at the
    // commit below has nothing above it and is safe to sit on; anything else
    // pushes the node out to a column of its own.
    let passes_through = row
        .lanes_now
        .get(usize::from(natural_col))
        .is_some_and(|lane| lane.is_active() && lane.incoming());
    if passes_through {
        BandNode {
            // One past the last lane: always free, and the graph column's
            // trailing margin leaves room for it.
            col: row.lanes_now.len() as u16,
            exit_col: row.node_col,
            color_ix,
        }
    } else {
        BandNode {
            col: natural_col,
            exit_col: natural_col,
            color_ix,
        }
    }
}

/// Which halves of a band row a lane occupies. The painter resolves the same
/// halves lane by lane; this stays as the reference for its tests.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct BandLaneSegment {
    pub(super) col: usize,
    pub(super) color_ix: history_graph::LaneColorIx,
    /// Top edge down to the row's centre.
    pub(super) has_top: bool,
    /// Centre down to the bottom edge.
    pub(super) has_bottom: bool,
}

/// Decides what a band row draws, given the `lanes_now` of the commit below it.
///
/// The band's top edge has to match the bottom edge of whatever sits above, and
/// its bottom edge has to match the commit's top edge. `paint_history_graph`
/// only draws a top-half segment for lanes that are `incoming()` (or that
/// `connect_from_top_col` names), because `lanes_now` also carries lanes that are
/// *born* at that commit — a newborn lane, or a branch head forking off. Those
/// have nothing above them, so the band must not draw through them either.
///
/// The one exception is the band's own column: our node connects down into the
/// commit's node, so it always gets a bottom half even when the lane starts there.
#[cfg(test)]
pub(super) fn band_lane_segments(
    lanes: &[history_graph::LanePaint],
    node_col: usize,
    connect_from_top_col: Option<usize>,
) -> SmallVec<[BandLaneSegment; 8]> {
    lanes
        .iter()
        .enumerate()
        .filter_map(|(col, lane)| {
            if !lane.is_active() {
                return None;
            }
            let passes_through = lane.incoming() || connect_from_top_col == Some(col);
            let segment = BandLaneSegment {
                col,
                color_ix: lane.color_ix,
                has_top: passes_through,
                has_bottom: passes_through || col == node_col,
            };
            (segment.has_top || segment.has_bottom).then_some(segment)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_history_graph_band(
    theme: AppTheme,
    lanes: &[history_graph::LanePaint],
    layout: &history_graph::RowLayout,
    connector: Option<WorktreeConnector>,
    draw_reserved: bool,
    selected_lane: Option<&SelectedLane>,
    node: BandNodePaint,
    show_graph_color_marker: bool,
    graph_fade_opacity: f32,
    // What the row is painted over, so the node's middle -- which has to be
    // opaque, or the lane through its column shows inside it -- matches. The
    // caller resolves the row state and hover with the common interaction policy.
    row_background: gpui::Rgba,
    selection: f32,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    if lanes.is_empty() {
        return;
    }

    let scale = ui_scale::UiScale::from_window(window).with_appearance(theme.metrics);
    let scaled_px = ui_scale::scaler(scale);
    let grid = GraphGrid::new(window, scale).at_row(node.list_ix, bounds);

    let left = grid.snap(bounds.left());
    let (y_top, y_center, y_bottom) = grid.row_ys(bounds);
    // Same edge pinning as the commit rows, or the edge line breaks at a band.
    let columns = grid.columns(bounds.size.width);

    // The same wash the commit rows carry into their message border, painted
    // before the lanes so the strokes stay crisp on top of it.
    if show_graph_color_marker {
        paint_graph_fade(
            node.color,
            bounds,
            scaled_px(HISTORY_GRAPH_FADE_WIDTH_PX),
            graph_fade_opacity,
            window,
        );
    }

    let node_x = left + columns.x(usize::from(node.col));
    let exit_x = left + columns.x(usize::from(node.exit_col));
    let node_center = point(node_x, y_center);
    let (mut above, mut below) = HalfRow::pair(node_center, y_top, y_bottom, grid);
    let radius = grid.icon_diameter(scale) * 0.5;
    let mut through = |x, color, dotted| {
        if same_x(x, node_x) {
            above.clear_node(radius, color, dotted, window);
            if !same_x(exit_x, x) {
                below.clear_node(radius, color, dotted, window);
            }
        } else {
            above.vertical(x, color, dotted);
            below.vertical(x, color, dotted);
        }
    };
    let top = |col, color| incoming_segment(layout, connector, col, color);
    let connect_from_top_col = connector.map(|c| c.col);
    let winners = coalesced_lanes(
        lanes,
        columns.pin_col,
        selected_lane.and_then(|selected| selected.column_in(layout, columns, lanes, top)),
        |col, lane| {
            lane.is_active()
                && (lane.incoming() && (draw_reserved || !lane.reserved())
                    || connect_from_top_col == Some(col))
        },
        None,
    );
    for (col, lane) in winners {
        through(
            left + columns.x(col),
            lane_segment_color(
                theme,
                top(col, lane.color_ix),
                columns.merge_gaps,
                selected_lane,
            ),
            lane.dotted() || lane.reserved() || !lane.incoming(),
        );
    }
    for link in layout.merge_lanes(columns.merge_gaps) {
        if !link.starts {
            through(
                left + grid.gap_x(link.gap),
                lane_segment_color(theme, link.segment, columns.merge_gaps, selected_lane),
                link.dotted,
            );
        }
    }
    below.turn(exit_x, node.color, true, false);
    HalfRow::paint(&above, &below, window);

    paint_uncommitted_node(
        theme,
        grid,
        node_center,
        node.color,
        row_background,
        bounds,
        selection,
        window,
    );
}

#[derive(Clone, Copy, Debug)]
struct LaneColumns {
    margin: Pixels,
    pitch: Pixels,
    edge: Pixels,
    pin_col: usize,
    merge_gaps: usize,
}

impl LaneColumns {
    fn x(self, col: usize) -> Pixels {
        if col >= self.pin_col {
            self.edge
        } else {
            self.margin + self.pitch * col as f32
        }
    }
}

/// Design width of a lane stroke.
const LANE_STROKE_PX: f32 = 1.6;

/// Lane geometry on the device-pixel grid. gpui snaps quads (straight runs) but
/// not paths (curves), so off-grid geometry drew one lane at two widths.
#[derive(Clone, Copy, Debug)]
pub(super) struct GraphGrid {
    scale_factor: f32,
    dash_origin: Pixels,
    pub(super) stroke_width: Pixels,
    pub(super) margin_x: Pixels,
    col_gap: Pixels,
    margin_right: Pixels,
    clearance_px: f32,
    pub(super) tangent_length: Pixels,
}

impl GraphGrid {
    pub(super) fn new(window: &Window, scale: ui_scale::UiScale) -> Self {
        Self::for_scale(window.scale_factor(), scale)
    }

    fn for_scale(scale_factor: f32, scale: ui_scale::UiScale) -> Self {
        let growth = super::history_node::graph_font_growth(scale);
        let snap = |value: Pixels| snap_to_device(value, scale_factor);
        let margin_x = snap(scale.px(HISTORY_GRAPH_MARGIN_X_PX) + growth * 0.5);
        let col_gap = snap(scale.px(HISTORY_GRAPH_COL_GAP_PX) + growth);
        let stroke_width = even_device_px(scale.px(LANE_STROKE_PX), scale_factor);
        let author = even_device_px(
            super::history_node::author_diameter(scale, 1.0),
            scale_factor,
        );
        let clearance_px = (f32::from(author + stroke_width) * scale_factor * 0.5).round() + 1.0;
        Self {
            scale_factor,
            dash_origin: px(0.0),
            stroke_width,
            clearance_px,
            margin_x,
            col_gap,
            margin_right: snap(scale.px(HISTORY_GRAPH_MARGIN_RIGHT_PX) + growth * 0.5),
            tangent_length: scale.px(HISTORY_GRAPH_TANGENT_PX),
        }
    }

    pub(super) fn at_row(mut self, list_ix: usize, bounds: Bounds<Pixels>) -> Self {
        let device_height = (f32::from(bounds.size.height) * self.scale_factor).round();
        let height = f64::from(device_height) / f64::from(self.scale_factor);
        let offset = (list_ix as f64 - 0.5) * height;
        let period = f64::from(super::history_shapes::LANE_PERIOD);
        self.dash_origin = self.snap(bounds.top()) - px((offset % period) as f32);
        self
    }

    fn columns(self, width: Pixels) -> LaneColumns {
        let limit = self.snap(width - self.margin_right).max(self.margin_x);
        let device_px = |value: Pixels| (f32::from(value) * self.scale_factor).round();
        let available = device_px(limit - self.margin_x);
        let pitch = device_px(self.col_gap);
        let full = (available / pitch) as usize;
        let spare = available - pitch * full as f32;
        let separate = spare >= self.clearance_px;
        LaneColumns {
            margin: self.margin_x,
            pitch: self.col_gap,
            edge: if separate {
                limit
            } else {
                self.margin_x + self.col_gap * full as f32
            },
            pin_col: full + usize::from(separate),
            merge_gaps: if pitch >= 2.0 * self.clearance_px {
                full
            } else {
                0
            },
        }
    }

    fn gap_x(self, gap: usize) -> Pixels {
        self.snap(self.margin_x + self.col_gap * (gap as f32 + 0.5))
    }

    fn icon_diameter(self, scale: ui_scale::UiScale) -> Pixels {
        self.even(super::history_node::icon_diameter(scale))
    }

    pub(super) fn snap(self, value: Pixels) -> Pixels {
        snap_to_device(value, self.scale_factor)
    }

    fn even(self, value: Pixels) -> Pixels {
        even_device_px(value, self.scale_factor)
    }

    /// The row's top, lane centre line and bottom.
    pub(super) fn row_ys(self, bounds: Bounds<Pixels>) -> (Pixels, Pixels, Pixels) {
        let top = self.snap(bounds.top());
        let bottom = self.snap(bounds.bottom());
        (top, self.snap(top + (bottom - top) / 2.0), bottom)
    }
}

/// An even device width keeps both edges on pixels around a whole-pixel centre,
/// as lane centre lines are.
fn even_device_px(value: Pixels, scale_factor: f32) -> Pixels {
    super::history_shapes::device_px(value * 0.5, scale_factor) * 2.0
}

/// Rounds to a device pixel the way gpui snaps quads (halves toward zero).
fn snap_to_device(value: Pixels, scale_factor: f32) -> Pixels {
    let device = f32::from(value) * scale_factor;
    px((device.abs() - 0.5).ceil().copysign(device) / scale_factor)
}

/// A straight vertical run of a lane. A quad rather than a tessellated path:
/// it is the same rectangle a butt-capped stroke yields, without lyon's per-path
/// buffers, and verticals are most of what a row draws. Quads paint under any
/// path in the layer, so only a curve can now cover a straight run.
pub(super) fn paint_vertical_segment(
    x: Pixels,
    y_from: Pixels,
    y_to: Pixels,
    stroke_width: Pixels,
    color: gpui::Rgba,
    window: &mut Window,
) {
    gitcomet_core::history_perf::record(gitcomet_core::history_perf::Work::PaintSegmentQuad);
    window.paint_quad(
        PaintQuad::new(Bounds::new(
            point(x - stroke_width * 0.5, y_from),
            size(stroke_width, y_to - y_from),
        ))
        .background(color),
    );
}

pub(super) fn paint_lane_vertical(
    x: Pixels,
    from: Pixels,
    to: Pixels,
    grid: GraphGrid,
    color: gpui::Rgba,
    dotted: bool,
    window: &mut Window,
) {
    if dotted {
        super::history_shapes::paint_dashed_vertical(
            x,
            from,
            to,
            grid.stroke_width,
            grid.dash_origin,
            color,
            window,
        );
    } else {
        paint_vertical_segment(x, from, to, grid.stroke_width, color, window);
    }
}

/// Pixel-aligned straight connectors are rectangles. Avoid a path scratch
/// texture and rasterization/compositing passes for these ordinary lane exits.
/// Fractional edges, clipped strokes and nearly collinear connectors retain
/// the original path so their MSAA coverage and endpoints stay unchanged.
pub(super) fn paint_straight_connector(
    from: gpui::Point<Pixels>,
    to: gpui::Point<Pixels>,
    width: Pixels,
    color: gpui::Rgba,
    window: &mut Window,
) {
    if from == to || width <= px(0.0) {
        return;
    }
    let bounds = if from.x == to.x {
        Some(Bounds::new(
            point(from.x - width * 0.5, from.y.min(to.y)),
            size(width, (to.y - from.y).abs()),
        ))
    } else if from.y == to.y {
        Some(Bounds::new(
            point(from.x.min(to.x), from.y - width * 0.5),
            size((to.x - from.x).abs(), width),
        ))
    } else {
        None
    };
    let scale = window.scale_factor();
    let aligned = |value: Pixels| {
        let device = f32::from(value) * scale;
        (device - device.round()).abs() < 0.001
    };
    let mask = window.content_mask();
    if let Some(bounds) = bounds.filter(|bounds| {
        // Paths preserve fractional clip coverage; quads snap their masks.
        // Keep that behavior when a connector reaches a clip or fade edge.
        bounds.intersect(&mask.bounds) == *bounds
            && mask.fade_out == gpui::Edges::default()
            && [bounds.left(), bounds.right(), bounds.top(), bounds.bottom()]
                .into_iter()
                .all(aligned)
    }) {
        gitcomet_core::history_perf::record(gitcomet_core::history_perf::Work::PaintSegmentQuad);
        // Its own layer keeps the stroke's painter order, as a path's would.
        window.paint_layer(bounds, |window| {
            window.paint_quad(PaintQuad::new(bounds).background(color))
        });
    } else {
        let mut path = gpui::PathBuilder::stroke(width);
        path.move_to(from);
        path.line_to(to);
        if let Ok(path) = path.build() {
            gitcomet_core::history_perf::record(gitcomet_core::history_perf::Work::PaintPath);
            window.paint_path(path, color);
        }
    }
}

/// Whether two x-offsets draw as one line. A connector between them is no curve.
fn same_x(a: Pixels, b: Pixels) -> bool {
    (a - b).abs() < px(0.5)
}

/// Paint order key for a lane. Lanes pinned to the edge share one x and the last
/// one painted wins, so there the selected lane goes last. Everywhere else lanes
/// keep column order.
fn edge_paint_last(on_edge: bool, selected: impl FnOnce() -> bool) -> bool {
    on_edge && selected()
}

fn tangent_length(preferred: Pixels, dx: Pixels, vertical: Pixels) -> Pixels {
    preferred.min(dx.abs()).min(vertical.max(px(0.0)))
}

/// Icon and uncommitted nodes share the author nodes' lane-coloured outline and
/// faint fill. Composite over the actual row background so the opaque middle
/// hides lane strokes.
fn paint_node_disc(
    scale: ui_scale::UiScale,
    disc: Bounds<Pixels>,
    row_background: gpui::Rgba,
    lane_color: gpui::Rgba,
    window: &mut Window,
) {
    let background = crate::theme::composite_over(row_background, with_alpha(lane_color, 0.12));
    super::history_shapes::paint_rounded_rect(
        disc,
        disc.size.width * 0.5,
        background,
        super::history_node::ring_width(scale, window.scale_factor()),
        lane_color,
        window,
    );
}

/// Merge and stash nodes: the shared disc with a glyph in the lane colour.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_icon_node(
    scale: ui_scale::UiScale,
    disc: Bounds<Pixels>,
    icon_path: &'static str,
    row_background: gpui::Rgba,
    lane_color: gpui::Rgba,
    window: &mut Window,
    cx: &mut App,
) {
    paint_node_disc(scale, disc, row_background, lane_color, window);

    // gpui orders primitives within a layer by kind, and the sprite `paint_svg`
    // emits sorts after quads, so the glyph lands on top of the disc without
    // needing a layer of its own.
    let glyph = scale.ui_text(10.5).min(disc.size.width * 0.6);
    super::diff_canvas::paint_centered_svg_icon(icon_path, disc, glyph, lane_color, window, cx);
}

/// The uncommitted-changes node is the shared disc, left empty, with its
/// selection halo. `background` must be what the row is painted over, tints included.
/// A nested layer keeps both above the lane strokes; quads otherwise draw under
/// every path in the layer regardless of call order.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_uncommitted_node(
    theme: AppTheme,
    grid: GraphGrid,
    center: Point<Pixels>,
    ring_color: gpui::Rgba,
    background: gpui::Rgba,
    cell_bounds: Bounds<Pixels>,
    selection: f32,
    window: &mut Window,
) {
    let scale = ui_scale::UiScale::from_window(window).with_appearance(theme.metrics);
    let scaled_px = ui_scale::scaler(scale);
    let diameter = grid.icon_diameter(scale);
    let disc = Bounds::new(
        point(center.x - diameter * 0.5, center.y - diameter * 0.5),
        size(diameter, diameter),
    );
    window.paint_layer(disc.dilate(scaled_px(8.0)), |window| {
        super::history_node::paint_selection_glow(
            theme,
            disc,
            cell_bounds,
            ring_color,
            selection,
            window,
        );
        // Uncommitted work is on no commit yet, so its ring is dashed.
        super::history_shapes::paint_dashed_circle(
            disc,
            crate::theme::composite_over(background, with_alpha(ring_color, 0.12)),
            super::history_node::ring_width(scale, window.scale_factor()),
            ring_color,
            window,
        );
    });
}

#[cfg(test)]
mod author_node_geometry_tests;
#[cfg(test)]
mod band_tests;
#[cfg(test)]
mod coalescing_regression_tests;
#[cfg(test)]
mod lane_coalescing_regression_tests;
#[cfg(test)]
mod merge_rejoin_regression_tests;
#[cfg(test)]
mod tests;
