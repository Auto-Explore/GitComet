//! What the result shows of the base: the tag of a conflict that nobody
//! decided, and for every other change a card with its base below it.

use super::excerpt::{Excerpt, without_line_end};
use super::paint::{Numbers, paint_numbers};
use super::{MergeView, Pane};
use crate::clipboard::{CopySource, copy_text};
use crate::kit::TextInput;
use crate::ui_scale::UiScale;
use crate::view::components::{Button, ButtonStyle, Scrollbar};
use crate::view::conflict_resolver::document::{MergeAction, MergeInput};
use crate::view::icons::svg_icon;
use crate::view::tooltip::GitCometTooltipExt as _;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, Entity, Pixels, Point, ScrollHandle, SharedString, canvas, div,
    point, px,
};
use std::ops::Range;

/// Why a merge has no base to look at or to use.
pub(in crate::view) const NO_BASE: &str = "This conflict has no base version.";

/// How many lines a card has at most. More are scrolled inside it.
const MOST_LINES: usize = 12;
/// The space between a card and the edges of the result.
const CARD_INSET: f32 = 12.0;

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

/// The heights a card is made of.
struct CardHeights {
    /// The space above it, and below.
    margin: Pixels,
    header: Pixels,
    body: Pixels,
}

impl CardHeights {
    /// The height of the card with the border around it.
    fn card(&self) -> Pixels {
        self.header + self.body + px(2.0)
    }
}

/// "line 4", or "lines 4–6".
fn line_numbers(lines: &Range<usize>) -> SharedString {
    match lines.len() {
        1 => format!("line {}", lines.end).into(),
        _ => format!("lines {}–{}", lines.start + 1, lines.end).into(),
    }
}

/// Whether `handle` still follows a wheel that just moved it by `delta`.
fn follows_wheel(handle: &ScrollHandle, delta: Point<Pixels>) -> bool {
    let (offset, max) = (handle.offset(), handle.max_offset());
    let moved = |offset: Pixels, delta: Pixels, max: Pixels| {
        let within = |offset: Pixels| offset.clamp(-max.max(px(0.0)), px(0.0));
        within(offset) != within(offset - delta)
    };
    moved(offset.x, delta.x, max.x) || moved(offset.y, delta.y, max.y)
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
        self.says_base(change, cx)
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

    /// Whether the card with the base of a change is open.
    pub(in crate::view) fn shows_base_of(&self, change: usize) -> bool {
        self.base_card
            .as_ref()
            .is_some_and(|card| card.change == change)
    }

    /// Open the card with the base of a change, or close it.
    pub(in crate::view) fn toggle_base_of(&mut self, change: usize, cx: &mut Context<Self>) {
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
        self.scrolling.reveal = Some(change);
        self.scrolling.reveal_card = true;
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
        if let Some(card) = self.base_card.take()
            && let Some(input) = card.input()
        {
            self.left_focus = Some(input.read(cx).focus_handle());
        }
    }

    /// Forget the card once the result says the same as it.
    pub(super) fn drop_needless_base_card(&mut self, cx: &App) {
        let change = self.base_card.as_ref().map(|card| card.change);
        if change.is_some_and(|change| self.base_unavailable(change, cx).is_some()) {
            self.drop_base_card(cx);
        }
    }

    fn base_card_heights(&self, cx: &App) -> Option<CardHeights> {
        let card = self.base_card.as_ref()?;
        let scale = UiScale::current(cx);
        let lines = card
            .text
            .as_ref()
            .map_or(1, |text| text.lines.len().min(MOST_LINES));
        Some(CardHeights {
            margin: scale.px(6.0),
            header: scale.row_height(32.0, 36.0),
            // Its scrollbar is in the space below the last line.
            body: self.line_height(cx) * lines as f32 + scale.px(4.0) + Scrollbar::gutter(),
        })
    }

    /// The height of the card with the space around it.
    pub(super) fn base_card_height(&self, cx: &App) -> Option<Pixels> {
        let heights = self.base_card_heights(cx)?;
        Some(heights.card() + heights.margin * 2.0)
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
                    .bg(theme.colors.editor.background)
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
        Button::new(format!("merge_base_{index}"), "Base")
            .style(style)
            .open(is_open)
            .bg(theme.colors.editor.background)
            .hover_bg(crate::theme::composite_over(
                theme.colors.editor.background,
                theme.hover_overlay(),
            ))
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

    /// The card, and where it goes in a row of panes that shows the result at
    /// `left` to `right`.
    pub(super) fn base_card(
        &self,
        across: Range<Pixels>,
        numbers: &Numbers,
        cx: &mut Context<Self>,
    ) -> Option<(Point<Pixels>, AnyElement)> {
        let card = self.base_card.as_ref()?;
        let span = self.base_card_span()?;
        let heights = self.base_card_heights(cx)?;
        let theme = self.theme;
        let scale = UiScale::current(cx);
        let inset = scale.px(CARD_INSET);
        let width = across.end - across.start - inset * 2.0;
        let body = match &card.text {
            Some(text) => self.base_card_text(text, numbers, cx),
            None => div()
                .px(scale.px(12.0))
                .text_color(theme.colors.foreground.secondary)
                .line_height(self.line_height(cx))
                .child("The base has nothing here"),
        };
        let element = div()
            .id("merge_base_card")
            .debug_selector(|| "merge_base_card".into())
            .w(width)
            .h(heights.card())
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
            // The result below it still scrolls, but only once the card is at
            // its end.
            .block_mouse_except_scroll()
            .when_some(card.text.as_ref(), |element, text| {
                let scroll = text.scroll.clone();
                element.on_scroll_wheel(move |event, window, cx| {
                    let delta = event.delta.pixel_delta(window.line_height());
                    if follows_wheel(&scroll, delta) {
                        cx.stop_propagation();
                    }
                })
            })
            .child(self.base_card_header(card, heights.header, cx))
            .child(body.pt(scale.px(4.0)).flex_1().min_h(px(0.0)));
        let origin = point(across.start + inset, span.start + heights.margin);
        Some((origin, element.into_any_element()))
    }

    fn base_card_header(&self, card: &BaseCard, height: Pixels, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let scale = UiScale::current(cx);
        let change = card.change;
        let secondary = theme.colors.foreground.secondary;
        let button_height = height - scale.px(8.0);
        let icon = |path| svg_icon(path, secondary, scale.px(14.0)).flex_none();
        let take = Button::new("merge_base_card_use", "Use base")
            .style(ButtonStyle::Outlined)
            .no_focus()
            .tooltip("Put this text into the result")
            .on_click(theme, cx, move |this, _, _, cx| {
                this.scrolling.leader = Some(Pane::Result);
                this.pick(change, MergeAction::TakeBase, cx);
            })
            .h(button_height)
            .py(px(0.0))
            .text_size(scale.ui_text(12.0));
        let copy = card.input().cloned().map(|input| {
            Button::new("merge_base_card_copy", "")
                .style(ButtonStyle::Outlined)
                .start_slot(icon("icons/copy.svg"))
                .square(button_height)
                .no_focus()
                .tooltip("Copy the base text")
                .on_click(theme, cx, move |_, _, window, cx| {
                    let text = input.read(cx).text().to_string();
                    let window = window.window_handle().window_id();
                    copy_text(window, text, CopySource::ContextMenu, "Base text", cx);
                })
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(height)
            .px(scale.px(8.0))
            .gap(scale.px(6.0))
            .border_b_1()
            .border_color(theme.colors.stroke.subtle)
            .child(icon("icons/layers.svg"))
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.colors.foreground.primary)
                    .child("Base"),
            )
            .child(
                div()
                    .debug_selector(|| "merge_base_card_lines".into())
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .text_color(secondary)
                    .children(card.text.as_ref().map(|text| line_numbers(&text.lines))),
            )
            .child(take)
            .children(copy)
    }

    /// The lines of the card with their numbers, and the scrollbars they need.
    fn base_card_text(&self, text: &Excerpt, numbers: &Numbers, cx: &App) -> Div {
        let theme = self.theme;
        let line_height = self.line_height(cx);
        let strip = Scrollbar::gutter();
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
        let lines = div()
            .id("merge_base_card_text")
            .debug_selector(|| "merge_base_card_text".into())
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .overflow_scroll()
            .track_scroll(&text.scroll)
            .flex()
            .flex_col()
            .items_start()
            .child(text.input.clone());
        div()
            .relative()
            .font_family(numbers.font_family())
            .flex()
            .child(column)
            .child(lines)
            .pb(strip)
            .child(Scrollbar::new("merge_base_card_scrollbar", text.scroll.clone()).render(theme))
            .child(
                div()
                    .absolute()
                    .left(numbers.width)
                    .right(strip)
                    .bottom_0()
                    .h(strip)
                    .child(
                        Scrollbar::horizontal("merge_base_card_hscrollbar", text.scroll.clone())
                            .render(theme),
                    ),
            )
    }
}
