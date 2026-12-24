//! Puts the panes, their headers and what is drawn around them on screen.

use super::buttons::{arrow_icon, side_name};
use super::layout::PaneRow;
use super::paint::Numbers;
use super::{MergeEvent, MergeView, Pane};
use crate::kit::MINIMAP_COLUMN_WIDTH_PX;
use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use crate::view::components::{Button, ButtonStyle, Scrollbar};
use crate::view::conflict_resolver::document::MergeSide;
use crate::view::icons::svg_icon;
use gpui::prelude::*;
use gpui::{
    App, Context, Div, MouseButton, MouseMoveEvent, Pixels, SharedString, Stateful, Window, canvas,
    div, px,
};

/// The space between two panes, for the connectors and the buttons on them.
const GUTTER_WIDTH: f32 = 74.0;

fn gutter_width(scale: UiScale) -> Pixels {
    scale.px(GUTTER_WIDTH)
}

/// The space at the right, for the marker map or the scrollbar in its place.
fn map_width(cx: &App) -> Pixels {
    if crate::session_ui::show_marker_map(cx) {
        px(MINIMAP_COLUMN_WIDTH_PX)
    } else {
        Scrollbar::gutter()
    }
}

impl MergeView {
    /// The header of a row of panes. `beside` is how much wider it is than they
    /// are, for what stands at their right.
    fn header(&self, row: &PaneRow, beside: Pixels, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let scale = UiScale::current(cx);
        let header = div()
            .flex()
            .flex_none()
            .w_full()
            .h(crate::view::components::content_header_height(scale))
            .border_b_1()
            .border_color(theme.colors.stroke.subtle)
            .bg(theme.colors.surface.panel)
            .text_size(scale.ui_text(13.0));
        if row.panes == [Pane::Base] {
            self.base_header(header, beside, cx)
        } else {
            self.texts_header(header, beside, cx)
        }
    }

    fn base_header(&self, header: Div, beside: Pixels, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let scale = UiScale::current(cx);
        let color = theme.colors.foreground.secondary;
        let icon = |path| svg_icon(path, color, scale.px(14.0)).flex_none();
        let close = Button::new("merge_base_hide", "")
            .style(ButtonStyle::Transparent)
            .start_slot(icon("icons/generic_close.svg"))
            .no_focus()
            .tooltip("Hide the base")
            .on_click(theme, cx, |_, _, _, cx| cx.emit(MergeEvent::HideBasePane));
        header
            .debug_selector(|| "merge_base_header".into())
            .items_center()
            .gap(scale.px(6.0))
            .pl(scale.px(8.0))
            .pr(scale.px(8.0) + beside)
            .child(icon("icons/layers.svg"))
            .child(title("merge_title_base", "Base".into(), theme))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .text_color(color)
                    .child("the version both sides started from, read-only"),
            )
            .child(close)
    }

    fn texts_header(&self, header: Div, beside: Pixels, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let scale = UiScale::current(cx);
        let gutter = gutter_width(scale);
        let cell = |grow: Pixels| {
            div()
                .flex()
                .items_center()
                .gap(scale.px(8.0))
                .flex_grow(1.0)
                .flex_shrink(1.0)
                .flex_basis(grow)
                .min_w(px(0.0))
                .overflow_hidden()
                .h_full()
                .px(scale.px(8.0))
        };
        header
            .debug_selector(|| "merge_headers".into())
            .child(
                cell(gutter)
                    .child(self.side_title(MergeSide::Local, cx))
                    .child(div().flex_1())
                    .child(self.take_all(MergeSide::Local, cx)),
            )
            .child(
                cell(px(0.0))
                    .child(title("merge_title_result", "Result".into(), theme))
                    .child(hint("type anywhere to edit".into(), theme)),
            )
            .child(
                cell(gutter + beside)
                    .child(self.take_all(MergeSide::Remote, cx))
                    .child(div().flex_1())
                    .child(self.side_title(MergeSide::Remote, cx)),
            )
    }

    /// The branch or commit a side comes from, and which side it is.
    fn side_title(&self, side: MergeSide, cx: &App) -> Div {
        let theme = self.theme;
        let scale = UiScale::current(cx);
        let selector = match side {
            MergeSide::Local => "merge_title_local",
            MergeSide::Remote => "merge_title_remote",
        };
        let icon = svg_icon(
            "icons/git_branch.svg",
            theme.colors.accent.foreground,
            scale.px(14.0),
        )
        .flex_none();
        let row = div()
            .flex()
            .items_center()
            .min_w(px(0.0))
            .gap(scale.px(6.0));
        match self.names.of(side) {
            Some(name) => row
                .child(icon)
                .child(title(selector, name.clone(), theme))
                .child(hint(side_name(side).into(), theme)),
            None => row
                .child(icon)
                .child(title(selector, side_name(side).into(), theme)),
        }
    }

    /// Resolve every conflict that is left with one side.
    fn take_all(&self, side: MergeSide, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = self.theme;
        let scale = UiScale::current(cx);
        let name = side_name(side);
        let is_done = self
            .document
            .as_ref()
            .is_none_or(|document| document.open_conflict_count() == 0);
        let icon = svg_icon(
            arrow_icon(side),
            theme.colors.foreground.secondary,
            scale.px(14.0),
        );
        let id = match side {
            MergeSide::Local => "merge_take_all_local",
            MergeSide::Remote => "merge_take_all_remote",
        };
        let button = Button::new(id, "Take all")
            .style(ButtonStyle::Transparent)
            .no_focus()
            .disabled_when(is_done, "No conflict is left to decide")
            .tooltip(format!("Use {name} for every conflict that is left"));
        let button = match side {
            MergeSide::Local => button.end_slot(icon),
            MergeSide::Remote => button.start_slot(icon),
        };
        button.on_click(theme, cx, move |this, _, _, cx| this.pick_all(side, cx))
    }

    fn pane(&self, pane: Pane, numbers_width: Pixels, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let scroll = &self.panes[pane.index()].scroll;
        let strip = Scrollbar::gutter();
        div()
            .debug_selector(move || pane.id().into())
            .relative()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .pl(numbers_width)
            .pb(strip)
            // The editor keeps the press for itself, so look at it before.
            .capture_any_mouse_down(cx.listener(move |this, event, window, cx| {
                this.pane_pressed(pane, event, window, cx);
            }))
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                this.pane_hovered(pane, event.position, cx);
            }))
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
            .child(
                div()
                    .absolute()
                    .left(numbers_width)
                    .right_0()
                    .bottom_0()
                    .h(strip)
                    .child(
                        Scrollbar::horizontal(pane.horizontal_scrollbar_id(), scroll.clone())
                            .render(theme),
                    ),
            )
    }

    /// The space between two panes. A wheel over it scrolls them too.
    fn gutter(&self, left: Pane, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = match left {
            Pane::Result => "merge_gutter_remote",
            Pane::Local | Pane::Remote | Pane::Base => "merge_gutter_local",
        };
        div()
            .id(id)
            .debug_selector(move || id.into())
            .flex_none()
            .w(gutter_width(UiScale::current(cx)))
            .h_full()
            .on_scroll_wheel(cx.listener(|this, event, window, cx| {
                this.scroll_beside(event, window, cx);
            }))
    }

    fn row(&self, row: &PaneRow, numbers: &Numbers, cx: &mut Context<Self>) -> Div {
        let mut panes = div()
            .font_family(numbers.font_family())
            .flex()
            .w_full()
            .flex_grow(row.share)
            .flex_shrink(1.0)
            .flex_basis(px(0.0))
            .min_h(px(0.0));
        let mut before = None;
        for &pane in row.panes {
            if let Some(before) = before.replace(pane) {
                panes = panes.child(self.gutter(before, cx));
            }
            panes = panes.child(self.pane(pane, numbers.width, cx));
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
                move |_, window, cx| {
                    view.update(cx, |view, cx| {
                        view.note_scroll_offsets(window);
                        view.prepaint_overlay(&numbers, window, cx)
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
        for (position, row) in self.pane_rows().iter().enumerate() {
            if position > 0 {
                rows = rows.child(self.header(row, px(0.0), cx).border_t_1());
            }
            rows = rows.child(self.row(row, &numbers, cx));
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

fn title(selector: &'static str, text: SharedString, theme: AppTheme) -> Div {
    div()
        .debug_selector(move || selector.into())
        .min_w(px(0.0))
        .truncate()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme.colors.foreground.primary)
        .child(text)
}

fn hint(text: SharedString, theme: AppTheme) -> Div {
    div()
        .flex_none()
        .text_color(theme.colors.foreground.secondary)
        .child(text)
}

impl Render for MergeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_heights(cx);
        // The card that had the keyboard is gone, so the result gets it.
        if self
            .left_focus
            .take()
            .is_some_and(|card| card.is_focused(window))
        {
            let result = self.input(Pane::Result).read(cx).focus_handle();
            window.focus(&result, cx);
        }
        div()
            .debug_selector(|| "merge_view".into())
            .size_full()
            .min_h(px(0.0))
            .flex()
            .flex_col()
            // A press that no editor took leaves the keyboard with the result.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    let result = this.input(Pane::Result).read(cx).focus_handle();
                    if result.is_focused(window) {
                        crate::text_selection_owner::preserve(cx);
                    }
                    cx.stop_propagation();
                }),
            )
            .children(
                self.pane_rows()
                    .first()
                    .map(|row| self.header(row, map_width(cx), cx)),
            )
            .child(self.body(cx))
    }
}
