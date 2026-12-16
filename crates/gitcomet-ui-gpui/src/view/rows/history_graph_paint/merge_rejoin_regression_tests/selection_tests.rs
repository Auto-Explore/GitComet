use super::*;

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

fn login_history() -> [Commit; 5] {
    [
        commit(LOGIN, &[RECOVERY, WAIT]),
        commit(WAIT, &[BROWSER]),
        commit(RECOVERY, &[BROWSER, DIAGNOSTICS]),
        commit(DIAGNOSTICS, &[BROWSER]),
        commit(BROWSER, &[]),
    ]
}

fn discovery_history() -> [Commit; 7] {
    [
        commit(EXECUTOR, &[DISCOVERY, QUOTES]),
        commit(QUOTES, &[DISCOVERY]),
        commit(DISCOVERY, &[QUEUE, MIGRATIONS]),
        commit(MIGRATIONS, &[BASE]),
        commit(QUEUE, &[BASE, "525de3be7e272e908e744be4037e22fee642e3be"]),
        commit("525de3be7e272e908e744be4037e22fee642e3be", &[]),
        commit(BASE, &[]),
    ]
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

#[gpui::test]
fn the_selected_login_parent_lights_the_connection_from_its_merge(cx: &mut gpui::TestAppContext) {
    let (rows, routes) = history_graph::compute_graph_lanes_styled(
        &login_history(),
        [WAIT, DIAGNOSTICS],
        Some(LOGIN),
        &[],
        &rustc_hash::FxHashMap::from_iter([(WAIT, 6), (DIAGNOSTICS, 7)]),
    );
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
    let color = history_graph::lane_color(theme, 6);
    assert_full_lane(&quads, xs[col], color);
    let from_merge = routes
        .row(0)
        .outgoing(col, rows[0].lanes_next[col].color_ix);
    assert_eq!(
        lane_segment_color(theme, from_merge, selected.as_ref()),
        color
    );
}

#[test]
fn selecting_a_shared_parent_keeps_its_incoming_route_at_the_pinned_edge() {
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
        &rustc_hash::FxHashMap::from_iter([("last", 6)]),
    );
    let selected = selected_lane_at(&rows, &routes, 4, None).unwrap();
    for (ix, row) in rows.iter().enumerate().skip(5) {
        assert!(
            selected.covers(ix, row.node_col.into(), row.node_color_ix),
            "parent {ix}"
        );
    }
    let selected = selected_lane_at(&rows, &routes, 6, None).unwrap();
    let carried = usize::from(rows[2].node_col);
    let layout = routes.row(5);
    let lanes = &rows[5].lanes_now;
    assert!(usize::from(rows[6].node_col) < carried);
    assert!(selected.contains_point(layout.incoming(carried, lanes[carried].color_ix)));
    assert_eq!(
        selected.column_in(&layout, carried, lanes, |col, color| layout
            .incoming(col, color)),
        Some(carried)
    );
}

#[test]
fn a_merge_lights_its_own_lane_and_each_direct_parent_without_following_nested_merges() {
    let (rows, routes) = history_graph::compute_graph_lanes_styled(
        &login_history(),
        [WAIT, DIAGNOSTICS],
        Some(LOGIN),
        &[],
        &rustc_hash::FxHashMap::from_iter([(WAIT, 6), (DIAGNOSTICS, 7)]),
    );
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
                    lane_segment_color(theme, point, selection.as_ref()),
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
    let (rows, routes) = history_graph::compute_graph_lanes_styled(
        &discovery_history(),
        [QUOTES, DISCOVERY, MIGRATIONS],
        Some(EXECUTOR),
        &[],
        &rustc_hash::FxHashMap::from_iter([(QUOTES, 6), (MIGRATIONS, 7)]),
    );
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
            assert_eq!(lane_segment_color(theme, point, selection.as_ref()), color);
        }
    }
}
