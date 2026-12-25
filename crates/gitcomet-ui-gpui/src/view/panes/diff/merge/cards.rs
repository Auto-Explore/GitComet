//! The layout with one column. What needs a decision is a card there, in place
//! of its lines in the result: the texts to choose from, each with its buttons.

use super::buttons::side_name;
use super::excerpt::Excerpt;
use super::layout::MergeLayout;
use super::outline::change_name;
use super::paint::{LINE_WIDTH, Numbers};
use super::render::map_width;
use super::tones::Tone;
use super::{BOTH_EDITS, MergeEvent, MergeView, NO_BASE, Pane};
use crate::ui_scale::UiScale;
use crate::view::components::{Button, ButtonStyle, Scrollbar};
use crate::view::conflict_resolver::document::{
    ChangeDecision, ChangeOrigin, MergeAction, MergeChange, MergeInput, MergeSide, SideState,
};
use crate::view::icons::svg_icon;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, MouseButton, MouseDownEvent, Pixels, Point, Window, div, point,
    px,
};
use std::ops::Range;

/// How many lines a card shows of one text. More are scrolled inside it.
const MOST_LINES: usize = 12;
/// The space between a card and the edges of the result.
const INSET: f32 = 12.0;
/// How many excerpts are kept, with those of cards that are out of view.
const KEPT_EXCERPTS: usize = 48;

/// What the cards are made of, for one width, font size and density.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct CardSizes {
    /// The space above a card, and below it.
    pub(super) margin: Pixels,
    /// The row that names the change.
    title: Pixels,
    /// The row above a text: whose it is, and its buttons.
    pub(super) header: Pixels,
    /// The row with the buttons that are about the whole change.
    actions: Pixels,
    pub(super) line: Pixels,
    font_size: Pixels,
    /// The space for a line on the card of a change. A longer one needs a
    /// scrollbar.
    line_width: Pixels,
}

impl CardSizes {
    /// The height of a text with `count` lines, as much of it as is shown.
    /// Without any there is a row that says so.
    pub(super) fn lines(&self, count: usize) -> Pixels {
        self.line * count.clamp(1, MOST_LINES) as f32
    }
}

/// Where a card starts and ends in a row of panes that shows the result
/// `across`.
pub(super) fn card_edges(across: &Range<Pixels>, cx: &App) -> Range<Pixels> {
    let inset = UiScale::current(cx).px(INSET);
    across.start + inset..across.end - inset
}

/// The space at the left of a line on a card, so that it starts where the
/// lines of the result do.
fn text_left(numbers: &Numbers, cx: &App) -> Pixels {
    let scale = UiScale::current(cx);
    (numbers.width - scale.px(INSET) - LINE_WIDTH).max(scale.px(12.0))
}

fn input_id(input: MergeInput) -> &'static str {
    match input {
        MergeInput::Base => "base",
        MergeInput::Local => "local",
        MergeInput::Remote => "remote",
    }
}

fn input_name(input: MergeInput) -> &'static str {
    match input {
        MergeInput::Base => "The base",
        MergeInput::Local => side_name(MergeSide::Local),
        MergeInput::Remote => side_name(MergeSide::Remote),
    }
}

/// The side a text comes from. `None` for the base.
fn side_of(input: MergeInput) -> Option<MergeSide> {
    MergeSide::ALL
        .into_iter()
        .find(|&side| MergeInput::from(side) == input)
}

impl MergeView {
    pub(super) fn measure_cards(&self, window: &Window, cx: &mut App) -> CardSizes {
        let scale = UiScale::current(cx);
        // In the other layouts no card depends on the width.
        let width = match self.display {
            Some(display) if self.layout() == MergeLayout::Cards => {
                let numbers = self.numbers(cx);
                let edges = card_edges(&(px(0.0)..display.width - map_width(cx)), cx);
                let left = text_left(&numbers, cx);
                edges.end - edges.start - LINE_WIDTH * 2.0 - left
            }
            _ => px(0.0),
        };
        CardSizes {
            margin: scale.px(6.0),
            title: scale.row_height(30.0, 34.0),
            header: scale.row_height(32.0, 36.0),
            actions: scale.row_height(38.0, 44.0),
            line: self.line_height(cx),
            font_size: crate::appearance::editor_size(window, cx),
            line_width: width,
        }
    }

    /// Whether a change is shown as a card, because it needs a decision.
    pub(super) fn is_card(&self, change: usize) -> bool {
        let document = self.document.as_ref();
        self.layout() == MergeLayout::Cards
            && document.is_some_and(|document| document.needs_decision(change))
    }

    /// Whether a card has the base between the sides.
    pub(super) fn card_shows_base(&self, change: usize) -> bool {
        self.shows_base() != self.toggled_bases.contains(&change)
    }

    pub(super) fn toggle_base_in_card(&mut self, change: usize, cx: &mut Context<Self>) {
        if !self.has_base() {
            return;
        }
        if !self.toggled_bases.remove(&change) {
            self.toggled_bases.insert(change);
        }
        self.sync_syntax(Pane::Base, None, cx);
        self.selected = Some(change);
        self.scrolling.reveal = Some(change);
        self.lines_moved(cx);
        cx.notify();
    }

    /// The texts on the card of a change, from the top.
    fn card_texts(&self, index: usize) -> impl Iterator<Item = MergeInput> + use<> {
        let origin = self
            .document
            .as_ref()
            .and_then(|document| document.change(index))
            .map(|change| change.origin);
        let has = move |side| origin.is_some_and(|origin| origin.includes(side));
        // Both sides say the same when both made the change.
        let has_remote = has(MergeSide::Remote) && origin != Some(ChangeOrigin::Both);
        [
            (MergeInput::Local, has(MergeSide::Local)),
            (MergeInput::Base, self.card_shows_base(index)),
            (MergeInput::Remote, has_remote),
        ]
        .into_iter()
        .filter_map(|(input, is_there)| is_there.then_some(input))
    }

    /// The space for a scrollbar below some lines of a text, if they need it.
    fn scrollbar_height(&self, input: MergeInput, lines: &Range<usize>, cx: &App) -> Pixels {
        let sizes = &self.card_sizes;
        let text = self.input(Pane::of_input(input)).read(cx);
        if text.content_width_of(lines.clone(), sizes.font_size) > sizes.line_width {
            Scrollbar::gutter()
        } else {
            px(0.0)
        }
    }

    /// Where the texts on the card of a change are, measured from the top of the
    /// space that the card takes.
    fn card_text_spans(
        &self,
        index: usize,
        cx: &App,
    ) -> impl Iterator<Item = (MergeInput, Range<Pixels>)> {
        let sizes = &self.card_sizes;
        let document = self.document.as_ref();
        let change = document.and_then(|document| document.change(index));
        let mut end = sizes.margin + LINE_WIDTH + sizes.title;
        let texts = self.card_texts(index).zip(std::iter::repeat(change));
        texts.filter_map(move |(input, change)| {
            let lines = change?.lines(input);
            let start = end + sizes.header;
            end = start + sizes.lines(lines.len()) + self.scrollbar_height(input, lines, cx);
            Some((input, start..end))
        })
    }

    /// Where one text is on the card of a change.
    pub(super) fn card_text_span(
        &self,
        index: usize,
        input: MergeInput,
        cx: &App,
    ) -> Option<Range<Pixels>> {
        self.card_text_spans(index, cx)
            .find_map(|(own, span)| (own == input).then_some(span))
    }

    /// The height of the card of a change, with the space around it.
    pub(super) fn card_height(&self, index: usize, cx: &App) -> Pixels {
        let sizes = &self.card_sizes;
        let texts = self.card_text_spans(index, cx).last();
        let end = texts.map_or(px(0.0), |(_, span)| span.end);
        end + sizes.actions + LINE_WIDTH + sizes.margin
    }

    /// The lines of a change in one of the texts, in an editor of their own.
    /// `None` when it has none there.
    pub(super) fn excerpt(
        &mut self,
        input: MergeInput,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Option<&Excerpt> {
        let document = self.document.as_ref()?;
        let lines = document.change(index)?.lines(input).clone();
        let text = document.inputs().text(input)?;
        if lines.is_empty() {
            return None;
        }
        let key = (index, input);
        if !self.excerpts.contains_key(&key) {
            let excerpt = Excerpt::new(text, lines, cx);
            self.dress(&excerpt.input, cx);
            if let Some((key, colours)) = &self.panes[Pane::of_input(input).index()].colours {
                excerpt.colour(*key, colours.clone(), cx);
            }
            self.excerpts.insert(key, excerpt);
        }
        self.excerpts.get(&key)
    }

    /// Make the excerpts of the cards among `changes`, which are in view, and
    /// forget old ones.
    pub(super) fn prepare_excerpts(
        &mut self,
        changes: Range<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        for index in changes.clone() {
            if self.is_card(index) {
                for input in self.card_texts(index) {
                    self.excerpt(input, index, cx);
                }
            }
        }
        if self.excerpts.len() > KEPT_EXCERPTS {
            self.excerpts.retain(|(index, _), excerpt| {
                let focus = excerpt.input.read(cx).focus_handle();
                changes.contains(index) || focus.is_focused(window)
            });
        }
    }

    /// Forget the excerpts of changes that are no cards any more. Whoever had
    /// the keyboard in one goes on in the result.
    pub(super) fn drop_needless_excerpts(&mut self, cx: &App) {
        let mut excerpts = std::mem::take(&mut self.excerpts);
        excerpts.retain(|(index, _), excerpt| {
            let is_needed = self.is_card(*index);
            if !is_needed {
                let focus = excerpt.input.read(cx).focus_handle();
                self.left_focus.push(focus);
            }
            is_needed
        });
        self.excerpts = excerpts;
    }

    /// The card of a change, and where it goes in a row of panes that shows the
    /// result `across`.
    pub(super) fn card(
        &self,
        index: usize,
        across: &Range<Pixels>,
        numbers: &Numbers,
        cx: &mut Context<Self>,
    ) -> Option<(Point<Pixels>, AnyElement)> {
        let document = self.document.as_ref()?;
        let (change, decision) = (document.change(index)?, document.decision(index)?);
        let tone = Tone::of(document, index)?;
        let span = self.placement.change(Pane::Result, index)?;
        let theme = self.theme;
        let scale = UiScale::current(cx);
        let sizes = &self.card_sizes;
        let edges = card_edges(across, cx);
        let title = div()
            .debug_selector(move || format!("merge_card_title_{index}"))
            .flex()
            .flex_none()
            .items_center()
            .h(sizes.title)
            .px(scale.px(12.0))
            .text_color(match tone {
                Tone::Conflict => tone.line(theme),
                _ => theme.colors.foreground.primary,
            })
            .child(change_name(document, index)?);
        let mut card = div()
            .id(("merge_card", index))
            .debug_selector(move || format!("merge_card_{index}"))
            .w(edges.end - edges.start)
            .h(span.end - span.start - sizes.margin * 2.0)
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(theme.radii.panel))
            .border_1()
            .border_color(tone.line(theme))
            .bg(theme.colors.editor.background)
            .font(crate::font_preferences::current_ui_font(cx))
            .text_size(scale.ui_text(13.0))
            .block_mouse_except_scroll()
            .capture_any_mouse_down(cx.listener(move |this, _, _, cx| {
                if this.selected != Some(index) {
                    this.selected = Some(index);
                    cx.notify();
                }
            }))
            .on_any_mouse_down(cx.listener(move |this, event, window, cx| {
                this.card_pressed(index, event, window, cx);
            }))
            .child(title);
        for input in self.card_texts(index) {
            card = card
                .child(self.card_text_header(input, index, change, decision, cx))
                .child(self.card_text(input, index, change, decision, numbers, cx));
        }
        let card = card.child(self.card_actions(index, change, decision, cx));
        let top = self.window_y(Pane::Result, span.start) + sizes.margin;
        Some((point(edges.start, top), card.into_any_element()))
    }

    /// A press on a card that neither a button nor a text took.
    pub(super) fn card_pressed(
        &mut self,
        index: usize,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.keep_keyboard(window, cx);
        if event.button == MouseButton::Right {
            cx.emit(MergeEvent::Menu {
                pane: Pane::Result,
                change: Some(index),
                position: event.position,
                window: window.window_handle(),
            });
        }
        cx.stop_propagation();
    }

    /// Whose text it is, and what can be done with it.
    fn card_text_header(
        &self,
        input: MergeInput,
        index: usize,
        change: &MergeChange,
        decision: ChangeDecision,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = self.theme;
        let scale = UiScale::current(cx);
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .h(self.card_sizes.header)
            .pl(scale.px(12.0))
            .pr(scale.px(8.0))
            .gap(scale.px(6.0))
            .border_t_1()
            .border_color(theme.colors.stroke.subtle);
        let Some(side) = side_of(input) else {
            let lines = change.lines(input);
            return header
                .child(self.base_title(Some(lines).filter(|lines| !lines.is_empty()), cx))
                .child(self.use_base_button(format!("merge_use_base_{index}"), index, cx));
        };
        let title = if change.origin == ChangeOrigin::Both {
            self.branch_title("Both sides".into(), cx)
        } else {
            self.side_title(side, cx)
        };
        let state = match decision.side(side) {
            SideState::Open => None,
            SideState::Applied => Some("· used"),
            SideState::Ignored => Some("· left out"),
        };
        let secondary = theme.colors.foreground.secondary;
        header
            .child(title)
            .children(state.map(|state| div().flex_none().text_color(secondary).child(state)))
            .child(div().flex_1())
            .child(self.change_buttons(side, index, change, decision, cx))
    }

    /// The lines of one text, or the row that says there are none.
    fn card_text(
        &self,
        input: MergeInput,
        index: usize,
        change: &MergeChange,
        decision: ChangeDecision,
        numbers: &Numbers,
        cx: &App,
    ) -> Div {
        let theme = self.theme;
        let left = text_left(numbers, cx);
        let lines = change.lines(input);
        let scrollbar = self.scrollbar_height(input, lines, cx);
        let is_open = side_of(input).is_some_and(|side| decision.side(side) == SideState::Open);
        let tone = self
            .document
            .as_ref()
            .and_then(|document| Tone::of(document, index))
            .filter(|_| is_open);
        let area = match self.excerpts.get(&(index, input)) {
            Some(excerpt) => {
                let id = format!("merge_card_{}_{index}", input_id(input));
                let column = div().flex_none().w(left);
                self.excerpt_area(excerpt, id, column, left, scrollbar, numbers)
            }
            None => div()
                .flex()
                .items_center()
                .pl(left)
                .text_color(theme.colors.foreground.secondary)
                .child(format!("{} has nothing here", input_name(input))),
        };
        area.flex_none()
            .h(self.card_sizes.lines(lines.len()) + scrollbar)
            .when_some(tone, |area, tone| area.bg(tone.row(theme)))
    }

    /// What can be done with the change as a whole.
    fn card_actions(
        &self,
        index: usize,
        change: &MergeChange,
        decision: ChangeDecision,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = self.theme;
        let scale = UiScale::current(cx);
        let height = self.button_size(cx).height;
        let button = |id: String, label: &'static str| {
            Button::new(id, label)
                .style(ButtonStyle::Outlined)
                .no_focus()
        };
        let has_both = change.is_conflict()
            && MergeSide::ALL.into_iter().all(|side| {
                decision.side(side) == SideState::Open && !change.lines(side.into()).is_empty()
            });
        let both = has_both.then(|| {
            let id = format!("merge_take_both_{index}");
            let (button, action) = match self.both_edits(index) {
                Some(merged) => (
                    button(id, "Merge both edits").tooltip(BOTH_EDITS),
                    merged.clone(),
                ),
                None => (
                    button(id, "Use both").tooltip("Use Local with Remote below it"),
                    MergeAction::TakeBoth {
                        first: MergeSide::Local,
                    },
                ),
            };
            button.on_click(theme, cx, move |this, _, _, cx| {
                this.pick(index, action.clone(), cx);
            })
        });
        let shows_base = self.card_shows_base(index);
        let icon = svg_icon(
            "icons/layers.svg",
            theme.colors.foreground.secondary,
            scale.px(14.0),
        );
        let base = button(
            format!("merge_base_{index}"),
            if shows_base { "Hide base" } else { "Show base" },
        )
        .start_slot(icon)
        .disabled_when(!self.has_base(), NO_BASE)
        .tooltip("What this said before it was changed")
        .on_click(theme, cx, move |this, _, _, cx| {
            this.toggle_base_in_card(index, cx);
        });
        let compact = |button: gpui::Stateful<Div>| {
            button.h(height).py(px(0.0)).text_size(scale.ui_text(12.0))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(self.card_sizes.actions)
            .px(scale.px(8.0))
            .gap(scale.px(6.0))
            .border_t_1()
            .border_color(theme.colors.stroke.subtle)
            .children(both.map(compact))
            .child(compact(base))
    }
}
