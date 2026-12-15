use super::*;

/// Design geometry the tangent has to sit inside: the column pitch and a 14px
/// half-row.
const COL_GAP: f32 = HISTORY_GRAPH_COL_GAP_PX;
const HALF_ROW: f32 = 14.0;
/// Half a 16px node icon.
const ICON_HALF: Pixels = px(8.0);

fn columns(width: Pixels) -> LaneColumns {
    GraphGrid::for_scale(1.0, ui_scale::UiScale::from_percent(100)).columns(width)
}

fn edge_x(width: Pixels) -> Pixels {
    columns(width).edge
}

/// Design-scale x of column `col` in a graph cell `width` wide.
fn col_x(col: usize, width: Pixels) -> Pixels {
    columns(width).x(col)
}

#[test]
fn resizing_keeps_full_lane_spacing_and_overflow_tracks_the_right_edge() {
    let mut previous = columns(px(34.0));
    for width in 34..=398 {
        let width = px(width as f32);
        let lanes = columns(width);
        assert!(lanes.edge <= width - px(18.0));
        for col in 0..=14 {
            let natural = px(16.0 + 28.0 * col as f32);
            assert!(lanes.x(col) >= previous.x(col), "column {col} at {width:?}");
            if natural <= width - px(18.0) {
                assert_eq!(lanes.x(col), natural, "column {col} at {width:?}");
            }
            assert_eq!(
                lanes.x(col),
                natural.min(lanes.edge),
                "column {col} at {width:?}"
            );
        }
        assert_eq!(lanes.x(5260), lanes.edge);
        previous = lanes;
    }
}

#[test]
fn partial_lanes_share_the_edge_until_there_is_room_for_a_node() {
    for (width, pin, gaps, sticky) in [
        (90, 2, 2, 72),
        (91, 2, 2, 72),
        (102, 2, 2, 72),
        (104, 3, 2, 86),
        (117, 3, 2, 99),
        (118, 3, 3, 100),
    ] {
        let lanes = columns(px(width as f32));
        assert_eq!(lanes.x(pin), px(sticky as f32));
        assert_eq!(lanes.x(pin + 1), lanes.x(pin));
        assert_eq!(lanes.x(pin - 1), px(16.0 + 28.0 * (pin - 1) as f32));
        assert_eq!(lanes.merge_gaps, gaps);
    }
}

#[test]
fn edge_and_merge_lines_clear_full_author_discs_at_every_density() {
    use crate::appearance::{Appearance, UiDensity};
    for density in UiDensity::ALL {
        for &percent in ui_scale::UI_SCALE_PRESETS {
            for ui_font_size_px in [10, 14, 18, 24] {
                let scale = ui_scale::UiScale::from_percent(percent).with_appearance(Appearance {
                    density,
                    ui_font_size_px,
                    ..Appearance::default()
                });
                for device in [1.0, 1.25, 1.5, 1.75, 2.0] {
                    let grid = GraphGrid::for_scale(device, scale);
                    let diameter =
                        grid.even(super::super::history_node::author_diameter(scale, 1.0));
                    let clearance = (diameter + grid.stroke_width) * 0.5;
                    let full = grid.columns(scale.px(HISTORY_COL_GRAPH_MAX_PX));
                    for gap in 0..full.merge_gaps {
                        let x = grid.gap_x(gap);
                        assert!(x - full.x(gap) > clearance, "{grid:?} at {scale:?}");
                        assert!(full.x(gap + 1) - x > clearance, "{grid:?} at {scale:?}");
                    }
                    for width in 34..=120 {
                        let lanes = grid.columns(scale.px(width as f32));
                        if lanes.pin_col > 0 {
                            let gap = lanes.edge - lanes.x(lanes.pin_col - 1);
                            assert!(gap > clearance, "{grid:?} at {scale:?}, width {width}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn narrow_grids_keep_nodes_clear_of_the_next_lane_and_bound_the_overflow() {
    let scale = ui_scale::UiScale::from_percent(100);
    for device in [1.0, 1.25, 1.5, 2.0] {
        let grid = GraphGrid::for_scale(device, scale);
        let diameter = grid
            .even(super::super::history_node::author_diameter(scale, 1.0))
            .max(grid.icon_diameter(scale));
        for width in HISTORY_COL_GRAPH_MIN_PX as usize..=HISTORY_COL_GRAPH_MAX_PX as usize {
            let width = px(width as f32);
            let lanes = grid.columns(width);
            assert!(
                lanes.pin_col < HISTORY_GRAPH_FULL_WIDTH_LANES,
                "{grid:?} at {width:?}"
            );
            assert_eq!(lanes.x(5260), lanes.edge);
            for col in 0..lanes.pin_col {
                assert_eq!(lanes.x(col), grid.margin_x + grid.col_gap * col as f32);
                let gap = lanes.x(col + 1) - lanes.x(col);
                assert!(
                    gap > (diameter + grid.stroke_width) * 0.5,
                    "{grid:?} at {width:?}"
                );
            }
            for gap in 0..lanes.merge_gaps {
                assert!(grid.gap_x(gap) + diameter * 0.5 < lanes.edge);
            }
        }
    }
}

#[test]
fn rounding_at_small_ui_scales_never_squeezes_an_extra_lane_onto_the_edge() {
    for percent in [80, 90, 110, 125, 150, 200] {
        let scale = ui_scale::UiScale::from_percent(percent);
        let width = scale.px(HISTORY_COL_GRAPH_MAX_PX);
        for device in [1.0, 1.25, 1.5, 2.0] {
            let lanes = GraphGrid::for_scale(device, scale).columns(width);
            assert_eq!(lanes.x(13), lanes.x(14), "{lanes:?}");
        }
    }
}

/// The widest column must still fit the 14 lanes it held at the old 16px pitch.
#[test]
fn the_widest_graph_column_separates_fourteen_lanes() {
    let width = px(crate::view::HISTORY_COL_GRAPH_MAX_PX);
    // Lanes past the edge pin to it, so only these keep the full pitch.
    let full_pitch = (0..64)
        .take_while(|&col| {
            px(HISTORY_GRAPH_MARGIN_X_PX + HISTORY_GRAPH_COL_GAP_PX * col as f32) <= edge_x(width)
        })
        .count();
    assert_eq!(full_pitch, 14);
}

/// In a column narrower than the graph, the node's natural column is outside
/// a cell that clips rather than overflows, so it would not be drawn at all.
/// It has to come back inside.
#[test]
fn a_pushed_out_node_stays_inside_a_column_too_narrow_for_it() {
    let clamped_width = px(crate::view::HISTORY_COL_GRAPH_MAX_PX);

    // 20 lanes want an x past the widest column the clamp allows.
    let offset = col_x(20, clamped_width);
    assert!(
        offset < clamped_width,
        "the node must stay inside the clipped cell, got {offset:?}"
    );
    assert_eq!(offset, clamped_width - px(HISTORY_GRAPH_MARGIN_RIGHT_PX));

    // A column dragged narrower than one margin still yields a drawable
    // offset rather than a negative one.
    let offset = col_x(3, px(4.0));
    assert!(offset >= px(0.0), "got {offset:?}");
}

/// Clamping both ends keeps the connector from leaving the cell and losing
/// the link between the band and the commit below.
#[test]
fn a_narrow_column_clamps_the_connector_as_well_as_the_node() {
    // Wide enough for both: the node sits right of its exit lane, so the
    // connector runs leftwards into it.
    let wide = px(400.0);
    let node_x = col_x(6, wide);
    let exit_x = col_x(2, wide);
    assert!(
        exit_x < node_x,
        "the connector should still run left, got {exit_x:?} vs {node_x:?}"
    );

    // Narrower than one margin: both ends land on the same drawable x, which
    // `HalfRow` renders as a straight drop rather than a bend
    // aimed off-screen.
    let narrow = px(4.0);
    let node_x = col_x(6, narrow);
    let exit_x = col_x(2, narrow);
    assert_eq!(exit_x, node_x);
    assert!(same_x(exit_x, node_x), "must not turn at all");
}

/// Columns that fit keep their place; every one past the edge shares the
/// edge x, far enough in that a 16px icon there keeps 8px clear of the
/// message border.
#[test]
fn columns_past_the_edge_share_one_x_inside_the_cell() {
    let margin = px(HISTORY_GRAPH_MARGIN_X_PX);
    let gap = px(HISTORY_GRAPH_COL_GAP_PX);
    let width = px(crate::view::HISTORY_COL_GRAPH_PX);
    let edge = edge_x(width);

    let xs: Vec<_> = (0..20).map(|col| col_x(col, width)).collect();
    for (col, &x) in xs.iter().enumerate() {
        let natural = margin + gap * (col as f32);
        if natural <= edge {
            assert_eq!(x, natural, "column {col} fits and must not move");
        } else {
            assert_eq!(x, edge, "column {col} must pin to the edge");
        }
        assert!(
            x + ICON_HALF + px(8.0) <= width,
            "a 16px icon on column {col} crowds the message border"
        );
    }
    assert!(xs.windows(2).all(|pair| pair[0] <= pair[1]));
    assert!(xs.iter().filter(|&&x| x == edge).count() > 10);
}

/// At its minimum the column shows exactly one lane: every column lands on
/// column 0's x, with a 16px icon clear of both sides.
#[test]
fn the_minimum_graph_column_draws_one_lane() {
    let margin = px(HISTORY_GRAPH_MARGIN_X_PX);
    let width = px(crate::view::HISTORY_COL_GRAPH_MIN_PX);
    for col in 0..20 {
        assert_eq!(col_x(col, width), margin, "column {col}");
    }
    assert!(
        margin - ICON_HALF >= px(2.0),
        "a 16px icon touches the left edge"
    );
    assert!(
        margin + ICON_HALF + px(8.0) <= width,
        "a 16px icon crowds the message border"
    );
}

/// On the edge line the selected lane is painted last; lanes elsewhere keep
/// column order.
#[test]
fn the_edge_line_paints_the_selected_lane_last() {
    // (col, on_edge, selected), in the column order painted.
    let mut lanes = [
        (1, false, true),
        (2, false, false),
        (4, true, true),
        (5, true, false),
        (6, true, false),
    ];
    lanes.sort_by_key(|&(_, on_edge, selected)| edge_paint_last(on_edge, || selected));
    let order: Vec<_> = lanes.iter().map(|&(col, ..)| col).collect();
    assert_eq!(order, [1, 2, 5, 6, 4]);
}

/// Beside a node on the edge line the line takes the node's colour: in a
/// one-lane column that is every row, so the line matches each row's dot.
/// A node that still has a column of its own never recolours the edge.
#[test]
fn a_node_on_the_edge_line_colours_the_line_beside_it() {
    let takes = |node: usize, segment: usize, width: Pixels| {
        edge_takes_node_colour(col_x(node, width), col_x(segment, width), edge_x(width))
    };

    let one_lane = px(crate::view::HISTORY_COL_GRAPH_MIN_PX);
    for node in 0..20 {
        for segment in 0..20 {
            assert!(
                takes(node, segment, one_lane),
                "node {node}, segment {segment}"
            );
        }
    }

    // Four lanes' room: column 6 is pinned, column 1 is not.
    let wide = px(80.0);
    assert!(takes(6, 8, wide), "a pinned node colours the edge line");
    assert!(!takes(6, 1, wide), "but not a lane that has its own column");
    assert!(
        !takes(1, 8, wide),
        "an on-screen node leaves the edge line alone"
    );
}

/// gpui snaps the quads that draw straight runs but not the paths that draw
/// curves, so an off-grid lane drew 4px solid in one row and 3.2px
/// antialiased in the next. Every lane edge has to land on a device pixel.
#[test]
fn lanes_sit_on_the_device_pixel_grid() {
    let whole = |value: f32| (value - value.round()).abs() < 1e-3;
    for scale_factor in [1.0, 1.25, 1.5, 1.75, 2.0, 3.0] {
        let device = |value: Pixels| f32::from(value) * scale_factor;
        let from_device = |value: f32| px(value / scale_factor);
        for &percent in ui_scale::UI_SCALE_PRESETS {
            let grid = GraphGrid::for_scale(scale_factor, ui_scale::UiScale::from_percent(percent));
            let label = format!("scale {scale_factor}, zoom {percent}%");

            let stroke = device(grid.stroke_width);
            let raw = LANE_STROKE_PX * percent as f32 / 100.0 * scale_factor;
            assert!(
                whole(stroke) && stroke >= 2.0 && (stroke.round() as u32).is_multiple_of(2),
                "{label}: stroke {stroke} is not an even device width"
            );
            assert!(
                (stroke - raw).abs() <= 1.0,
                "{label}: stroke {stroke} for {raw}"
            );

            // Graph cells are laid out on whole device pixels.
            for width in [41.0, 160.0, 333.0] {
                let lanes = grid.columns(from_device(width * scale_factor));
                for col in 0..24 {
                    let x = device(lanes.x(col));
                    assert!(
                        whole(x - stroke / 2.0) && whole(x + stroke / 2.0),
                        "{label}: column {col} at {x} with stroke {stroke}"
                    );
                }
            }

            for height in [37.0, 56.0, 75.0] {
                let bounds = Bounds::new(
                    point(px(0.0), from_device(height * 3.0 + 7.0)),
                    size(px(100.0), from_device(height)),
                );
                let (top, center, bottom) = grid.row_ys(bounds);
                for y in [top, center, bottom] {
                    assert!(whole(device(y)), "{label}: row y {} off grid", device(y));
                }
            }
        }
    }
    // Today's straight-lane weight: what a quad snapped to 1.6px drew.
    for (scale_factor, expected) in [(1.0, 2.0), (1.5, 2.0), (2.0, 4.0), (3.0, 4.0)] {
        let grid = GraphGrid::for_scale(scale_factor, ui_scale::UiScale::from_percent(100));
        assert_eq!(f32::from(grid.stroke_width) * scale_factor, expected);
    }
}

#[test]
fn tangent_length_fits_a_one_column_jog_at_normal_scale() {
    let r = tangent_length(px(HISTORY_GRAPH_TANGENT_PX), px(COL_GAP), px(HALF_ROW));
    // Neither clamp binds, so the corner keeps its designed radius and
    // fits between the lane boundary and the node.
    assert_eq!(r, px(HISTORY_GRAPH_TANGENT_PX));
    assert!(r < px(COL_GAP));
    assert!(r < px(HALF_ROW));
}

#[test]
fn tangent_length_clamps_to_a_short_horizontal_run() {
    let r = tangent_length(px(HISTORY_GRAPH_TANGENT_PX), px(2.0), px(HALF_ROW));
    assert_eq!(r, px(2.0));
}

#[test]
fn tangent_length_clamps_to_a_short_vertical_run() {
    let r = tangent_length(px(HISTORY_GRAPH_TANGENT_PX), px(COL_GAP), px(3.0));
    assert_eq!(r, px(3.0));
}

#[test]
fn tangent_length_is_direction_agnostic_and_never_negative() {
    let right = tangent_length(px(HISTORY_GRAPH_TANGENT_PX), px(COL_GAP), px(HALF_ROW));
    let left = tangent_length(px(HISTORY_GRAPH_TANGENT_PX), px(-COL_GAP), px(HALF_ROW));
    assert_eq!(right, left);

    // A degenerate row would otherwise produce a corner bulging the wrong way.
    assert_eq!(
        tangent_length(px(HISTORY_GRAPH_TANGENT_PX), px(COL_GAP), px(-1.0)),
        px(0.0)
    );
}
