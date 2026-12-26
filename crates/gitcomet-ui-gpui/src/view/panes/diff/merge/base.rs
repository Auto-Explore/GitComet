//! What the result shows of the base: the tag of a conflict that nobody
//! decided, and for every other change a card with its base below it.

use super::cards::card_edges;
use super::excerpt::{Excerpt, without_line_end};
use super::paint::{LINE_WIDTH, Numbers, paint_numbers, result_background};
use super::{MergeView, Pane};
use crate::clipboard::{CopySource, copy_text};
use crate::kit::TextInput;
use crate::kit::click::PointerClickExt as _;
use crate::ui_scale::UiScale;
use crate::view::components::{Button, ButtonStyle, control_open_background};
use crate::view::conflict_resolver::document::{MergeAction, MergeInput};
use crate::view::icons::svg_icon;
use crate::view::tooltip::GitCometTooltipExt as _;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, Entity, MouseButton, Pixels, Point, SharedString, Stateful,
    canvas, div, point, px,
};
use std::ops::Range;

/// Why a merge has no base to look at or to use.
pub(in crate::view) const NO_BASE: &str = "This conflict has no base version.";

/// The card below a change of the result.
pub(super) struct BaseCard {
    pub(super) change: usize,
    /// `None` when the base has no lines there.
    pub(super) text: Option<Excerpt>,
}

impl BaseCard {
    pub(super) fn input(&self) -> Option<&Entity<TextInput>> {
        self.text.as_ref().map(|text| &text.input)
    }
}

/// "line 4", or "lines 4–6".
fn line_numbers(lines: &Range<usize>) -> SharedString {
    match lines.len() {
        1 => format!("line {}", lines.end).into(),
        _ => format!("lines {}–{}", lines.start + 1, lines.end).into(),
    }
}

/// The space above the text of the card.
fn text_padding(cx: &App) -> Pixels {
    UiScale::current(cx).px(4.0)
}

impl MergeView {
    /// Why the base of a change cannot be shown, or needs not to be.
    pub(in crate::view) fn base_unavailable(
        &self,
        change: usize,
        cx: &App,
    ) -> Option<&'static str> {
        if !self.has_base() {
            return Some(NO_BASE);
        }
        // A card is in front of what the result says.
        (!self.is_card(change) && self.says_base(change, cx))
            .then_some("The result shows the base text already.")
    }

    /// Whether the result says the same as the base in a change.
    fn says_base(&self, index: usize, cx: &App) -> bool {
        let Some(document) = &self.document else {
            return false;
        };
        if document.is_undecided(index) {
            return true;
        }
        let (Some(change), Some(own)) = (document.change(index), document.result_range(index))
        else {
            return false;
        };
        let base = document
            .inputs()
            .lines_text(MergeInput::Base, change.lines(MergeInput::Base));
        // Only the end of the file can be without the end of a line.
        if own.len().abs_diff(base.len()) > "\r\n".len() {
            return false;
        }
        let result = self.input(Pane::Result).read(cx).text_snapshot().rope();
        without_line_end(&result.text_for_range(own)) == without_line_end(&base)
    }

    /// Whether the base of a change can be seen beside what the result says.
    pub(in crate::view) fn shows_base_of(&self, change: usize) -> bool {
        if self.is_card(change) {
            return self.card_shows_base(change);
        }
        self.base_card
            .as_ref()
            .is_some_and(|card| card.change == change)
    }

    /// Show the base of a change, or hide it.
    pub(in crate::view) fn toggle_base_of(&mut self, change: usize, cx: &mut Context<Self>) {
        if self.is_card(change) {
            self.toggle_base_in_card(change, cx);
            return;
        }
        if self.shows_base_of(change) {
            self.close_base_card(cx);
            return;
        }
        if self.base_unavailable(change, cx).is_some() {
            return;
        }
        let Some((text, lines)) = self.document.as_ref().and_then(|document| {
            let lines = document.change(change)?.lines(MergeInput::Base).clone();
            let text = document.inputs().text(MergeInput::Base)?.clone();
            Some((text, lines))
        }) else {
            return;
        };
        self.drop_base_card(cx);
        let text = (!lines.is_empty()).then(|| Excerpt::new(&text, lines, cx));
        self.base_card = Some(BaseCard { change, text });
        self.dress_editors(cx);
        self.sync_syntax(Pane::Base, None, cx);
        self.selected = Some(change);
        self.scrolling.leader = Some(Pane::Result);
        self.scrolling.aim.reveal = Some(change);
        self.scrolling.aim.reveal_card = true;
        self.lines_moved(cx);
        cx.notify();
    }

    /// Returns whether there was a card to close.
    pub(in crate::view) fn close_base_card(&mut self, cx: &mut Context<Self>) -> bool {
        let is_open = self.base_card.is_some();
        if is_open {
            self.drop_base_card(cx);
            self.lines_moved(cx);
            cx.notify();
        }
        is_open
    }

    /// Forget the card, without placing the lines anew.
    pub(super) fn drop_base_card(&mut self, cx: &App) {
        let text = self.base_card.take().and_then(|card| card.text);
        self.drop_excerpts(text, cx);
    }

    /// Forget the card once the result says the same as it, or another card
    /// stands for the change.
    pub(super) fn drop_needless_base_card(&mut self, cx: &App) {
        let change = self.base_card.as_ref().map(|card| card.change);
        let is_needless =
            |change| self.is_card(change) || self.base_unavailable(change, cx).is_some();
        if change.is_some_and(is_needless) {
            self.drop_base_card(cx);
        }
    }

    /// The height of the card with the space around it.
    pub(super) fn base_card_height(&self, cx: &App) -> Option<Pixels> {
        let card = self.base_card.as_ref()?;
        let sizes = &self.card_sizes;
        let result = self.panes[Pane::Result.index()].scroll.bounds();
        let edges = card_edges(&(result.left()..result.right()), cx);
        let width = edges.end - edges.start - LINE_WIDTH * 2.0;
        let rows = card.text.as_ref().map_or(0, |text| {
            self.card_rows(MergeInput::Base, &text.lines, text.rows(cx), width, cx)
        });
        let padding = text_padding(cx);
        let text = padding + sizes.rows(rows) + self.strip().max(padding);
        Some(sizes.header + text + (LINE_WIDTH + sizes.margin) * 2.0)
    }

    /// The change that has the card, and the height to keep free below it.
    pub(super) fn base_card_place(&self, cx: &App) -> Option<(usize, Pixels)> {
        let change = self.base_card.as_ref()?.change;
        Some((change, self.base_card_height(cx)?))
    }

    /// The heights in the window between which the card is.
    fn base_card_span(&self) -> Option<Range<Pixels>> {
        let change = self.base_card.as_ref()?.change;
        let whole = self.placement.change(Pane::Result, change)?;
        let rows = self.placement.rows(Pane::Result, change)?;
        let at = |y| self.window_y(Pane::Result, y);
        Some(at(rows.end)..at(whole.end))
    }

    /// Says that a row shows the base text, not one of the sides.
    pub(super) fn base_tag(
        &self,
        index: usize,
        line_height: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let danger = theme.colors.status.danger.foreground;
        let scale = UiScale::current(cx);
        div()
            .h(line_height)
            .flex()
            .items_center()
            .child(
                div()
                    .id(("merge_base_tag", index))
                    .debug_selector(move || format!("merge_base_tag_{index}"))
                    .px(scale.px(6.0))
                    .rounded(px(theme.radii.control))
                    .border_1()
                    .border_color(crate::theme::with_alpha(danger, 0.6))
                    .bg(result_background(theme))
                    .font(crate::font_preferences::current_ui_font(cx))
                    .text_size(scale.ui_text(11.0))
                    .line_height(line_height - scale.px(4.0))
                    .text_color(danger)
                    .child("Base")
                    .gitcomet_tooltip(
                        theme,
                        "Nobody decided this conflict yet. The result shows its base text.".into(),
                    ),
            )
            .into_any_element()
    }

    /// Opens the card of a change, and closes it.
    pub(super) fn base_button(
        &self,
        index: usize,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let scale = UiScale::current(cx);
        let is_open = self.shows_base_of(index);
        let (style, tooltip) = if is_open {
            (ButtonStyle::Filled, "Hide the base text")
        } else {
            (
                ButtonStyle::Outlined,
                "Show what this said before it was changed",
            )
        };
        // The text of the row goes on below it.
        let background = result_background(theme);
        let over = |color| crate::theme::composite_over(background, color);
        let (hovered, opened) = (theme.hover_overlay(), control_open_background(theme));
        let hovered = over(hovered);
        Button::new(format!("merge_base_{index}"), "Base")
            .style(style)
            .open(is_open)
            .selected_bg(over(opened))
            .bg(background)
            .hover_bg(hovered)
            .no_focus()
            .tooltip(tooltip)
            .on_click(theme, cx, move |this, _, _, cx| {
                this.toggle_base_of(index, cx);
            })
            .h(height)
            .px(scale.px(6.0))
            .py(px(0.0))
            .font(crate::font_preferences::current_ui_font(cx))
            .text_size(scale.ui_text(11.0))
            .into_any_element()
    }

    /// The card, and where it goes in a row of panes that shows the result
    /// `across`.
    pub(super) fn base_card(
        &self,
        across: &Range<Pixels>,
        numbers: &Numbers,
        cx: &mut Context<Self>,
    ) -> Option<(Point<Pixels>, AnyElement)> {
        let card = self.base_card.as_ref()?;
        let change = card.change;
        let span = self.base_card_span()?;
        let sizes = &self.card_sizes;
        let edges = card_edges(across, cx);
        let theme = self.theme;
        let scale = UiScale::current(cx);
        let body = match &card.text {
            Some(text) => self.base_card_text(change, text, numbers, cx),
            None => div()
                .px(scale.px(12.0))
                .text_color(theme.colors.foreground.secondary)
                .line_height(sizes.line)
                .child("The base has nothing here"),
        };
        let element = div()
            .id("merge_base_card")
            .debug_selector(|| "merge_base_card".into())
            .w(edges.end - edges.start)
            .h(span.end - span.start - sizes.margin * 2.0)
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(theme.radii.panel))
            .border_1()
            .border_color(theme.colors.stroke.control)
            .bg(theme.colors.surface.raised)
            .shadow_sm()
            .font(crate::font_preferences::current_ui_font(cx))
            .text_size(scale.ui_text(12.0))
            .block_mouse_except_scroll()
            .on_any_mouse_down(cx.listener(|this, _, window, cx| this.card_pressed(window, cx)))
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |this, event, window, cx| {
                    this.ask_for_menu(Pane::Result, Some(change), event, window, cx);
                }),
            )
            .child(self.base_card_header(card, cx))
            .child(body.pt(text_padding(cx)).flex_1().min_h(px(0.0)));
        let origin = point(edges.start, span.start + sizes.margin);
        Some((origin, element.into_any_element()))
    }

    fn base_card_header(&self, card: &BaseCard, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let scale = UiScale::current(cx);
        let copy = card.input().cloned().map(|input| {
            let icon = svg_icon(
                "icons/copy.svg",
                theme.colors.foreground.secondary,
                scale.px(14.0),
            );
            Button::new("merge_base_card_copy", "")
                .style(ButtonStyle::Outlined)
                .start_slot(icon)
                .square(self.button_size(cx).height)
                .no_focus()
                .tooltip("Copy the base text")
                .on_click(theme, cx, move |_, _, window, cx| {
                    let text = input.read(cx).text().to_string();
                    let window = window.window_handle().window_id();
                    copy_text(window, text, CopySource::ContextMenu, "Base text", cx);
                })
                .flex_none()
        });
        let take = self.use_base_button("merge_base_card_use".into(), card.change, cx);
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(self.card_sizes.header)
            .px(scale.px(8.0))
            .gap(scale.px(6.0))
            .border_b_1()
            .border_color(theme.colors.stroke.subtle)
            .child(self.base_title(card.text.as_ref().map(|text| &text.lines), cx))
            .child(take)
            .children(copy)
    }

    /// Says that a text is the base, and which of its `lines` it has.
    pub(super) fn base_title(&self, lines: Option<&Range<usize>>, cx: &App) -> Div {
        let colors = &self.theme.colors.foreground;
        let scale = UiScale::current(cx);
        let icon = svg_icon("icons/layers.svg", colors.secondary, scale.px(14.0));
        div()
            .flex()
            .flex_1()
            .min_w(px(0.0))
            .overflow_hidden()
            .items_center()
            .gap(scale.px(6.0))
            .child(icon.flex_none())
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(colors.primary)
                    .child("Base"),
            )
            .child(
                div()
                    .debug_selector(|| "merge_base_card_lines".into())
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .text_color(colors.secondary)
                    .children(lines.map(line_numbers)),
            )
    }

    /// Puts the base of a change into the result.
    pub(super) fn use_base_button(
        &self,
        id: String,
        change: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let scale = UiScale::current(cx);
        Button::new(id, "Use base")
            .style(ButtonStyle::Outlined)
            .no_focus()
            .tooltip("Put this text into the result")
            .on_click(self.theme, cx, move |this, _, _, cx| {
                this.scrolling.leader = Some(Pane::Result);
                this.pick(change, MergeAction::TakeBase, cx);
            })
            .h(self.button_size(cx).height)
            .py(px(0.0))
            .text_size(scale.ui_text(12.0))
    }

    /// The lines of the card with their numbers.
    fn base_card_text(
        &self,
        change: usize,
        text: &Excerpt,
        numbers: &Numbers,
        cx: &mut Context<Self>,
    ) -> Div {
        let line_height = self.line_height(cx);
        let column = {
            let (input, scroll) = (text.input.clone(), text.scroll.clone());
            let (first, count) = (text.lines.start, text.lines.len());
            let shape = numbers.clone();
            canvas(
                |_, _, _| (),
                move |bounds, (), window, cx| {
                    let lines = input.read(cx).line_geometry(window);
                    let top = scroll.offset().y;
                    let view = -top..bounds.size.height - top;
                    let origin = point(bounds.left(), bounds.top() + top);
                    let shaped = shape.shape(&lines, count, first, &view, origin, window, cx);
                    window.with_content_mask(Some(super::paint::clip_to(bounds)), |window| {
                        paint_numbers(shaped, line_height, window, cx);
                    });
                },
            )
            .flex_none()
            .w(numbers.width)
            .h_full()
        };
        self.excerpt_area(
            (change, MergeInput::Base),
            text,
            "merge_base_card_text".into(),
            column,
            numbers.width,
            self.strip(),
            numbers,
            cx,
        )
    }
}
