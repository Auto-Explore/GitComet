use super::*;
use history_graph::LanePaint;

fn xorshift(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

/// Every lane winner the generic hash-based coalescing produces, in the same
/// order, from the displayed-column scan: incoming and continuing passes of a
/// commit row and both halves of a band row, over random frontiers, widths
/// with sub-pixel edges, joins, connectors, node positions and selections.
#[test]
fn displayed_column_coalescing_matches_generic_coalescing() {
    let grid = GraphGrid::for_scale(1.0, ui_scale::UiScale::from_percent(100));
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    for case in 0..4000usize {
        let len = (xorshift(&mut state) % 48) as usize + if case % 9 == 0 { 400 } else { 0 };
        let lanes: Vec<LanePaint> = (0..len)
            .map(|_| {
                let r = xorshift(&mut state);
                if r.is_multiple_of(5) {
                    LanePaint::HOLE
                } else {
                    LanePaint::lane((r % 6) as u8, !r.is_multiple_of(3), r.is_multiple_of(4))
                }
            })
            .collect();
        let width = px((xorshift(&mut state) % 8000) as f32 / 10.0 + 4.0);
        let columns = grid.columns(width);
        let edge_x = columns.edge;
        let x_for_col = |col: usize| columns.x(col);
        let pin_col = columns.pin_col;
        for col in 0..len.max(pin_col.saturating_add(2).min(len + 2)) {
            assert_eq!(
                x_for_col(col) == edge_x,
                col >= pin_col,
                "case {case}: column {col} pin {pin_col} width {width:?}"
            );
        }
        let node_col = if len == 0 {
            0
        } else {
            (xorshift(&mut state) % len as u64) as usize
        };
        let node_x = x_for_col(node_col);
        let joins_out: Vec<usize> = (0..xorshift(&mut state) % 3)
            .map(|_| (xorshift(&mut state) % len.max(1) as u64) as usize)
            .collect();
        let joins_out_of = |col: usize| joins_out.contains(&col);
        let connect = xorshift(&mut state)
            .is_multiple_of(2)
            .then(|| (xorshift(&mut state) % len.max(1) as u64) as usize);
        let selection = xorshift(&mut state)
            .is_multiple_of(2)
            .then(|| (xorshift(&mut state) % (len as u64 + 1)) as usize);
        let paints_last =
            |col: usize| edge_paint_last(same_x(x_for_col(col), edge_x), || selection == Some(col));

        let include = |col: usize, lane: LanePaint| {
            lane.is_active() && (lane.incoming() || connect == Some(col)) && !joins_out_of(col)
        };
        let expected = coalesced(
            lanes
                .iter()
                .copied()
                .enumerate()
                .filter(|&(col, lane)| include(col, lane)),
            |(col, _)| x_key(x_for_col(col)),
            |(col, _)| paints_last(col),
        );
        let actual = coalesced_lanes(&lanes, pin_col, selection, include, None);
        assert_eq!(
            actual.as_slice(),
            expected.as_slice(),
            "incoming case {case}"
        );

        let row = history_graph::GraphRow {
            lanes_now: lanes.iter().copied().collect(),
            lanes_next: lanes.iter().copied().collect(),
            joins_in: Default::default(),
            edges_out: Default::default(),
            node_col: node_col as u16,
            node_color_ix: 0,
            node_dotted: false,
            is_merge: false,
            from_node_cols: history_graph::from_node_cols_of(&lanes),
        };
        // Lanes that joined the node and carry on leave it through an elbow
        // drawn with the merge edges, wherever they sit.
        let leaves_node = |col: usize, lane: LanePaint| !lane.starts_at_node() && joins_out_of(col);
        let expected = coalesced(
            lanes
                .iter()
                .copied()
                .enumerate()
                .filter(|&(col, lane)| lane.is_active() && !leaves_node(col, lane)),
            |(col, lane)| {
                (
                    x_key(x_for_col(col)),
                    lane.starts_at_node() && !same_x(node_x, x_for_col(col)),
                )
            },
            |(col, _)| paints_last(col),
        );
        let actual = continuing_winners(
            &row,
            pin_col,
            same_x(node_x, edge_x),
            true,
            selection,
            leaves_node,
        );
        assert_eq!(
            actual.as_slice(),
            expected.as_slice(),
            "continuing case {case}"
        );

        let segments = band_lane_segments(&lanes, node_col, connect);
        for top in [true, false] {
            let expected: Vec<(usize, u8)> = coalesced(
                segments.iter().copied().filter(|segment| {
                    if top {
                        segment.has_top
                    } else {
                        segment.has_bottom
                    }
                }),
                |segment| x_key(x_for_col(segment.col)),
                |segment| paints_last(segment.col),
            )
            .into_iter()
            .map(|segment| (segment.col, segment.color_ix))
            .collect();
            let actual: Vec<(usize, u8)> = coalesced_lanes(
                &lanes,
                pin_col,
                selection,
                |col, lane| {
                    lane.is_active()
                        && (lane.incoming() || connect == Some(col) || (!top && col == node_col))
                },
                None,
            )
            .into_iter()
            .map(|(col, lane)| (col, lane.color_ix))
            .collect();
            assert_eq!(actual, expected, "band top={top} case {case}");
        }
    }
}

/// The scan stops at the displayed columns plus the edge winner: a wide
/// frontier no longer costs every lane, in either pass, selected or not.
#[test]
fn displayed_column_coalescing_visits_only_displayed_columns_and_the_edge_winner() {
    let grid = GraphGrid::for_scale(1.0, ui_scale::UiScale::from_percent(100));
    let pin_col = grid.columns(px(HISTORY_COL_GRAPH_PX)).pin_col;
    assert!(
        pin_col < 8,
        "default width shows a handful of columns: {pin_col}"
    );
    let lanes: Vec<LanePaint> = (0..5261)
        .map(|col| LanePaint::lane((col % 64) as u8, true, false))
        .collect();
    for selection in [None, Some(0), Some(pin_col), Some(2713), Some(5260)] {
        let visited = std::cell::Cell::new(0usize);
        let winners = coalesced_lanes(
            &lanes,
            pin_col,
            selection,
            |_, lane| {
                visited.set(visited.get() + 1);
                lane.is_active() && lane.incoming()
            },
            None,
        );
        assert_eq!(winners.len(), pin_col + 1, "{selection:?}");
        let expected = selection.filter(|&col| col >= pin_col).unwrap_or(5260);
        assert_eq!(winners.last().map(|(col, _)| *col), Some(expected));
        assert!(
            visited.get() <= pin_col + 1,
            "{selection:?}: visited {} lanes",
            visited.get()
        );
        let row = history_graph::GraphRow {
            lanes_now: lanes.iter().copied().collect(),
            lanes_next: lanes.iter().copied().collect(),
            joins_in: Default::default(),
            edges_out: Default::default(),
            node_col: 0,
            node_color_ix: 0,
            node_dotted: false,
            is_merge: false,
            from_node_cols: Default::default(),
        };
        let continuing = continuing_winners(&row, pin_col, false, true, selection, |_, _| false);
        assert_eq!(continuing.len(), pin_col + 1, "{selection:?}");
    }
}
