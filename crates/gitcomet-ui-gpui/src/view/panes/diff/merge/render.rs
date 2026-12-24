//! Puts the panes, their headers and what is drawn around them on screen.

use super::buttons::{arrow_icon, side_name};
use super::paint::{Numbers, clip_to};
use super::{MergeView, Pane};
use crate::kit::MINIMAP_COLUMN_WIDTH_PX;
use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use crate::view::components::{Button, ButtonStyle, Scrollbar};
use crate::view::conflict_resolver::document::MergeSide;
use crate::view::icons::svg_icon;
use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, Div, MouseButton, Pixels, SharedString, Stateful, Window, canvas, div, px,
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
    /// The height of every pane's text in `body`.
    pub(super) fn pane_height(&self, body: Bounds<Pixels>) -> Pixels {
        (body.size.height - Scrollbar::gutter()).max(px(0.0))
    }

    fn numbers_width(&self, cx: &App) -> Pixels {
        let is_shown = self.display.is_none_or(|display| display.line_numbers);
        let lines = Pane::ALL
            .into_iter()
            .map(|pane| self.input(pane).read(cx).text_snapshot().line_count())
            .max();
        crate::view::documents::editor::gutter_width(
            lines.unwrap_or(1),
            is_shown,
            UiScale::current(cx),
        )
    }

    /// The space on the right of a line number.
    pub(super) fn number_padding(&self, cx: &App) -> Pixels {
        UiScale::current(cx).px(8.0)
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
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
        div()
            .debug_selector(|| "merge_headers".into())
            .flex()
            .flex_none()
            .w_full()
            .h(crate::view::components::content_header_height(scale))
            .border_b_1()
            .border_color(theme.colors.stroke.subtle)
            .bg(theme.colors.surface.panel)
            .text_size(scale.ui_text(13.0))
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
                cell(gutter + map_width(cx))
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
    fn gutter(&self, id: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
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

    fn body(&self, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let font_family = crate::font_preferences::current_editor_font_family(cx);
        let numbers_width = self.numbers_width(cx);
        let numbers = Numbers {
            width: numbers_width,
            font_family: font_family.clone().into(),
        };
        // Drawn first, so the texts are on top. It scrolls the panes to one
        // place before they are laid out, and draws what they show then.
        let backdrop = {
            let view = cx.entity();
            let painted = view.clone();
            canvas(
                move |bounds, window, cx| {
                    view.update(cx, |view, cx| view.scroll_together(bounds, window, cx));
                },
                move |bounds, (), window, cx| {
                    let paint = painted.update(cx, |view, cx| {
                        view.paint_backdrop(bounds, &numbers, window, cx)
                    });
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
            canvas(
                move |bounds, window, cx| {
                    window.with_content_mask(Some(clip_to(bounds)), |window| {
                        view.update(cx, |view, cx| {
                            view.note_scroll_offsets(window);
                            view.prepaint_overlay(bounds, numbers_width, window, cx)
                        })
                    })
                },
                |bounds, elements, window, cx| {
                    window.with_content_mask(Some(clip_to(bounds)), |window| {
                        for mut element in elements {
                            element.paint(window, cx);
                        }
                    });
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        };
        div()
            .relative()
            .flex_1()
            .w_full()
            .min_h(px(0.0))
            .overflow_hidden()
            .bg(theme.colors.editor.background)
            .font_family(font_family)
            .child(backdrop)
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .child(self.pane(Pane::Local, numbers_width, cx))
                    .child(self.gutter("merge_gutter_local", cx))
                    .child(self.pane(Pane::Result, numbers_width, cx))
                    .child(self.gutter("merge_gutter_remote", cx))
                    .child(self.pane(Pane::Remote, numbers_width, cx))
                    .child(self.map_strip(cx)),
            )
            .child(overlay)
    }

    /// The marker map, or a plain scrollbar when it is turned off.
    fn map_strip(&self, cx: &App) -> Div {
        let pane = self.marked_pane;
        let scroll = self.panes[pane.index()].scroll.clone();
        let mut bar = Scrollbar::new("merge_scrollbar", scroll);
        if crate::session_ui::show_marker_map(cx) {
            bar = bar.minimap_instead_of_track(map_width(cx), self.map.clone());
        }
        div()
            .debug_selector(|| "merge_map".into())
            .flex_none()
            .relative()
            .w(map_width(cx))
            .h_full()
            .child(bar.render(self.theme))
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.set_line_height(cx);
        div()
            .debug_selector(|| "merge_view".into())
            .size_full()
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.header(cx))
            .child(self.body(cx))
    }
}
