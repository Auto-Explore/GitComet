//! Puts the panes, their headers and what is drawn around them on screen.

use super::layout::{MergeLayout, PaneRow};
use super::paint::Numbers;
use super::{MergeView, Pane};
use crate::kit::click::PointerClickExt as _;
use crate::kit::{MINIMAP_COLUMN_WIDTH_PX, TextInput};
use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use crate::view::components::Scrollbar;
use gpui::prelude::*;
use gpui::{
    App, Context, Div, Entity, MouseButton, MouseMoveEvent, Pixels, Stateful, Window, canvas, div,
    px,
};

/// The space between two panes, for the connectors and the buttons on them.
const GUTTER_WIDTH: f32 = 74.0;

pub(super) fn gutter_width(scale: UiScale) -> Pixels {
    scale.px(GUTTER_WIDTH)
}

/// The space at the right, for the marker map or the scrollbar in its place.
pub(super) fn map_width(cx: &App) -> Pixels {
    if crate::session_ui::show_marker_map(cx) {
        px(MINIMAP_COLUMN_WIDTH_PX)
    } else {
        Scrollbar::gutter()
    }
}

/// The line between two panes, or two headers, that touch.
pub(super) fn divider(theme: AppTheme) -> Div {
    div()
        .flex_none()
        .w(px(1.0))
        .h_full()
        .bg(theme.colors.stroke.subtle)
}

impl MergeView {
    /// Leave the keyboard with the text that has it, for a press beside every
    /// text.
    pub(super) fn keep_keyboard(&self, window: &Window, cx: &mut Context<Self>) {
        let has_keyboard =
            |input: &Entity<TextInput>| input.read(cx).focus_handle().is_focused(window);
        if self.editors().any(has_keyboard) {
            crate::text_selection_owner::preserve(cx);
        }
    }

    /// A pane with `part` of the width that those beside each other share.
    fn pane(&self, pane: Pane, part: f32, margin: Pixels, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = self.theme;
        let scroll = &self.panes[pane.index()].scroll;
        let (strip, beside) = (self.strip(), self.side_strip());
        div()
            .id(("merge_pane", pane.index()))
            .debug_selector(move || pane.id().into())
            .relative()
            .flex_grow(part)
            .flex_shrink(1.0)
            .flex_basis(px(0.0))
            .min_w(px(0.0))
            .h_full()
            .pl(margin)
            .pr(beside)
            .pb(strip)
            // The editor keeps the press for itself, so look at it before.
            .capture_any_mouse_down(cx.listener(move |this, event, _, cx| {
                this.pane_pressed(pane, event, cx);
            }))
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |this, event, window, cx| {
                    this.pane_right_clicked(pane, event, window, cx);
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                this.pane_hovered(pane, event.position, cx);
            }))
            .child(
                Self::beside_text(pane, cx)
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .w(margin),
            )
            .child(
                div()
                    .id(pane.id())
                    .size_full()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .flex()
                    .flex_col()
                    .items_start()
                    .overflow_scroll()
                    .track_scroll(scroll)
                    .child(self.input(pane).clone()),
            )
            .when(strip > px(0.0), |area| {
                let bar = Scrollbar::horizontal(pane.horizontal_scrollbar_id(), scroll.clone());
                area.child(
                    div()
                        .absolute()
                        .left(margin)
                        .right(beside)
                        .bottom_0()
                        .h(strip)
                        .child(bar.render(theme)),
                )
            })
            .when(beside > px(0.0), |area| {
                let bar = Scrollbar::new(pane.vertical_scrollbar_id(), scroll.clone());
                area.child(
                    Self::beside_text(pane, cx)
                        .absolute()
                        .top_0()
                        .bottom(strip)
                        .right_0()
                        .w(beside)
                        .child(bar.render(theme)),
                )
            })
    }

    /// A strip beside a text, over which a wheel scrolls it too.
    fn beside_text(pane: Pane, cx: &mut Context<Self>) -> Div {
        div().on_scroll_wheel(cx.listener(move |this, event, window, cx| {
            this.scroll_beside(pane, event, window, cx);
        }))
    }

    /// The space between two panes.
    fn gutter(&self, left: Pane, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = match left {
            Pane::Result => "merge_gutter_remote",
            Pane::Local | Pane::Remote | Pane::Base => "merge_gutter_local",
        };
        Self::beside_text(Pane::Result, cx)
            .id(id)
            .debug_selector(move || id.into())
            .flex_none()
            .h_full()
            .w(gutter_width(UiScale::current(cx)))
    }

    /// A row of panes with `part` of the height that the rows share.
    fn row(&self, row: &PaneRow, part: f32, numbers: &Numbers, cx: &mut Context<Self>) -> Div {
        let mut panes = div()
            .font_family(numbers.font_family())
            .flex()
            .w_full()
            .flex_grow(part)
            .flex_shrink(1.0)
            .flex_basis(px(0.0))
            .min_h(px(0.0));
        let mut before = None;
        for (&pane, part) in row.panes.iter().zip(self.borders().parts(row.split)) {
            panes = panes.children(before.replace(pane).map(|before| {
                if row.is_joined {
                    self.gutter(before, cx).into_any_element()
                } else {
                    divider(self.theme).into_any_element()
                }
            }));
            panes = panes.child(self.pane(pane, part, numbers.margin(pane), cx));
        }
        panes
    }

    /// Every row of panes with the map beside them, and the headers of all rows
    /// but the first.
    fn body(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = self.theme;
        let numbers = self.numbers(cx);
        // Drawn first, so the texts are on top. It scrolls the panes to one
        // place before they are laid out, and draws what they show then.
        let backdrop = {
            let view = cx.entity();
            let painted = view.clone();
            let numbers = numbers.clone();
            canvas(
                move |bounds, window, cx| {
                    view.update(cx, |view, cx| view.scroll_together(bounds, window, cx));
                },
                move |_, (), window, cx| {
                    let paint =
                        painted.update(cx, |view, cx| view.paint_backdrop(&numbers, window, cx));
                    paint(window, cx);
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        };
        // Laid out last, with the panes where they are in this frame.
        let overlay = {
            let view = cx.entity();
            let numbers = numbers.clone();
            canvas(
                move |bounds, window, cx| {
                    view.update(cx, |view, cx| {
                        view.note_scroll_offsets(window);
                        let first = view.first_lines_in_view();
                        let has_new_rows = view.follow_rows(window, cx);
                        let overlay = view.prepaint_overlay(bounds, &numbers, window, cx);
                        if view.fit_cards(cx) || has_new_rows {
                            view.aim_again(first, window);
                        }
                        overlay
                    })
                },
                |_, rows, window, cx| {
                    for row in rows {
                        row.paint(window, cx);
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        };
        let mut rows = div().flex().flex_col().flex_1().min_w(px(0.0)).h_full();
        for (position, (row, part)) in self.rows_with_parts().enumerate() {
            if position > 0 {
                rows = rows.child(self.header(row, px(0.0), cx).border_t_1());
            }
            rows = rows.child(self.row(row, part, &numbers, cx));
        }
        div()
            .id("merge_body")
            .relative()
            .flex_1()
            .w_full()
            .min_h(px(0.0))
            .overflow_hidden()
            .bg(theme.colors.editor.background)
            .on_hover(cx.listener(|this, is_hovered: &bool, _, cx| {
                if !is_hovered {
                    this.hover(None, cx);
                }
            }))
            .child(backdrop)
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .child(rows)
                    .child(self.map_strip(cx)),
            )
            .child(overlay)
            .children(self.mark_label(cx))
    }

    /// The marker map, or a plain scrollbar when it is turned off.
    fn map_strip(&self, cx: &mut Context<Self>) -> Div {
        let pane = self.marked_pane;
        let scroll = self.panes[pane.index()].scroll.clone();
        let mut bar = Scrollbar::new("merge_scrollbar", scroll);
        // The bar keeps the pointer from everything behind it.
        let mut pointer = None;
        if crate::session_ui::show_marker_map(cx) {
            bar = bar.minimap_instead_of_track(map_width(cx), self.map.clone());
            pointer = Some(
                div()
                    .id("merge_map_pointer")
                    .absolute()
                    .inset_0()
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                        this.point_at_mark(Some(event.position), cx);
                    }))
                    .on_hover(cx.listener(|this, is_hovered: &bool, _, cx| {
                        if !is_hovered {
                            this.point_at_mark(None, cx);
                        }
                    })),
            );
        }
        div()
            .debug_selector(|| "merge_map".into())
            .flex_none()
            .relative()
            .w(map_width(cx))
            .h_full()
            .child(bar.render(self.theme))
            .children(pointer)
    }

    /// What the mark on the map is that the pointer is at, beside the map.
    fn mark_label(&self, cx: &App) -> Option<Div> {
        let mark = self.pointed_mark?;
        let label = self.change_label(mark.change, cx)?;
        let (theme, scale) = (self.theme, UiScale::current(cx));
        let height = scale.px(26.0);
        let last_top = (mark.map_height - height).max(px(0.0));
        Some(
            div()
                .debug_selector(|| "merge_mark_label".into())
                .absolute()
                .right(map_width(cx) + scale.px(4.0))
                .top((mark.y - height / 2.0).clamp(px(0.0), last_top))
                .h(height)
                .flex()
                .items_center()
                .px_2()
                .rounded(px(theme.radii.row))
                .border_1()
                .border_color(theme.colors.stroke.default)
                .bg(theme.colors.tooltip.background)
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.tooltip.foreground)
                .whitespace_nowrap()
                .child(label),
        )
    }
}

impl Render for MergeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.fit_layout(window, cx);
        self.follow_sizes(window, cx);
        // The card that had the keyboard is gone, so the result gets it.
        let left = std::mem::take(&mut self.left_focus);
        if left.iter().any(|card| card.is_focused(window)) {
            let result = self.input(Pane::Result).read(cx).focus_handle();
            window.focus(&result, cx);
        }
        div()
            .debug_selector(|| "merge_view".into())
            .size_full()
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.keep_keyboard(window, cx);
                    cx.stop_propagation();
                }),
            )
            .children(
                self.pane_rows()
                    .first()
                    .filter(|_| self.layout() != MergeLayout::Cards)
                    .map(|row| self.header(row, map_width(cx), cx)),
            )
            .child(self.body(cx))
            .children(self.aligning_strip(cx))
    }
}
