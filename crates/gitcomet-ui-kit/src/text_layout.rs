//! Geometry of shaped lines that GPUI leaves to its callers.

use gpui::{Bounds, FontId, Pixels, TextAlign, TextSystem, WrappedLineLayout, point, px};
use std::ops::Range;

/// How tall the capitals of `font` are at `size`.
///
/// On Linux GPUI answers zero for a font that does not state it, as DejaVu
/// Sans does not, so a capital of that font is measured.
pub fn cap_height(text: &TextSystem, font: FontId, size: Pixels) -> Pixels {
    let stated = text.cap_height(font, size);
    if stated > px(0.0) {
        return stated;
    }
    text.typographic_bounds(font, size, 'H')
        .map_or(size * 0.7, |capital| capital.size.height)
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::PlatformTextSystem as _;
    use gpui_renderer_wgpu::CosmicTextSystem;
    use std::{borrow::Cow, sync::Arc};

    /// A text system whose one font states `units` as its capital height.
    fn text_system(units: i16) -> TextSystem {
        let mut font = gitcomet_fonts::IBM_PLEX_SANS_REGULAR_BYTES.to_vec();
        let table = font[12..]
            .as_chunks::<16>()
            .0
            .iter()
            .find(|record| record.starts_with(b"OS/2"))
            .map(|record| u32::from_be_bytes([record[8], record[9], record[10], record[11]]))
            .unwrap() as usize;
        font[table + 88..table + 90].copy_from_slice(&units.to_be_bytes());
        let system = CosmicTextSystem::new_without_system_fonts("IBM Plex Sans");
        system.add_fonts(vec![Cow::Owned(font)]).unwrap();
        TextSystem::new(Arc::new(system))
    }

    fn height(text: &TextSystem) -> f32 {
        let font = text.resolve_font(&gpui::font("IBM Plex Sans"));
        cap_height(text, font, px(1000.0)).into()
    }

    #[test]
    fn capitals_are_measured_where_the_font_states_no_height() {
        assert_eq!(height(&text_system(600)), 600.0, "what the font states");

        let measured = height(&text_system(0));
        assert!((measured - 698.0).abs() < 2.0, "{measured}");
    }
}
