//! Shared line numbers for standalone and working-tree documents.
use crate::ui_scale;
use crate::view::rows;
use gpui::{Pixels, point, px};

/// Direct a wheel over the gutter to the actual editor scroll handle.
pub(in crate::view) fn scroll_editor<T: 'static>(
    editor_scroll: &gpui::ScrollHandle,
    cx: &gpui::Context<T>,
) -> impl Fn(&gpui::ScrollWheelEvent, &mut gpui::Window, &mut gpui::App) + 'static {
    let editor_scroll = editor_scroll.clone();
    cx.listener(move |_, event: &gpui::ScrollWheelEvent, window, cx| {
        let delta = event.delta.pixel_delta(window.line_height());
        let offset = editor_scroll.offset();
        let max_y = editor_scroll.max_offset().y.max(px(0.0));
        let next_y = (offset.y + delta.y).clamp(-max_y, px(0.0));
        if next_y != offset.y {
            editor_scroll.set_offset(point(offset.x, next_y));
            cx.notify();
        }
        cx.stop_propagation();
    })
}

/// Width of the editor's line-number gutter: the number cell plus the row's
/// `px_2` padding, so the container hugs its content and the divider sits right
/// against the code. The blame column, when shown, is added on top of this.
pub(in crate::view) fn width(
    line_count: usize,
    show_line_numbers: bool,
    scale: impl Into<ui_scale::UiScale>,
) -> Pixels {
    let scale = scale.into();
    let ui_scale_percent = scale.percent();
    if !show_line_numbers {
        return px(0.0);
    }
    // `px_2` on each side, scaled with everything else so the number cell is not
    // clipped once the digits grow with the UI. The digit width itself is already
    // scaled by `resolved_output_line_no_width`.
    let padding = ui_scale::design_px_from_percent(8.0 + 8.0, ui_scale_percent);
    rows::resolved_output_line_no_width(line_count, scale) + padding
}
