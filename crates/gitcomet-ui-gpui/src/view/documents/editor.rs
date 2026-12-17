use crate::kit::TextInput;
use crate::theme::AppTheme;
use crate::ui_scale;
use crate::view::{components::Scrollbar, restrict_scroll_to_vertical_axis, rows};
use gpui::prelude::*;
use gpui::{
    Div, Entity, Pixels, ScrollHandle, Stateful, UniformList, UniformListScrollHandle, div, point,
    px,
};

pub(in crate::view) struct EditorViewport<'a> {
    pub id: &'static str,
    pub gutter_id: &'static str,
    pub scroll_id: &'static str,
    pub vertical_id: &'static str,
    pub horizontal_id: &'static str,
    pub input: &'a Entity<TextInput>,
    pub scroll: &'a ScrollHandle,
    pub gutter_scroll: &'a UniformListScrollHandle,
    pub wrap: bool,
}

impl EditorViewport<'_> {
    pub(in crate::view) fn render<V: 'static>(
        self,
        frame: Div,
        gutter: Option<(Pixels, UniformList)>,
        theme: AppTheme,
        cx: &mut gpui::Context<V>,
    ) -> Stateful<Div> {
        let vertical_width = Scrollbar::gutter();
        let horizontal_height = if self.wrap { px(0.0) } else { vertical_width };
        let vertical = Scrollbar::new(self.vertical_id, self.scroll.clone());
        #[cfg(test)]
        let vertical = vertical.debug_selector(self.vertical_id);

        // The editor is the master: its offset is copied into the virtualized
        // gutter before layout, and again after prepaint for caret autoscroll.
        let sync_gutter = {
            let scroll = self.scroll.clone();
            let gutter = self.gutter_scroll.clone();
            move || {
                let target_y = scroll.offset().y;
                let base = gutter.0.borrow().base_handle.clone();
                if base.offset().y != target_y {
                    base.set_offset(point(px(0.0), target_y));
                }
            }
        };
        sync_gutter();

        frame
            .on_children_prepainted(move |_, _, _| sync_gutter())
            .id(self.id)
            .debug_selector(|| self.id.into())
            .relative()
            .flex()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .bg(theme.colors.editor.background)
            .font_family(crate::font_preferences::current_editor_font_family(cx))
            .when_some(gutter, |row, (width, list)| {
                let scroll = self.scroll.clone();
                row.child(
                    div()
                        .id(self.gutter_id)
                        .debug_selector(|| self.gutter_id.into())
                        .w(width)
                        .h_full()
                        .pb(horizontal_height)
                        .min_h(px(0.0))
                        .flex_shrink_0()
                        .bg(theme.colors.editor.gutter_background)
                        .border_r_1()
                        .border_color(theme.colors.editor.indent_guide)
                        .on_scroll_wheel(cx.listener(
                            move |_, event: &gpui::ScrollWheelEvent, window, cx| {
                                let delta = event.delta.pixel_delta(window.line_height());
                                let offset = scroll.offset();
                                let max_y = scroll.max_offset().y.max(px(0.0));
                                let next_y = (offset.y + delta.y).clamp(-max_y, px(0.0));
                                if next_y != offset.y {
                                    scroll.set_offset(point(offset.x, next_y));
                                    cx.notify();
                                }
                                cx.stop_propagation();
                            },
                        ))
                        .child(
                            list.h_full()
                                .min_h(px(0.0))
                                .track_scroll(self.gutter_scroll),
                        ),
                )
            })
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .pb(horizontal_height)
                    .min_h(px(0.0))
                    .child(
                        div()
                            .id(self.scroll_id)
                            .debug_selector(|| self.scroll_id.into())
                            .flex()
                            .flex_col()
                            .w_full()
                            .min_w(px(0.0))
                            .h_full()
                            .min_h(px(0.0))
                            .pl_2()
                            .pr(vertical_width)
                            .when(self.wrap, |d| {
                                restrict_scroll_to_vertical_axis(
                                    d.items_stretch().overflow_hidden().overflow_y_scroll(),
                                )
                            })
                            .when(!self.wrap, |d| d.items_start().overflow_scroll())
                            .track_scroll(self.scroll)
                            .child(self.input.clone()),
                    )
                    // Outside the moving surface, or the offset moves the track too.
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .right_0()
                            .bottom(horizontal_height)
                            .w(vertical_width)
                            .child(vertical.render(theme)),
                    )
                    .when(!self.wrap, |container| {
                        let horizontal =
                            Scrollbar::horizontal(self.horizontal_id, self.scroll.clone());
                        #[cfg(test)]
                        let horizontal = horizontal.debug_selector(self.horizontal_id);
                        container.child(
                            div()
                                .absolute()
                                .left_0()
                                .right(vertical_width)
                                .bottom_0()
                                .h(horizontal_height)
                                .child(horizontal.render(theme)),
                        )
                    }),
            )
    }
}

pub(in crate::view) fn rebuild_wrap_row_starts(
    starts: &mut Vec<usize>,
    line_count: usize,
    rows_per_line: &[usize],
) -> usize {
    starts.clear();
    if rows_per_line.len() != line_count {
        return line_count;
    }
    starts.reserve(line_count);
    let mut total = 0usize;
    for &rows in rows_per_line {
        starts.push(total);
        total = total.saturating_add(rows.max(1));
    }
    total
}

/// Map a gutter row to its logical line and whether it is a continuation of the
/// line above.
///
/// `starts[line]` is the first gutter row that line owns; an empty `starts`
/// means the buffer is not wrapping, where the two spaces coincide.
pub(in crate::view) fn file_editor_line_for_visual_row(
    starts: &[usize],
    visual_ix: usize,
) -> (usize, bool) {
    if starts.is_empty() {
        return (visual_ix, false);
    }
    // The last line whose first row is at or before this one.
    let line_ix = starts.partition_point(|&start| start <= visual_ix).max(1) - 1;
    (line_ix, starts[line_ix] != visual_ix)
}

/// Width of the editor's line-number gutter: the number cell plus the row's
/// `px_2` padding, so the container hugs its content and the divider sits right
/// against the code. The blame column, when shown, is added on top of this.
pub(in crate::view) fn file_editor_gutter_width(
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
