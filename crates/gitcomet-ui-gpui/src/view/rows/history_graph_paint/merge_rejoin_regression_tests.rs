use super::*;
use gitcomet_core::domain::{Commit, CommitId};
use gitcomet_core::history_perf::{self, Work};
use std::rc::Rc;

fn commit(id: &str, parent_ids: &[&str]) -> Commit {
    Commit {
        id: CommitId(id.into()),
        parent_ids: parent_ids.iter().map(|p| CommitId((*p).into())).collect(),
        summary: "".into(),
        author: "".into(),
        time: std::time::SystemTime::UNIX_EPOCH,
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

/// A merge hands the lane that reached it from beside the node on to one of
/// its parents, so that lane joins the node and then carries on down its own
/// column. Its top half is an curve into the node, so nothing is on its
/// column at the centre line; the straight run the continuation pass used to
/// draw from there started out of thin air, a flat-topped stub beside the
/// join's curve (#713). The lane has to leave the node through an curve too.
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
        let on_col = |col: usize| straight_runs_at(&lanes, xs[col]);
        for &col in shape.handed_on {
            assert_eq!(
                on_col(col),
                0,
                "{name}: column {col} must not run straight down from the centre: {lanes:?}"
            );
        }
        for &col in [0].iter().chain(shape.passing) {
            assert_eq!(
                on_col(col),
                2,
                "{name}: column {col} runs the full height: {lanes:?}"
            );
        }
        assert_eq!(
            curves,
            shape.handed_on.len() as u64 * 2,
            "{name}: each secondary parent has one incoming join and one outgoing curve"
        );
    }
}

/// Too narrow to show every column, the graph draws the handed-on lane and a
/// lane running straight past the merge on one edge line. The handed-on lane
/// still leaves the node through an curve, one stroke with the merge edge to
/// the same x, and leaving it out of the continuations must not take the edge
/// line away from the lane that runs straight.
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
        straight_runs_at(&lanes, xs[0]),
        2,
        "the node's lane runs the full height: {lanes:?}"
    );
    assert_eq!(
        straight_runs_at(&lanes, xs[1]),
        2,
        "the lane running past the merge keeps the edge line below the centre: {lanes:?}"
    );
    assert_eq!(
        curves, 2,
        "one curve in from the edge line, one out to it for the merge edge and the handed-on lane"
    );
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
    let vertical = |quad: &&gpui::Quad| (quad.bounds.center().x.0 - xs[1]).abs() < 0.5;
    let layers: Vec<_> = quads
        .iter()
        .filter(vertical)
        .map(|quad| quad.corner_radii.top_left.0 > 0.0)
        .collect();
    assert_eq!(layers, [false, false, true, true]);
    let mut gaps: Vec<_> = quads
        .iter()
        .filter(vertical)
        .filter(|quad| quad.corner_radii.top_left.0 > 0.0)
        .map(|quad| quad.bounds.center().y.0)
        .collect();
    gaps.sort_by(f32::total_cmp);
    assert_eq!(gaps.len(), 2);
    assert!(gaps[1] - gaps[0] >= 3.0, "crossings at {gaps:?}");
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
        &rustc_hash::FxHashMap::from_iter([("merge", 4), ("feature", 6)]),
    );
    let theme = AppTheme::gitcomet_dark();
    let (view, cx) = cx.add_window_view(|_, _| GraphPaintView(Rc::new(|_, _| {})));
    let col = usize::from(rows[1].node_col);
    assert_eq!(col, 1);
    let selected = selected_lane_at(&rows, 3, 6).unwrap();
    for selection in [None, Some(selected)] {
        let mut strokes = Vec::new();
        for row in 1..=3 {
            let (quads, xs, _) = paint_row_with(
                &view,
                cx,
                theme,
                &rows[row],
                (row, routes.row(row, 3), selection),
                |grid| {
                    if selection.is_none() {
                        grid.margin_x + grid.col_gap + grid.margin_right
                    } else {
                        px(200.0)
                    }
                },
            );
            let mut lane: Vec<_> = quads
                .iter()
                .filter(|q| {
                    q.corner_radii.top_left.0 == 0.0
                        && (q.bounds.center().x.0 - xs[col]).abs() < 0.5
                })
                .collect();
            lane.sort_by_key(|q| q.bounds.center().y.0 as i32);
            if row == 3 {
                lane.truncate(1);
            }
            strokes.extend(lane.into_iter().map(|q| q.background));
        }
        assert_eq!(strokes.len(), 4);
        if selection.is_none() {
            assert_eq!(strokes[0], lane_wash_color(theme, 6, 1, None).into());
        }
        assert!(
            strokes.iter().all(|&stroke| stroke == strokes[0]),
            "{strokes:?}"
        );
    }
}

#[gpui::test]
fn a_shared_parent_gets_a_separate_line_all_the_way_to_its_node(cx: &mut gpui::TestAppContext) {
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
        &[],
        &Default::default(),
    );
    let theme = AppTheme::gitcomet_dark();
    let (view, cx) = cx.add_window_view(|_, _| GraphPaintView(Rc::new(|_, _| {})));
    let (quads, xs, _) = paint_row_with(
        &view,
        cx,
        theme,
        &rows[2],
        (2, routes.row(2, 2), None),
        |_| px(200.0),
    );
    let middle = (xs[0] + xs[1]) * 0.5;
    assert_eq!(straight_runs_at(&quads, middle), 2);
    let dev = lane_wash_color(theme, rows[3].node_color_ix, 2, None);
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
            (row, routes.row(row, 2), None),
            |_| px(200.0),
        );
        assert_eq!(paths, expect);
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
    (row_ix, layout, selected): (usize, history_graph::RowLayout, Option<SelectedLane>),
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
        let col_left =
            |col: usize| grid.snap(cell.left()) + grid.col_x(col, grid.edge_x(cell.size.width));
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
                    row_ix,
                    &layout,
                    None,
                    true,
                    false,
                    selected,
                    history_canvas::HistoryRowVisual::new(
                        theme,
                        row,
                        row_ix,
                        selected,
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

fn straight_runs_at(lanes: &[gpui::Quad], x: f32) -> usize {
    lanes
        .iter()
        .filter(|quad| quad.corner_radii.top_left.0 == 0.0)
        .filter(|quad| (quad.bounds.center().x.0 - x).abs() < 0.5)
        .count()
}
