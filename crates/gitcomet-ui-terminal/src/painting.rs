use super::*;
use gitcomet_ui_kit::theme::{AppTheme, with_alpha};
use gpui::{
    App, Bounds, Pixels, Point, ShapedLine, SharedString, TextRun, Window, point, px, size,
};
use rustc_hash::FxHasher;
use std::hash::Hash;
use std::hash::Hasher;
use std::sync::Arc;

/// Place backend-shaped glyphs on Alacritty's authoritative cell grid. Terminal
/// hit testing and selection use that grid directly, rather than text-layout
/// caret geometry. Shape once per cached row, including combining characters
/// and wide-cell spacers, instead of reshaping individual cells.
#[allow(clippy::too_many_arguments)]
pub(super) fn shape_terminal_grid_line(
    text: SharedString,
    runs: &[TextRun],
    cells: &[IndexedCell],
    row: i32,
    cols: usize,
    font_size: Pixels,
    cell_width: Pixels,
    window: &mut Window,
) -> gpui::ShapedLine {
    use alacritty_terminal::term::cell::Flags;

    // Each drawn cell's first byte in `text`, and its column.
    let mut source = Vec::new();
    let mut offset = 0;
    for cell in cells
        .iter()
        .filter(|cell| cell.point.line.0 == row && cell.point.column.0 < cols)
    {
        if cell.cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
            continue;
        }
        let len = if matches!(cell.cell.c, ' ' | '\0') {
            1
        } else {
            cell.cell.c.len_utf8()
                + cell
                    .cell
                    .zerowidth()
                    .map_or(0, |chars| chars.iter().map(|ch| ch.len_utf8()).sum())
        };
        source.push((offset, cell.point.column.0));
        offset += len;
    }
    debug_assert_eq!(offset, text.len(), "terminal text and cell source agree");

    // Plain output has one cell a byte, which needs no search for the cell or
    // for where the text system put it.
    let ascii_grid = text.is_ascii() && source.len() == offset;
    let mut shaped = window.text_system().shape_line(text, font_size, runs, None);
    let native = Arc::clone(&shaped);
    let place = |glyph: &gpui::ShapedGlyph| {
        let mut glyph = glyph.clone();
        if ascii_grid {
            glyph.position.x = cell_width * source[glyph.index].1 as f32;
            return glyph;
        }
        let after = source.partition_point(|cell| cell.0 <= glyph.index);
        if let Some(&(start, column)) = after.checked_sub(1).map(|ix| &source[ix]) {
            // A cluster's marks keep their place around its first glyph.
            glyph.position.x += cell_width * column as f32 - native.x_for_index(start);
        }
        glyph
    };
    *shaped = Arc::new(gpui::LineLayout {
        font_size: native.font_size,
        width: cell_width * cols as f32,
        ascent: native.ascent,
        descent: native.descent,
        runs: native
            .runs
            .iter()
            .map(|run| gpui::ShapedRun {
                font_id: run.font_id,
                glyphs: run.glyphs.iter().map(place).collect(),
            })
            .collect(),
        len: native.len,
    });
    shaped
}

#[derive(Default)]
pub struct TerminalCanvasPaintState {
    pub(super) bounds: Bounds<Pixels>,
    pub(super) terminal_bg: gpui::Rgba,
    pub(super) selection_rects: Vec<Bounds<Pixels>>,
    pub(super) background_rects: Vec<(Point<Pixels>, gpui::Size<Pixels>, gpui::Rgba)>,
    pub(super) lines: Vec<(ShapedLine, Point<Pixels>, Pixels)>,
    pub cursor: Option<TerminalPaintCursor>,
}

#[derive(Clone)]
pub struct TerminalPaintCursor {
    pub(super) bounds: Bounds<Pixels>,
    pub(super) shape: TerminalCursorShape,
}

/// Grid dimensions read live from the backing `Term`, rather than from the
/// `last_content` snapshot that is only refreshed during canvas prepaint. Any
/// `scroll_display` (autoscroll tick, wheel, scrollbar drag, scrollback keys)
/// leaves that snapshot's `display_offset` stale until the next paint, so
/// selection must resolve against these values instead.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TerminalGridGeometry {
    pub(super) display_offset: usize,
    pub history_size: usize,
    pub columns: usize,
    pub screen_lines: usize,
}

pub(super) fn paint_terminal_canvas_state(
    paint_state: TerminalCanvasPaintState,
    theme: AppTheme,
    window: &mut Window,
    cx: &mut App,
) {
    window.paint_quad(gpui::fill(paint_state.bounds, paint_state.terminal_bg));
    for (origin, rect_size, color) in paint_state.background_rects {
        window.paint_quad(gpui::fill(Bounds::new(origin, rect_size), color));
    }
    for rect in paint_state.selection_rects {
        window.paint_quad(gpui::fill(
            rect,
            with_alpha(theme.colors.accent.foreground, TERMINAL_SELECTION_ALPHA),
        ));
    }
    for (line, origin, line_height) in paint_state.lines {
        let _ = line.paint(origin, line_height, gpui::TextAlign::Left, None, window, cx);
    }
    if let Some(cursor) = paint_state.cursor {
        paint_terminal_cursor(cursor, theme, window);
    }
}

pub(super) fn terminal_caret_bounds(cell_bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    let width = (cell_bounds.size.width * TERMINAL_CARET_WIDTH_RATIO)
        .max(px(TERMINAL_CARET_MIN_WIDTH_PX))
        .min(px(TERMINAL_CARET_MAX_WIDTH_PX))
        .min(cell_bounds.size.width.max(px(1.0)));
    let inset_y = (cell_bounds.size.height * 0.08)
        .max(px(TERMINAL_CARET_VERTICAL_INSET_PX))
        .min((cell_bounds.size.height / 2.0).max(px(0.0)));
    let height = (cell_bounds.size.height - inset_y * 2.0).max(px(1.0));
    Bounds::new(
        point(cell_bounds.left(), cell_bounds.top() + inset_y),
        size(width, height),
    )
}

pub(super) fn paint_terminal_cursor(
    cursor: TerminalPaintCursor,
    theme: AppTheme,
    window: &mut Window,
) {
    let cursor_color = terminal_default_foreground(theme);
    match cursor.shape {
        TerminalCursorShape::Beam => {
            let caret = terminal_caret_bounds(cursor.bounds);
            window.paint_quad(
                gpui::fill(caret, cursor_color).corner_radii(px(TERMINAL_CARET_RADIUS_PX)),
            );
        }
        TerminalCursorShape::Underline => {
            let height = (cursor.bounds.size.height * 0.12).max(px(1.0));
            let underline = Bounds::new(
                point(cursor.bounds.left(), cursor.bounds.bottom() - height),
                size(cursor.bounds.size.width.max(px(1.0)), height),
            );
            window.paint_quad(gpui::fill(underline, cursor_color));
        }
        TerminalCursorShape::Block => {
            window.paint_quad(gpui::fill(cursor.bounds, cursor_color));
        }
        TerminalCursorShape::Hollow => {
            let thickness = px(1.0)
                .min(cursor.bounds.size.width / 2.0)
                .min(cursor.bounds.size.height / 2.0)
                .max(px(1.0));
            let top = Bounds::new(
                cursor.bounds.origin,
                size(cursor.bounds.size.width, thickness),
            );
            let bottom = Bounds::new(
                point(cursor.bounds.left(), cursor.bounds.bottom() - thickness),
                size(cursor.bounds.size.width, thickness),
            );
            let left = Bounds::new(
                cursor.bounds.origin,
                size(thickness, cursor.bounds.size.height),
            );
            let right = Bounds::new(
                point(cursor.bounds.right() - thickness, cursor.bounds.top()),
                size(thickness, cursor.bounds.size.height),
            );
            for edge in [top, bottom, left, right] {
                window.paint_quad(gpui::fill(edge, cursor_color));
            }
        }
        TerminalCursorShape::Hidden => {}
    }
}

pub(super) fn terminal_cursor_width(
    cursor_char: char,
    base_style: &gpui::TextStyle,
    font_size: Pixels,
    cell_width: Pixels,
    window: &Window,
) -> Pixels {
    if cursor_char.is_whitespace() {
        return cell_width;
    }
    let cursor_text = cursor_char.to_string();
    let shaped = window.text_system().shape_line(
        cursor_text.clone().into(),
        font_size,
        &[TextRun {
            len: cursor_text.len(),
            font: base_style.font(),
            color: base_style.color,
            ..Default::default()
        }],
        None,
    );
    shaped.width.max(cell_width).ceil()
}

pub(super) fn terminal_snap_to_device_pixels(window: &Window, value: Pixels) -> Pixels {
    let scale_factor = window.scale_factor().max(1.0);
    Pixels::from((f32::from(value) * scale_factor).floor() / scale_factor)
}

pub(super) fn terminal_row_fingerprint(cells: &[IndexedCell], row: i32, cols: usize) -> u64 {
    let mut hasher = FxHasher::default();
    row.hash(&mut hasher);
    cols.hash(&mut hasher);

    for cell in cells.iter().filter(|cell| cell.point.line.0 == row) {
        cell.point.column.0.hash(&mut hasher);
        cell.cell.c.hash(&mut hasher);
        cell.cell.flags.hash(&mut hasher);
        hash_terminal_color(cell.cell.fg, &mut hasher);
        hash_terminal_color(cell.cell.bg, &mut hasher);
        if let Some(zw_chars) = cell.cell.zerowidth() {
            zw_chars.len().hash(&mut hasher);
            for ch in zw_chars {
                ch.hash(&mut hasher);
            }
        }
    }

    hasher.finish()
}

pub(super) fn hash_terminal_color<H: Hasher>(
    color: alacritty_terminal::vte::ansi::Color,
    hasher: &mut H,
) {
    use alacritty_terminal::vte::ansi::Color;

    match color {
        Color::Named(name) => {
            0u8.hash(hasher);
            std::mem::discriminant(&name).hash(hasher);
        }
        Color::Spec(rgb) => {
            1u8.hash(hasher);
            rgb.r.hash(hasher);
            rgb.g.hash(hasher);
            rgb.b.hash(hasher);
        }
        Color::Indexed(index) => {
            2u8.hash(hasher);
            index.hash(hasher);
        }
    }
}

#[cfg(test)]
mod grid_layout_tests;
