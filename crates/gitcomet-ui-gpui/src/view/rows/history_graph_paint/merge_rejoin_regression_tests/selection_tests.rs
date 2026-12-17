use super::*;
use crate::view::rows::history_shapes::vertical_ink;

const LOGIN: &str = "3d97c62fd9af662bf136855f81a7c0e37d758472";
const WAIT: &str = "937ea81874d4436e4c10ffa06c082b760e9f3b3b";
const RECOVERY: &str = "44149a771b3276dac1397811dbb8ce1a2dd1cf35";
const DIAGNOSTICS: &str = "feaeeba0e7fd38c5cc6e45f1f5eaad8e090fe80f";
const BROWSER: &str = "65fabf3d73d1696ae255dcecc461faac646c1065";

const EXECUTOR: &str = "81cee60f4d4118282e737478894313d0374d2436";
const QUOTES: &str = "57ea670211ba8f03f7a596e82b67e7692e84d558";
const DISCOVERY: &str = "791390ec840a8e68d091b4fe3126673942fdea9f";
const MIGRATIONS: &str = "7c8b83fcd43d6e8bff8503a193e50c716f319f45";
const QUEUE: &str = "20c6cc05d3d7a1bc04b0ab5d31eb4a648e77017c";
const BASE: &str = "22b4123237214caee81fccb3af072448e50f34ed";

type TestGraph = (
    Vec<history_graph::GraphRow>,
    std::sync::Arc<history_graph::MergeRoutes>,
);

fn login_graph() -> TestGraph {
    let commits = [
        commit(LOGIN, &[RECOVERY, WAIT]),
        commit(WAIT, &[BROWSER]),
        commit(RECOVERY, &[BROWSER, DIAGNOSTICS]),
        commit(DIAGNOSTICS, &[BROWSER]),
        commit(BROWSER, &[]),
    ];
    history_graph::compute_graph_lanes_styled(
        &commits,
        [WAIT, DIAGNOSTICS],
        Some(LOGIN),
        &[],
        // Leave WAIT unseeded so that it takes a new colour at its tip.
        &crate::view::lane_colors::TipColors::for_test(&[(DIAGNOSTICS, 7)]),
    )
}

fn discovery_graph() -> TestGraph {
    let commits = [
        commit(EXECUTOR, &[DISCOVERY, QUOTES]),
        commit(QUOTES, &[DISCOVERY]),
        commit(DISCOVERY, &[QUEUE, MIGRATIONS]),
        commit(MIGRATIONS, &[BASE]),
        commit(QUEUE, &[BASE, "525de3be7e272e908e744be4037e22fee642e3be"]),
        commit("525de3be7e272e908e744be4037e22fee642e3be", &[]),
        commit(BASE, &[]),
    ];
    history_graph::compute_graph_lanes_styled(
        &commits,
        [QUOTES, DISCOVERY, MIGRATIONS],
        Some(EXECUTOR),
        &[],
        // The reused column deliberately keeps its colour across the merge.
        &crate::view::lane_colors::TipColors::for_test(&[(QUOTES, 6), (MIGRATIONS, 6)]),
    )
}

fn assert_full_lane(quads: &[gpui::Quad], x: f32, color: gpui::Rgba) {
    let mut end = 0.;
    for (top, bottom) in lane_intervals(quads, x) {
        assert_eq!(top, end);
        end = bottom;
    }
    assert_eq!(end, 28.);
    for quad in quads
        .iter()
        .filter(|q| q.corner_radii.top_left.0 == 0.0 && (q.bounds.center().x.0 - x).abs() < 0.5)
    {
        assert_eq!(quad.background, color.into());
    }
}

fn pinned_columns(col: usize) -> LaneColumns {
    let grid = GraphGrid::for_scale(1.0, ui_scale::UiScale::from_percent(100));
    let columns = grid.columns(grid.margin_x + grid.col_gap * col as f32 + grid.margin_right);
    assert_eq!(columns.pin_col, col);
    columns
}

fn vertical_at(quads: &[gpui::Quad], x: f32, y: f32) -> gpui::Background {
    let mut strokes = quads.iter().filter(|q| {
        q.corner_radii.top_left.0 == 0.0
            && (q.bounds.center().x.0 - x).abs() < 0.5
            && vertical_ink(q)
                .iter()
                .any(|&(top, bottom)| top <= y && y < bottom)
    });
    let line = strokes.next().expect("a lane crosses this point");
    assert!(
        strokes.next().is_none(),
        "overlapping strokes at ({x}, {y})"
    );
    vertical_color(line)
}

#[gpui::test]
fn selecting_login_highlights_only_the_incoming_half_of_its_direct_parent(
    cx: &mut gpui::TestAppContext,
) {
    let (rows, routes) = login_graph();
    let (view, cx) = cx.add_window_view(|_, _| GraphPaintView(Rc::new(|_, _| {})));
    let theme = AppTheme::gitcomet_dark();
    let parent = &rows[1];
    let selected = selected_lane_at(&rows, &routes, 0, None);
    let (quads, xs, _) = paint_row_with(
        &view,
        cx,
        theme,
        parent,
        (1, routes.row(1), selected),
        |_| px(240.0),
    );
    let x = xs[usize::from(parent.node_col)];
    for (y, active) in [(1.0, true), (27.0, false)] {
        assert_eq!(
            vertical_at(&quads, x, y),
            lane_wash_color(theme, parent.node_color_ix, Some(active)).into(),
            "y {y}"
        );
    }
}

#[test]
fn a_direct_parent_highlight_excludes_its_uncommitted_worktree() {
    let (rows, routes) = discovery_graph();
    let theme = AppTheme::gitcomet_dark();
    let parent = &rows[1];
    let band = band_node_for(parent, true);
    for (anchor, worktree_color) in [(0, None), (1, None), (1, Some(band.color_ix))] {
        let selection = selected_lane_at(&rows, &routes, anchor, worktree_color)
            .unwrap()
            .relative_to(1);
        assert!(selection.covers(0, parent.node_col.into(), parent.node_color_ix));
        let (color, related) = band.lane_color(theme, parent, 0, Some(&selection));
        assert_eq!(related, Some(anchor == 1));
        assert_eq!(color, lane_wash_color(theme, band.color_ix, related));
    }
}

#[gpui::test]
fn shared_direct_parents_highlight_only_the_selected_connection_at_each_width(
    cx: &mut gpui::TestAppContext,
) {
    let commits = [
        commit("dev", &["base"]),
        commit("first", &["first-parent", "base"]),
        commit("second", &["second-parent", "base"]),
        commit("first-parent", &[]),
        commit("second-parent", &[]),
        commit("base", &["root"]),
        commit("root", &[]),
    ];
    let (rows, routes) = history_graph::compute_graph_lanes_styled(
        &commits,
        [],
        Some("dev"),
        &[false, true],
        &Default::default(),
    );
    let (view, cx) = cx.add_window_view(|_, _| GraphPaintView(Rc::new(|_, _| {})));
    let theme = AppTheme::gitcomet_dark();
    let color = rows[5].node_color_ix;
    // As with 9b54aebe and a0ba5345, the main lane and both merges
    // share a parent. Only selecting a merge should light its curve.
    for anchor in [0, 1, 2, 5] {
        let selection = selected_lane_at(&rows, &routes, anchor, None).unwrap();
        for ix in [0, 5, 6] {
            assert_eq!(
                selection.covers(ix, 0, color),
                ix == 5 || !rows[anchor].is_merge,
                "row {ix}"
            );
        }
        for merge in [1, 2] {
            let edge = rows[merge].shared_parent_edges().next().unwrap();
            let segment = routes.row(merge).shared_parent(edge);
            assert_eq!(
                selection.contains_segment(segment, 0),
                anchor == merge,
                "selected row {anchor}, merge row {merge}"
            );
        }
        for (width, gaps) in [(61.0, 0), (62.0, 1), (200.0, 2)] {
            let (quads, xs, _) = paint_row_with(
                &view,
                cx,
                theme,
                &rows[3],
                (3, routes.row(3), Some(selection.clone())),
                |_| px(width),
            );
            let active = if rows[anchor].is_merge && anchor <= gaps {
                anchor
            } else {
                0
            };
            for lane in 0..=gaps {
                let x = if lane == 0 {
                    xs[0]
                } else {
                    (xs[lane - 1] + xs[lane]) * 0.5
                };
                assert_eq!(
                    vertical_at(&quads, x, 4.),
                    lane_wash_color(theme, color, Some(lane == active)).into(),
                    "selected {anchor}, width {width}, lane {lane}"
                );
            }
        }
    }
}

#[gpui::test]
fn the_top_connector_keeps_the_worktrees_colour_at_a_shared_tip(cx: &mut gpui::TestAppContext) {
    let commits = [commit("shared", &["root"]), commit("root", &[])];
    let mut tips = crate::view::lane_colors::TipColors::for_test(&[("shared", 1)]);
    tips.worktree = Some(7);
    let (rows, routes) =
        history_graph::compute_graph_lanes_styled(&commits, ["shared"], Some("shared"), &[], &tips);
    let theme = AppTheme::gitcomet_dark();
    let (view, cx) = cx.add_window_view(|_, _| GraphPaintView(Rc::new(|_, _| {})));
    assert_eq!(rows[0].node_color_ix, 1);
    for (worktree, bright) in [(Some(7), true), (None, false)] {
        let selection = selected_lane_at(&rows, &routes, 0, worktree);
        let (quads, xs, _) = paint_connected_row(
            &view,
            cx,
            theme,
            &rows[0],
            (0, routes.row(0), selection),
            Some(WorktreeConnector::summary(7)),
            |_| px(240.0),
        );
        assert_eq!(
            vertical_at(&quads, xs[0], 1.),
            lane_wash_color(theme, 7, Some(bright)).into()
        );
        assert_eq!(
            vertical_at(&quads, xs[0], 27.),
            lane_wash_color(theme, 1, Some(!bright)).into()
        );
    }
}

fn worktree_on_an_earlier_branch_tip() -> TestGraph {
    let commits = [
        commit("head", &["root"]),
        commit("topic", &["base"]),
        commit("base", &["root"]),
        commit("root", &[]),
    ];
    history_graph::compute_graph_lanes_styled(
        &commits,
        ["head", "topic", "base"],
        Some("head"),
        &[],
        &crate::view::lane_colors::TipColors::for_test(&[("head", 1), ("topic", 3), ("base", 7)]),
    )
}

#[test]
fn a_linked_worktree_sharing_a_fork_tip_keeps_its_own_badge_colour() {
    let (rows, routes) = worktree_on_an_earlier_branch_tip();
    let row = &rows[2];
    let fork = band_node_for(row, true);
    assert_ne!(fork.col, row.node_col);
    // The branch that owns the tip is colour 7, the second worktree is 8.
    let alias = BandNode {
        color_ix: 8,
        ..fork
    };
    let selection = selected_lane_at(&rows, &routes, 2, Some(8)).unwrap();
    let theme = AppTheme::gitcomet_dark();
    assert_eq!(
        alias.lane_color(theme, row, 2, Some(&selection)).1,
        Some(true)
    );
    assert_eq!(
        fork.lane_color(theme, row, 2, Some(&selection)).1,
        Some(false)
    );
}

#[test]
fn a_selected_worktrees_connector_to_its_fork_stays_bright() {
    let (rows, routes) = worktree_on_an_earlier_branch_tip();
    let row = &rows[2];
    let fork = band_node_for(row, true);
    let edge = row
        .joins_in
        .iter()
        .find(|edge| edge.from_col == fork.col)
        .unwrap();
    let connector = incoming_segment(
        &routes.row(2),
        Some(WorktreeConnector::from_band(row, fork)),
        usize::from(edge.from_col),
        edge.color_ix,
    );
    for (anchor, bright) in [(0, false), (1, false), (2, true)] {
        let selection = selected_lane_at(&rows, &routes, anchor, None).unwrap();
        assert_eq!(
            selection.contains_segment(connector, 4),
            bright,
            "selected row {anchor}"
        );
    }
}

fn merges_sharing_base(
    other_parents: [&str; 2],
    tips: &crate::view::lane_colors::TipColors,
) -> TestGraph {
    let commits = [
        commit("selected", &["base", "side"]),
        commit("other", &other_parents),
        commit("side", &[]),
        commit("other-parent", &[]),
        commit("base", &[]),
    ];
    history_graph::compute_graph_lanes_styled(&commits, [], Some("selected"), &[], tips)
}

#[test]
fn another_merge_into_the_same_direct_parent_keeps_its_own_curve_dim() {
    let (rows, routes) = merges_sharing_base(["other-parent", "base"], &Default::default());
    let layout = routes.row(1);
    let separate = layout.merge_lanes(8).next().unwrap().segment;
    let joined = layout.shared_parent(rows[1].shared_parent_edges().next().unwrap());
    let own = layout.incoming(0, rows[1].lanes_now[0].color_ix);
    for (anchor, active) in [(0, false), (1, true), (4, false)] {
        let selection = selected_lane_at(&rows, &routes, anchor, None).unwrap();
        assert_eq!(selection.contains_segment(separate, 8), active);
        assert_eq!(selection.contains_segment(joined, 0), active);
        assert_eq!(selection.contains_segment(own, 8), anchor != 1);
    }
}

#[test]
fn a_rejoining_first_parent_only_wins_the_pinned_edge_for_its_own_merge() {
    let (rows, routes) = merges_sharing_base(["base", "other-parent"], &Default::default());
    let via = usize::from(rows[1].node_col);
    let layout = routes.row(2);
    let lanes = &rows[2].lanes_now;
    let segment = layout.incoming(via, lanes[via].color_ix);
    assert_eq!(segment.point.col, rows[4].node_col);
    assert_ne!(usize::from(segment.point.col), via);
    let columns = pinned_columns(via);
    for (anchor, active) in [(0, false), (1, true), (4, false)] {
        let selection = selected_lane_at(&rows, &routes, anchor, None).unwrap();
        assert_eq!(
            selection.contains_segment(segment, columns.merge_gaps),
            active
        );
        assert_eq!(
            selection.column_in(&layout, columns, lanes, |col, color| layout
                .incoming(col, color)),
            active.then_some(via)
        );
    }
}

#[test]
fn a_new_parent_colour_does_not_select_an_incoming_merge_curve() {
    let tips = crate::view::lane_colors::TipColors::for_test(&[("base", 6)]);
    let (rows, routes) = merges_sharing_base(["base", "other-parent"], &tips);
    let via = usize::from(rows[1].node_col);
    let layout = routes.row(2);
    let lanes = &rows[2].lanes_now;
    let selected = selected_lane_at(&rows, &routes, 4, None).unwrap();
    assert_ne!(lanes[via].color_ix, selected.color_ix);
    assert_eq!(
        selected.column_in(&layout, pinned_columns(via), lanes, |col, color| layout
            .incoming(col, color)),
        None
    );
}

#[gpui::test]
fn the_selected_login_parent_lights_the_connection_from_its_merge(cx: &mut gpui::TestAppContext) {
    let (rows, routes) = login_graph();
    let (view, cx) = cx.add_window_view(|_, _| GraphPaintView(Rc::new(|_, _| {})));
    let theme = AppTheme::gitcomet_dark();
    let parent = &rows[1];
    let col = usize::from(parent.node_col);
    assert_ne!(parent.lanes_now[col].color_ix, parent.node_color_ix);
    let selected = selected_lane_at(&rows, &routes, 1, None);
    let (quads, xs, _) = paint_row_with(
        &view,
        cx,
        theme,
        parent,
        (1, routes.row(1), selected.clone()),
        |_| px(240.0),
    );
    let color = history_graph::lane_color(theme, parent.node_color_ix);
    assert_full_lane(&quads, xs[col], color);
    let from_merge = routes
        .row(0)
        .outgoing(col, rows[0].lanes_next[col].color_ix);
    assert_eq!(
        lane_segment_color(theme, from_merge, 8, selected.as_ref()),
        color
    );
}

#[test]
fn only_the_selected_merge_owns_the_shared_route_at_the_pinned_edge() {
    let commits = [
        commit("tip", &["merge"]),
        commit("parallel", &["shared"]),
        commit("side", &["merge"]),
        commit("sibling", &["last"]),
        commit("merge", &["first", "shared", "new", "last"]),
        commit("first", &[]),
        commit("shared", &[]),
        commit("new", &[]),
        commit("last", &[]),
    ];
    let (rows, routes) = history_graph::compute_graph_lanes_styled(
        &commits,
        ["last"],
        Some("tip"),
        &[],
        &crate::view::lane_colors::TipColors::for_test(&[("last", 6)]),
    );
    let selected = selected_lane_at(&rows, &routes, 4, None).unwrap();
    for (ix, row) in rows.iter().enumerate().skip(5) {
        assert!(
            selected.covers(ix, row.node_col.into(), row.node_color_ix),
            "parent {ix}"
        );
    }
    let carried = usize::from(rows[2].node_col);
    let layout = routes.row(5);
    let lanes = &rows[5].lanes_now;
    assert!(usize::from(rows[6].node_col) < carried);
    let columns = pinned_columns(carried);
    for anchor in [4, 6] {
        let selected = selected_lane_at(&rows, &routes, anchor, None).unwrap();
        assert_eq!(
            selected.contains_segment(
                layout.incoming(carried, lanes[carried].color_ix),
                columns.merge_gaps
            ),
            anchor == 4
        );
        let pinned = selected.column_in(&layout, columns, lanes, |col, color| {
            layout.incoming(col, color)
        });
        // Several of the merge's parents share the pinned column.
        assert_eq!(pinned.is_some(), anchor == 4);
    }
}

#[test]
fn a_merge_lights_its_own_lane_and_each_direct_parent_without_following_nested_merges() {
    let (rows, routes) = login_graph();
    let theme = AppTheme::gitcomet_dark();
    for (anchor, targets) in [(0, [0, 1, 2]), (2, [0, 2, 3])] {
        let selection = selected_lane_at(&rows, &routes, anchor, None);
        for (ix, row) in rows[..4].iter().enumerate() {
            let col = usize::from(row.node_col);
            let related = targets.contains(&ix);
            let (_, active) = node_lane(theme, col, row.node_color_ix, ix, selection.as_ref());
            assert_eq!(active, Some(related), "selected {anchor}, row {ix}");
            if ix == 1 || ix == 3 {
                let merge = ix - 1;
                let point = routes
                    .row(merge)
                    .outgoing(col, rows[merge].lanes_next[col].color_ix);
                assert_eq!(
                    lane_segment_color(theme, point, 8, selection.as_ref()),
                    lane_wash_color(theme, row.node_color_ix, Some(related))
                );
            }
        }
    }
}

#[gpui::test]
fn selecting_quotes_stops_at_discovery_before_the_migrations_connection(
    cx: &mut gpui::TestAppContext,
) {
    let (rows, routes) = discovery_graph();
    let (view, cx) = cx.add_window_view(|_, _| GraphPaintView(Rc::new(|_, _| {})));
    let theme = AppTheme::gitcomet_dark();
    let col = usize::from(rows[1].node_col);
    assert_eq!(rows[1].node_col, rows[3].node_col);
    assert_eq!(rows[2].joins_in[0].from_col, rows[1].node_col);
    assert_eq!(rows[2].lanes_next[col].color_ix, rows[1].node_color_ix);
    for anchor in [1, 3] {
        let selection = selected_lane_at(&rows, &routes, anchor, None);
        for ix in [3, 1] {
            let (quads, xs, _) = paint_row_with(
                &view,
                cx,
                theme,
                &rows[ix],
                (ix, routes.row(ix), selection.clone()),
                |_| px(240.0),
            );
            let color = lane_wash_color(theme, rows[ix].node_color_ix, Some(ix == anchor));
            assert_full_lane(&quads, xs[col], color);
            let junction = routes.row(2);
            let point = if ix == 1 {
                junction.incoming(col, rows[2].lanes_now[col].color_ix)
            } else {
                junction.outgoing(col, rows[2].lanes_next[col].color_ix)
            };
            assert_eq!(
                lane_segment_color(theme, point, 8, selection.as_ref()),
                color
            );
        }
    }
}

#[test]
fn disconnected_tip_does_not_inherit_the_lane_of_a_join_at_a_root() {
    let commits = [
        commit("first", &["root"]),
        commit("winner", &["root"]),
        commit("root", &[]),
        commit("unrelated", &[]),
    ];
    let (rows, routes) = history_graph::compute_graph_lanes_styled(
        &commits,
        [],
        Some("first"),
        &[],
        &crate::view::lane_colors::TipColors::for_test(&[
            ("first", 7),
            ("winner", 6),
            ("unrelated", 6),
        ]),
    );
    let root = &rows[2];
    let other = &rows[3];
    assert_ne!(root.node_col, rows[1].node_col);
    assert_eq!(root.node_col, other.node_col);
    assert_eq!(root.node_color_ix, other.node_color_ix);
    for anchor in [1, 2, 3] {
        let selection = selected_lane_at(&rows, &routes, anchor, None).unwrap();
        for (ix, row) in rows.iter().enumerate().skip(1) {
            let connected = anchor == 3 && ix == 3 || anchor < 3 && ix < 3;
            assert_eq!(
                selection.covers(ix, row.node_col.into(), row.node_color_ix),
                connected,
                "anchor={anchor}, row={ix}"
            );
        }
    }
}
