//! Geometry of shaped lines that GPUI leaves to its callers.

use gpui::{Bounds, Pixels, TextAlign, WrappedLineLayout, point, px};
use std::ops::Range;

/// The rectangles behind the glyphs of `range`, relative to the line's origin,
/// for a line painted with `align` in a box `width` wide.
///
/// Each stretch of adjacent selected glyphs gets one, so a row that mixes
/// writing directions can hold several. A cluster counts as selected when it
/// starts inside `range`, which is where GPUI places the caret too.
pub fn selection_bounds(
    line: &WrappedLineLayout,
    range: Range<usize>,
    line_height: Pixels,
    align: TextAlign,
    width: Pixels,
) -> Vec<Bounds<Pixels>> {
    let mut bounds = Vec::new();
    let mut top = px(0.0);
    for row in line.rows() {
        let row_left = match align {
            TextAlign::Left => px(0.0),
            TextAlign::Center => (width - row.width()) / 2.0,
            TextAlign::Right => width - row.width(),
        };
        let row_start = row.start_x();
        let mut selected_from = None;
        let mut close = |from: &mut Option<Pixels>, to: Pixels| {
            if let Some(left) = from.take()
                && left < to
            {
                bounds.push(Bounds::from_corners(
                    point(left, top),
                    point(to, top + line_height),
                ));
            }
        };
        for glyph in row.runs().flat_map(|(_, glyphs)| glyphs) {
            let x = row_left + glyph.position.x - row_start;
            if range.contains(&glyph.index) {
                selected_from.get_or_insert(x);
            } else {
                close(&mut selected_from, x);
            }
        }
        close(&mut selected_from, row_left + row.width());
        top += line_height;
    }
    bounds
}
