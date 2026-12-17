use super::*;
use gitcomet_core::domain::{Commit, CommitId};
use gitcomet_core::history_perf::{self, Work};
use std::rc::Rc;

mod selection_tests;

fn commit(id: &str, parent_ids: &[&str]) -> Commit {
    Commit {
        id: CommitId(id.into()),
        parent_ids: parent_ids.iter().map(|p| CommitId((*p).into())).collect(),
        summary: "".into(),
        author: "".into(),
        time: std::time::SystemTime::UNIX_EPOCH,
    }
}

#[test]
fn selecting_a_branch_does_not_light_a_parallel_merge_with_the_same_color() {
    let commits = [
        commit("git-flow", &["flow-parent", "dev"]),
        commit("curved-log", &["edge-fix"]),
        commit("edge-fix", &["base"]),
        commit("dev", &["base"]),
        commit("flow-parent", &["base"]),
        commit("base", &[]),
    ];
    let (rows, routes) = history_graph::compute_graph_lanes_styled(
        &commits,
        ["git-flow", "curved-log", "dev"],
        Some("dev"),
        &[],
        &crate::view::lane_colors::TipColors::for_test(&[("git-flow", 53), ("curved-log", 53)]),
    );
    assert_ne!(rows[0].node_col, rows[1].node_col);
    assert_eq!(rows[0].node_color_ix, rows[1].node_color_ix);
    let theme = AppTheme::gitcomet_dark();
    for (anchor, bright) in [(1, [1, 2]), (0, [0, 4]), (2, [1, 2])] {
        let selection = selected_lane_at(&rows, &routes, anchor, None);
        for ix in [0, 1, 2, 4] {
            let visual = history_canvas::HistoryRowVisual::new(
                theme,
                &rows[ix],
                ix,
                selection.as_ref(),
                gpui::rgba(0),
            );
            assert_eq!(
                visual.lane == history_graph::lane_color(theme, 53),
                bright.contains(&ix),
                "selected {anchor}, row {ix}"
            );
        }
    }
}

type GraphPaint = Rc<dyn Fn(&mut Window, &mut App)>;

struct GraphPaintView(GraphPaint);

impl gpui::Render for GraphPaintView {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let paint = self.0.clone();
        gpui::canvas(|_, _, _| (), move |_, (), window, cx| paint(window, cx)).size_full()
    }
}

#[gpui::test]
fn a_worktree_circle_clears_the_committed_lane_pinned_behind_it(cx: &mut gpui::TestAppContext) {
    let theme = AppTheme::gitcomet_dark();
    let (view, cx) = cx.add_window_view(|_, _| GraphPaintView(Rc::new(|_, _| {})));
    let committed = history_graph::lane_color(theme, 7);
    let worktree = history_graph::lane_color(theme, 2);
    assert_ne!(committed, worktree);
    for device in [1.0, 1.25, 2.0] {
        for exit in [0, 1] {
            let (quads, edge, center, radius) = cx.update(|window, app| {
                window.set_scale_factor(device);
                let scale = ui_scale::UiScale::from_window(window).with_appearance(theme.metrics);
                let grid = GraphGrid::new(window, scale);
                let width = grid.margin_x + grid.col_gap + grid.margin_right;
                let edge = grid.columns(width).edge;
                let radius = grid.icon_diameter(scale) * 0.5;
                let bounds = Bounds::new(point(px(0.0), px(0.0)), size(width, px(40.0)));
                view.update(app, |view, cx| {
                    view.0 = Rc::new(move |window, _| {
                        let lanes = [
                            history_graph::LanePaint::lane(3, true, false),
                            history_graph::LanePaint::lane(7, true, false),
                        ];
                        paint_history_graph_band(
                            theme,
                            &lanes,
                            &Default::default(),
                            None,
                            true,
                            None,
                            BandNodePaint {
                                list_ix: 16,
                                col: 2,
                                color: worktree,
                                exit_col: exit,
                            },
                            false,
                            0.0,
                            theme.colors.surface.canvas,
                            0.0,
                            bounds,
                            window,
                        );
                    });
                    cx.notify();
                });
                let _ = window.draw(app);
                let (_, center, _) = grid.row_ys(bounds);
                (
                    window.painted_quads(),
                    f32::from(edge) * device,
                    f32::from(center) * device,
                    f32::from(radius) * device,
                )
            });
            let mut above = 0;
            let mut below = 0;
            let mut connector = Vec::new();
            for quad in quads.iter().filter(|q| {
                q.corner_radii.top_left.0 == 0.0 && (q.bounds.center().x.0 - edge).abs() < 0.5
            }) {
                if vertical_color(quad) == worktree.into() && exit == 1 {
                    connector.extend(super::super::history_shapes::vertical_ink(quad));
                    continue;
                }
                assert_eq!(quad.background, committed.into());
                let clearance = radius + 4.0 * device;
                if (quad.bounds.bottom().0 - (center - clearance)).abs() < 0.01 {
                    above += 1;
                } else if (quad.bounds.top().0 - (center + clearance)).abs() < 0.01 {
                    below += 1;
                } else {
                    panic!(
                        "solid lane touches worktree at {device}x, exit {exit}, {:?}",
                        quad.bounds
                    );
                }
            }
            assert_eq!(above, 1);
            assert_eq!(below, usize::from(exit == 0));
            if exit == 1 {
                let snap = |y: f32| (y * device - 0.5).ceil();
                assert_eq!(
                    connector,
                    [(snap(20.0), snap(25.0)), (snap(30.0), snap(38.0))]
                );
            }
        }
    }
}

/// When a merge passes an incoming lane on to a parent, the lane curves
/// into the node and back out. Starting the lower half on the original
/// column would leave a disconnected stub beside the node (#713).
#[gpui::test]
fn a_lane_a_merge_hands_on_leaves_the_node_instead_of_a_stub(cx: &mut gpui::TestAppContext) {
    struct Shape {
        name: &'static str,
        commits: Vec<Commit>,
        merge_row: usize,
        /// Columns whose lane joins the merge and carries on below it.
        handed_on: &'static [usize],
        /// Columns whose lane runs straight past the merge.
        passing: &'static [usize],
    }
    let shapes = [
        // The issue's shape: `side` reaches the merge from the next column
        // and carries on to `feature`, the merge's second parent, so the
        // merge edge and the handed-on lane share one curve.
        Shape {
            name: "handed on to the merge's own edge",
            commits: vec![
                commit("tip", &["merge"]),
                commit("side", &["merge"]),
                commit("merge", &["main", "feature"]),
                commit("feature", &["root"]),
                commit("main", &["root"]),
                commit("root", &[]),
            ],
            merge_row: 2,
            handed_on: &[1],
            passing: &[],
        },
        Shape {
            name: "handed on beside another lane to the same parent",
            commits: vec![
                commit("tip", &["merge"]),
                commit("other", &["feature"]),
                commit("side", &["merge"]),
                commit("merge", &["main", "feature"]),
                commit("feature", &["root"]),
                commit("main", &["root"]),
                commit("root", &[]),
            ],
            merge_row: 3,
            handed_on: &[2],
            passing: &[1],
        },
    ];

    let (view, cx) = cx.add_window_view(|_, _| GraphPaintView(Rc::new(|_, _| {})));
    for shape in shapes {
        let name = shape.name;
        let theme = AppTheme::gitcomet_dark();
        let graph =
            history_graph::compute_graph(&shape.commits, theme, std::iter::empty::<&str>(), None);
        let row = graph[shape.merge_row].clone();
        assert!(row.is_merge, "{name}: fixture row is the merge");
        assert_eq!(row.node_col, 0, "{name}: fixture merge sits on column 0");
        for &col in shape.handed_on {
            assert!(
                row.joins_in
                    .iter()
                    .any(|edge| usize::from(edge.from_col) == col),
                "{name}: column {col} must join the merge"
            );
            let lane = row.lanes_next[col];
            assert!(
                lane.is_active() && !lane.starts_at_node(),
                "{name}: and carry on below it as the same lane"
            );
            assert!(
                graph[shape.merge_row + 1].lanes_now[col].incoming(),
                "{name}: the row below continues it from the top"
            );
        }

        let (lanes, xs, curves) = paint_row(&view, cx, theme, &row, |_| px(200.0));
        let on_col = |col: usize| lane_intervals(&lanes, xs[col]);
        for &col in shape.handed_on {
            assert!(
                on_col(col).is_empty(),
                "{name}: column {col} must not run straight down from the centre: {lanes:?}"
            );
        }
        assert_eq!(
            on_col(0),
            [(0., 28.)],
            "{name}: the merge lane is uninterrupted"
        );
        for &col in shape.passing {
            assert_eq!(
                on_col(col),
                [(0., 7.), (13., 15.), (21., 28.)],
                "{name}: column {col} continues between and beyond both crossings"
            );
        }
        assert_eq!(
            curves,
            shape.handed_on.len() as u64 * 2,
            "{name}: each secondary parent has one incoming join and one outgoing curve"
        );
    }
}

/// At narrow widths the outgoing curve and a passing lane can share the
/// edge column. The passing lane needs a straight line through the row.
#[gpui::test]
fn a_handed_on_lane_on_the_edge_line_leaves_the_straight_lane_beside_it(
    cx: &mut gpui::TestAppContext,
) {
    let commits = [
        commit("tip", &["merge"]),
        commit("other", &["feature"]),
        commit("side", &["merge"]),
        commit("merge", &["main", "feature"]),
        commit("feature", &["root"]),
        commit("main", &["root"]),
        commit("root", &[]),
    ];
    let theme = AppTheme::gitcomet_dark();
    let graph = history_graph::compute_graph(&commits, theme, std::iter::empty::<&str>(), None);
    let row = graph[3].clone();
    assert!(
        row.is_merge && row.node_col == 0,
        "fixture row is the merge"
    );
    assert!(
        row.joins_in.iter().any(|edge| edge.from_col == 2)
            && row.lanes_next[2].is_active()
            && !row.lanes_next[2].starts_at_node(),
        "column 2 joins the merge and carries on below it"
    );

    let (view, cx) = cx.add_window_view(|_, _| GraphPaintView(Rc::new(|_, _| {})));
    // Columns from 1 on all land on the edge line.
    let (lanes, xs, curves) = paint_row(&view, cx, theme, &row, |grid| {
        grid.margin_x + grid.col_gap + grid.margin_right
    });
    assert!(
        xs[0] != xs[1] && xs[1] == xs[2],
        "columns 1 and 2 share the edge line: {xs:?}"
    );
    assert_eq!(
        lane_intervals(&lanes, xs[0]),
        [(0., 28.)],
        "the node's lane runs the full height: {lanes:?}"
    );
    assert_eq!(
        lane_intervals(&lanes, xs[1]),
        [(0., 28.)],
        "the lane running past the merge keeps the edge line below the centre: {lanes:?}"
    );
    assert_eq!(
        curves, 2,
        "one curve in from the edge line, one out to it for the merge edge and the handed-on lane"
    );
}

#[gpui::test]
fn crossings_leave_a_six_pixel_opening_without_covering_the_row_background(
    cx: &mut gpui::TestAppContext,
) {
    let commits = [
        commit("main", &["base"]),
        commit("passing", &["older"]),
        commit("side", &["base"]),
        commit("base", &["older"]),
        commit("older", &[]),
    ];
    let theme = AppTheme::gitcomet_dark();
    let graph = history_graph::compute_graph(&commits, theme, [], None);
    let (view, cx) = cx.add_window_view(|_, _| GraphPaintView(Rc::new(|_, _| {})));
    let (quads, xs, paths) = paint_row(&view, cx, theme, &graph[3], |_| px(200.0));
    assert_eq!(paths, 1);
    let runs = lane_intervals(&quads, xs[1]);
    let ink = history_graph::lane_color(theme, graph[1].node_color_ix);
    assert!(
        quads
            .iter()
            .filter(|q| (q.bounds.center().x.0 - xs[1]).abs() < 0.5)
            .all(|q| q.background == ink.into() && q.corner_radii.top_left.0 == 0.0)
    );
    let gap = runs
        .windows(2)
        .map(|pair| pair[1].0 - pair[0].1)
        .sum::<f32>();
    assert!((6.0..=7.0).contains(&gap), "crossing gap is {gap}px");
}

#[gpui::test]
fn matching_lanes_share_strokes_across_the_center_but_style_changes_do_not(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = cx.add_window_view(|_, _| GraphPaintView(Rc::new(|_, _| {})));
    let ink = gpui::rgb(0x67acbe);
    let other = gpui::rgb(0xabcdef);
    let quads = cx.update(|window, app| {
        window.set_scale_factor(1.);
        view.update(app, |view, cx| {
            view.0 = Rc::new(move |window, _| {
                let grid = GraphGrid::new(window, ui_scale::UiScale::from_percent(100));
                let center = point(px(16.), px(16.));
                let (mut above, mut below) = HalfRow::pair(center, px(0.), px(32.), grid);
                above.vertical(px(44.), ink, false);
                below.vertical(px(72.), ink, false);
                above.vertical(px(100.), ink, false);
                below.vertical(px(100.), ink, false);
                above.vertical(px(128.), ink, true);
                below.vertical(px(128.), ink, true);
                above.vertical(px(156.), ink, false);
                below.vertical(px(156.), other, false);
                above.vertical(px(184.), ink, false);
                below.vertical(px(184.), ink, true);
                above.vertical(px(212.), ink, false);
                above.vertical(px(58.), ink, false);
                below.vertical(px(58.), ink, false);
                HalfRow::paint(&above, &below, window);
            });
            cx.notify();
        });
        let _ = window.draw(app);
        window.painted_quads()
    });
    assert_eq!(lane_intervals(&quads, 44.), [(0., 16.)]);
    assert_eq!(lane_intervals(&quads, 58.), [(0., 32.)]);
    assert_eq!(lane_intervals(&quads, 212.), [(0., 16.)]);
    assert_eq!(lane_intervals(&quads, 72.), [(16., 32.)]);
    assert_eq!(lane_intervals(&quads, 100.), [(0., 32.)]);
    assert_eq!(
        lane_intervals(&quads, 128.),
        [(0., 8.), (13., 21.), (26., 32.)]
    );
    assert_eq!(lane_intervals(&quads, 156.), [(0., 16.), (16., 32.)]);
    assert_eq!(
        lane_intervals(&quads, 184.),
        [(0., 16.), (16., 21.), (26., 32.)]
    );
    for quad in quads {
        let changed = quad.bounds.center().x.0 == 156. && quad.bounds.top().0 == 16.;
        assert_eq!(
            vertical_color(&quad),
            if changed { other } else { ink }.into()
        );
    }
}

#[gpui::test]
fn clipping_a_dash_across_the_row_center_preserves_its_phase(cx: &mut gpui::TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, _| GraphPaintView(Rc::new(|_, _| {})));
    for (scale, start, end) in [(1.0, 20., 26.), (1.25, 25., 32.)] {
        cx.update(|window, app| {
            window.set_scale_factor(scale);
            view.update(app, |view, cx| {
                view.0 = Rc::new(|window, _| {
                    let mut grid = GraphGrid::new(window, ui_scale::UiScale::from_percent(100));
                    grid.dash_origin = px(6.);
                    let center = point(px(16.), px(24.));
                    let (mut above, mut below) = HalfRow::pair(center, px(0.), px(48.), grid);
                    let color = gpui::rgb(0x67acbe);
                    above.vertical(px(32.), color, true);
                    below.vertical(px(32.), color, true);
                    above.turn(px(416.), color, false, false);
                    HalfRow::paint(&above, &below, window);
                });
                cx.notify();
            });
            let _ = window.draw(app);
            let runs = lane_intervals(&window.painted_quads(), 32. * scale);
            let device = |y| (f32::from(window.pixel_snap(px(y))) * scale).round();
            assert_eq!(
                runs,
                [
                    (0., device(1.)),
                    (device(6.), device(14.)),
                    (device(19.), start),
                    (end, device(27.)),
                    (device(32.), device(40.)),
                    (device(45.), device(48.)),
                ],
                "scale {scale}"
            );
        });
    }
}

#[gpui::test]
fn two_joins_cross_a_passing_lane_at_separate_heights(cx: &mut gpui::TestAppContext) {
    let commits = [
        commit("main", &["base"]),
        commit("passing", &["older"]),
        commit("near", &["base"]),
        commit("far", &["base"]),
        commit("base", &["older"]),
        commit("older", &[]),
    ];
    let theme = AppTheme::gitcomet_dark();
    let graph = history_graph::compute_graph(&commits, theme, [], None);
    let (view, cx) = cx.add_window_view(|_, _| GraphPaintView(Rc::new(|_, _| {})));
    let (quads, xs, paths) = paint_row(&view, cx, theme, &graph[4], |_| px(200.0));
    assert_eq!(paths, 2);
    let runs = lane_intervals(&quads, xs[1]);
    let clear: f32 = runs.windows(2).map(|pair| pair[1].0 - pair[0].1).sum();
    assert!(clear >= 9.0, "both bends must clear the vertical, {runs:?}");
}

#[gpui::test]
fn the_merge_stroke_keeps_the_parent_hue_and_one_tone_across_row_boundaries(
    cx: &mut gpui::TestAppContext,
) {
    let commits = [
        commit("main", &["side"]),
        commit("merge", &["feature", "side"]),
        commit("side", &["root"]),
        commit("feature", &["root"]),
        commit("root", &[]),
    ];
    let (rows, routes) = history_graph::compute_graph_lanes_styled(
        &commits,
        ["merge", "feature"],
        Some("main"),
        &[],
        &crate::view::lane_colors::TipColors::for_test(&[("merge", 4), ("feature", 6)]),
    );
    let theme = AppTheme::gitcomet_dark();
    let (view, cx) = cx.add_window_view(|_, _| GraphPaintView(Rc::new(|_, _| {})));
    let col = usize::from(rows[1].node_col);
    assert_eq!(col, 1);
    let selected = selected_lane_at(&rows, &routes, 3, None).unwrap();
    for selection in [None, Some(selected)] {
        let mut strokes = Vec::new();
        for (row, graph_row) in rows[..=3].iter().enumerate().skip(1) {
            let (quads, xs, _) = paint_row_with(
                &view,
                cx,
                theme,
                graph_row,
                (row, routes.row(row), selection.clone()),
                |grid| {
                    if selection.is_none() {
                        grid.margin_x + grid.col_gap + grid.margin_right
                    } else {
                        px(200.0)
                    }
                },
            );
            for y in [7., 21.] {
                if (row == 1 && y < 14.) || (row == 3 && y > 14.) {
                    continue;
                }
                let mut lane = quads.iter().filter(|q| {
                    q.corner_radii.top_left.0 == 0.0
                        && (q.bounds.center().x.0 - xs[col]).abs() < 0.5
                        && q.bounds.top().0 < y
                        && q.bounds.bottom().0 > y
                });
                strokes.push(lane.next().unwrap().background);
                assert!(
                    lane.next().is_none(),
                    "overlapping strokes on row {row} at {y}"
                );
            }
        }
        assert_eq!(strokes.len(), 4);
        if selection.is_none() {
            assert_eq!(strokes[0], history_graph::lane_color(theme, 6).into());
        }
        assert!(
            strokes.iter().all(|&stroke| stroke == strokes[0]),
            "{strokes:?}"
        );
    }
}

#[gpui::test]
fn diff_stream_joins_the_existing_dev_lane_above_the_git_flow_commits(
    cx: &mut gpui::TestAppContext,
) {
    let dev = "0365f3e2a026447fa22a5043a574580f3b6d21ac";
    let parent = "098ac2db097aa67dd78d56b2d34ce4a49801581e";
    let merge = "41e43e1f37d7715e4703a0a7b04f9d231d51133b";
    let flow = "3475de77a422bba535f0b8a7e293eb72c293b2ee";
    let a = "eb233f0251d42f6f6d79a1afe75710598242c082";
    let b = "4d3638eb1f081a0ebdb6957d46e0fdbc915578f7";
    let c = "cee03a456dd464f0b573c9c64f8f9a981e44b0f0";
    let commits = [
        commit("sidebar", &["sidebar-parent"]),
        commit("curves", &[parent]),
        commit("split", &["split-parent"]),
        commit(flow, &[a, dev]),
        commit(dev, &[parent]),
        commit(merge, &["7ec7ca74f", parent]),
        commit(a, &[b]),
        commit(b, &[c]),
        commit(c, &["201724394", "193214745"]),
        commit(parent, &["32d9e2860", "5b16a7515"]),
        commit("7ec7ca74f", &[]),
        commit("sidebar-parent", &[]),
        commit("split-parent", &[]),
        commit("201724394", &[]),
        commit("193214745", &[]),
    ];
    let (rows, routes) = history_graph::compute_graph_lanes_styled(
        &commits,
        [dev, flow, merge],
        Some(dev),
        &[],
        &Default::default(),
    );
    let target = rows[5].shared_parent_edges().next().unwrap();
    assert_eq!(target.to_col, rows[4].node_col);
    assert_eq!(target.to_col, rows[9].node_col);
    assert_eq!(rows[5].node_col, 5);
    let theme = AppTheme::gitcomet_dark();
    let (view, cx) = cx.add_window_view(|_, _| GraphPaintView(Rc::new(|_, _| {})));
    for width in [px(168.0), px(260.0)] {
        let (_, _, bends) =
            paint_row_with(&view, cx, theme, &rows[5], (5, routes.row(5), None), |_| {
                width
            });
        assert_eq!(bends, 1, "the merge hooks into dev at {width:?}");
        let (quads, xs, _) =
            paint_row_with(&view, cx, theme, &rows[6], (6, routes.row(6), None), |_| {
                width
            });
        assert!(lane_intervals(&quads, (xs[4] + xs[5]) * 0.5).is_empty());
        assert_eq!(lane_intervals(&quads, xs[0]), [(0., 28.)]);
    }
    for row in 5..=9 {
        assert!(
            !routes
                .row(row)
                .merge_lanes(8)
                .any(|link| link.target == target.to_col)
        );
    }
}

#[gpui::test]
fn a_solid_merge_keeps_a_separate_line_beside_a_dashed_lane(cx: &mut gpui::TestAppContext) {
    let commits = [
        commit("dev", &["base"]),
        commit("merge", &["feature", "base"]),
        commit("feature", &["base"]),
        commit("base", &[]),
    ];
    let (rows, routes) = history_graph::compute_graph_lanes_styled(
        &commits,
        [],
        Some("dev"),
        &[true],
        &Default::default(),
    );
    let theme = AppTheme::gitcomet_dark();
    let (view, cx) = cx.add_window_view(|_, _| GraphPaintView(Rc::new(|_, _| {})));
    let (quads, xs, _) =
        paint_row_with(&view, cx, theme, &rows[2], (2, routes.row(2), None), |_| {
            px(200.0)
        });
    let middle = (xs[0] + xs[1]) * 0.5;
    assert_eq!(lane_intervals(&quads, middle), [(0., 28.)]);
    let dev = history_graph::lane_color(theme, rows[3].node_color_ix);
    assert!(
        quads
            .iter()
            .filter(|quad| (quad.bounds.center().x.0 - middle).abs() < 0.5)
            .all(|quad| quad.background == dev.into())
    );
    for (row, expect) in [(1, 1), (3, 2)] {
        let (_, _, paths) = paint_row_with(
            &view,
            cx,
            theme,
            &rows[row],
            (row, routes.row(row), None),
            |_| px(200.0),
        );
        assert_eq!(paths, expect);
    }
    for (width, paths, runs) in [(45.0, 0, 0), (52.0, 1, 0), (61.0, 1, 0), (62.0, 1, 1)] {
        let (_, _, turns) =
            paint_row_with(&view, cx, theme, &rows[1], (1, routes.row(1), None), |_| {
                px(width)
            });
        assert_eq!(turns, paths, "merge at {width}px");
        let (quads, _, _) =
            paint_row_with(&view, cx, theme, &rows[2], (2, routes.row(2), None), |_| {
                px(width)
            });
        assert_eq!(
            lane_intervals(&quads, middle).len(),
            runs,
            "gap at {width}px"
        );
    }
}

#[gpui::test]
fn the_selected_curve_wins_when_several_joins_share_the_edge(cx: &mut gpui::TestAppContext) {
    let commits = [
        commit("main", &["base"]),
        commit("first", &["base"]),
        commit("near", &["base"]),
        commit("solid", &["base"]),
        commit("dashed", &["base"]),
        commit("base", &[]),
    ];
    let (rows, routes) = history_graph::compute_graph_lanes_styled(
        &commits,
        ["near", "solid", "dashed"],
        Some("main"),
        &[false, false, false, false, true],
        &crate::view::lane_colors::TipColors::for_test(&[("near", 6), ("solid", 7), ("dashed", 6)]),
    );
    let theme = AppTheme::gitcomet_dark();
    let (view, cx) = cx.add_window_view(|_, _| GraphPaintView(Rc::new(|_, _| {})));
    let base = &rows[5];
    assert_eq!(base.joins_in.len(), 4);
    assert!(!base.lanes_now[3].dotted());
    assert!(base.lanes_now[4].dotted());
    for (chosen, paths) in [(None, 2), (Some(4), 3), (Some(3), 3), (Some(2), 3)] {
        let selection = chosen.and_then(|anchor| selected_lane_at(&rows, &routes, anchor, None));
        let (_, xs, batches) = paint_row_with(
            &view,
            cx,
            theme,
            base,
            (5, routes.row(5), selection),
            |_| px(HISTORY_COL_GRAPH_PX),
        );
        assert_eq!(xs[3], xs[4]);
        assert_eq!(
            batches, paths,
            "only the unselected dashed edge batches with its neighbor, {chosen:?}"
        );
    }
}

#[gpui::test]
fn thousands_of_joins_emit_only_the_visible_curves(cx: &mut gpui::TestAppContext) {
    let count = 5261u16;
    let color = |col: u16| (col % 12) as u8;
    let row = history_graph::GraphRow {
        node_col: 0,
        node_color_ix: 0,
        node_dotted: false,
        is_merge: false,
        lanes_now: (0..count)
            .map(|col| history_graph::LanePaint::lane(color(col), true, false))
            .collect(),
        lanes_next: Default::default(),
        joins_in: (1..count)
            .map(|from_col| history_graph::GraphEdge {
                from_col,
                to_col: 0,
                color_ix: color(from_col),
            })
            .collect(),
        edges_out: Default::default(),
        from_node_cols: Default::default(),
    };
    let theme = AppTheme::gitcomet_dark();
    let (view, cx) = cx.add_window_view(|_, _| GraphPaintView(Rc::new(|_, _| {})));
    for (width, visible) in [(34.0, 0), (104.0, 3), (398.0, 13)] {
        let (_, _, paths) = paint_row(&view, cx, theme, &row, |_| px(width));
        assert_eq!(paths, visible, "graph width {width}px");
    }
}

fn paint_row(
    view: &gpui::Entity<GraphPaintView>,
    cx: &mut gpui::VisualTestContext,
    theme: AppTheme,
    row: &history_graph::GraphRow,
    width: impl FnOnce(GraphGrid) -> Pixels,
) -> (Vec<gpui::Quad>, Vec<f32>, u64) {
    paint_row_with(view, cx, theme, row, (0, Default::default(), None), width)
}

fn paint_row_with(
    view: &gpui::Entity<GraphPaintView>,
    cx: &mut gpui::VisualTestContext,
    theme: AppTheme,
    row: &history_graph::GraphRow,
    selection: (usize, history_graph::RowLayout, Option<SelectedLane>),
    width: impl FnOnce(GraphGrid) -> Pixels,
) -> (Vec<gpui::Quad>, Vec<f32>, u64) {
    paint_connected_row(view, cx, theme, row, selection, None, width)
}

fn paint_connected_row(
    view: &gpui::Entity<GraphPaintView>,
    cx: &mut gpui::VisualTestContext,
    theme: AppTheme,
    row: &history_graph::GraphRow,
    (row_ix, layout, selected): (usize, history_graph::RowLayout, Option<SelectedLane>),
    connection: Option<WorktreeConnector>,
    width: impl FnOnce(GraphGrid) -> Pixels,
) -> (Vec<gpui::Quad>, Vec<f32>, u64) {
    let _capture = history_perf::capture();
    let (quads, xs) = cx.update(|window, app| {
        window.set_scale_factor(1.0);
        let scale = ui_scale::UiScale::from_window(window).with_appearance(theme.metrics);
        let grid = GraphGrid::new(window, scale);
        let cell = Bounds::new(
            point(px(0.0), px(0.0)),
            size(
                width(grid),
                super::super::history::history_row_height(scale),
            ),
        );
        let columns = grid.columns(cell.size.width);
        let col_left = |col: usize| grid.snap(cell.left()) + columns.x(col);
        let xs: Vec<f32> = (0..row.lanes_now.len().max(row.lanes_next.len()))
            .map(|col| f32::from(col_left(col)))
            .collect();
        let painted_row = row.clone();
        view.update(app, |view, cx| {
            view.0 = Rc::new(move |window, app| {
                let row = &painted_row;
                paint_history_graph(
                    theme,
                    row,
                    &layout,
                    connection,
                    true,
                    false,
                    selected.as_ref(),
                    history_canvas::HistoryRowVisual::new(
                        theme,
                        row,
                        row_ix,
                        selected.as_ref(),
                        theme.colors.surface.canvas,
                    ),
                    &HistoryAuthorVm::new("Ada Lovelace".into()),
                    1.0,
                    0.0,
                    cell,
                    grid,
                    graph_node_bounds(row, false, 1.0, cell, grid, scale),
                    window,
                    app,
                );
            });
            cx.notify();
        });
        let _ = window.draw(app);
        (window.painted_quads(), xs)
    });
    (quads, xs, history_perf::count(Work::PaintPath))
}

fn vertical_color(quad: &gpui::Quad) -> gpui::Background {
    match quad.border_style {
        gpui::BorderStyle::Dashed => quad.border_color,
        gpui::BorderStyle::Solid => quad.background,
    }
}

fn lane_intervals(lanes: &[gpui::Quad], x: f32) -> Vec<(f32, f32)> {
    let mut runs = lanes
        .iter()
        .filter(|quad| quad.corner_radii.top_left.0 == 0.0)
        .filter(|quad| (quad.bounds.center().x.0 - x).abs() < 0.5)
        .flat_map(super::super::history_shapes::vertical_ink)
        .collect::<Vec<_>>();
    runs.sort_by(|a, b| a.0.total_cmp(&b.0));
    runs
}
