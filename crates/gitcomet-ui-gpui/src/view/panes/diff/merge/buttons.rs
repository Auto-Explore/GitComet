//! The buttons beside the changes, and what stands on their rows.

use super::layout::{MergeLayout, PaneRow};
use super::paint::{LINE_WIDTH, Numbers, clip_to, result_background};
use super::pane::GapKind;
use super::{MergeView, Pane};
use crate::kit::interaction::{ControlActivation, ControlInteractionExt as _};
use crate::view::components::{Button, ButtonStyle};
use crate::view::conflict_resolver::document::{
    ChangeDecision, ChangeOrigin, MergeAction, MergeChange, MergeDocument, MergeSide, SideState,
};
use crate::view::icons::svg_icon;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ClickEvent, Context, Div, Pixels, Point, SharedString,
    Stateful, Window, div, point, px, size,
};

pub(super) fn side_name(side: MergeSide) -> &'static str {
    match side {
        MergeSide::Local => "Local",
        MergeSide::Remote => "Remote",
    }
}

pub(super) fn side_id(side: MergeSide) -> &'static str {
    match side {
        MergeSide::Local => "local",
        MergeSide::Remote => "remote",
    }
}

/// The space between the buttons of a change.
const BUTTON_GAP: Pixels = px(4.0);
/// The space between them and the end of the rows they are on.
const BUTTON_MARGIN: Pixels = px(8.0);
/// The room for the tag or the button of the base on a row of the result.
const BASE_WIDTH: f32 = 44.0;

/// Something drawn on top of the texts, and where in the window.
pub(super) type Placed = (Point<Pixels>, AnyElement);

/// What is drawn on top of the panes, or of a row of them.
pub(super) struct RowOverlay {
    frame: Bounds<Pixels>,
    elements: Vec<AnyElement>,
}

impl RowOverlay {
    fn new(frame: Bounds<Pixels>, placed: Vec<Placed>, window: &mut Window, cx: &mut App) -> Self {
        let elements = window.with_content_mask(Some(clip_to(frame)), |window| {
            let prepaint = |(origin, mut element): Placed| {
                element.prepaint_as_root(origin, AvailableSpace::min_size(), window, cx);
                element
            };
            placed.into_iter().map(prepaint).collect()
        });
        Self { frame, elements }
    }

    pub(super) fn paint(self, window: &mut Window, cx: &mut App) {
        window.with_content_mask(Some(clip_to(self.frame)), |window| {
            for mut element in self.elements {
                element.paint(window, cx);
            }
        });
    }
}

/// What the button that takes a side does, beside the text or `on_card`.
pub(super) fn take_tooltip(
    side: MergeSide,
    change: &MergeChange,
    decision: &ChangeDecision,
    on_card: bool,
) -> SharedString {
    let name = side_name(side);
    let other = side_name(side.other());
    if !change.is_conflict() {
        return format!("Use the change from {name}").into();
    }
    if decision.side(side.other()) == SideState::Applied {
        return format!("Add {name} below {other}").into();
    }
    if on_card {
        return format!("Use {name} and leave out {other}").into();
    }
    let key = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };
    format!("Use {name}. {key}+click to leave out {other} too").into()
}

/// What the button that takes back the decision about a side does, or about a
/// whole change, and how it came about.
fn undo_tooltip(
    side: Option<MergeSide>,
    change: &MergeChange,
    decision: &ChangeDecision,
) -> SharedString {
    let applied: Vec<_> = decision
        .applied()
        .filter(|&applied| side.is_none_or(|side| side == applied))
        .collect();
    let done = if let Some(rule) = decision.rule {
        format!("Resolved automatically: {}.", rule.description())
    } else if decision.edited {
        "Edited by hand.".to_string()
    } else {
        match (applied.as_slice(), change.origin) {
            ([], origin) => match side.or(origin.only_side()) {
                Some(side) => format!("{} is left out.", side_name(side)),
                None => "Neither side is used.".to_string(),
            },
            (_, ChangeOrigin::Both) => "Both sides made this change.".to_string(),
            ([side], ChangeOrigin::Conflict) => format!("{} is used.", side_name(*side)),
            (_, ChangeOrigin::Conflict) => "Both sides are used.".to_string(),
            ([side, ..], _) => format!("Only {} changed this.", side_name(*side)),
        }
    };
    let undone = if decision.edited {
        "Undo to go back to the base text"
    } else {
        "Undo"
    };
    format!("{done} {undone}").into()
}

impl MergeView {
    /// The arrow that points from a side to the result.
    pub(super) fn arrow_icon(&self, side: MergeSide) -> &'static str {
        match (self.layout(), side) {
            (MergeLayout::Columns, MergeSide::Local) => "icons/chevrons_right.svg",
            (MergeLayout::Columns, MergeSide::Remote) => "icons/chevrons_left.svg",
            (MergeLayout::Stacked | MergeLayout::Cards, _) => "icons/chevrons_down.svg",
        }
    }

    /// Lay out what belongs on top of the texts in `body`: the borders, and what
    /// there is for the changes in view.
    pub(super) fn prepaint_overlay(
        &mut self,
        body: Bounds<Pixels>,
        numbers: &Numbers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<RowOverlay> {
        let strips = self.border_strips(numbers, cx);
        let mut overlays = vec![RowOverlay::new(body, strips, window, cx)];
        let rows = self.pane_rows().iter();
        overlays.extend(rows.map(|row| {
            let frame = self.row_frame(row, numbers);
            let mut placed = Vec::new();
            for side in [MergeSide::Local, MergeSide::Remote] {
                self.side_buttons(side, row, frame, numbers, window, cx, &mut placed);
            }
            self.result_labels(row, frame, numbers, window, cx, &mut placed);
            placed.extend(self.blame_labels(row, numbers, cx));
            placed.extend(self.fold_rows(row, numbers, cx));
            RowOverlay::new(frame, placed, window, cx)
        }));
        overlays
    }

    /// How large a button beside a change is: never taller than a line, so
    /// those of neighbouring lines do not touch. On the rows it leaves the
    /// lines around a change to see.
    fn gutter_button_size(&self, cx: &App) -> gpui::Size<Pixels> {
        let button = self.button_size(cx);
        let room = match self.layout() {
            MergeLayout::Columns => self.line_height(cx),
            MergeLayout::Stacked | MergeLayout::Cards => self.line_height(cx) - LINE_WIDTH * 2.0,
        };
        size(button.width, button.height.min(room))
    }

    /// How large a button without a label is where it has the room.
    pub(super) fn button_size(&self, cx: &App) -> gpui::Size<Pixels> {
        let scale = crate::ui_scale::UiScale::current(cx);
        size(scale.row_height(24.0, 28.0), scale.row_height(22.0, 26.0))
    }

    /// The room that the buttons of a side take at the end of its rows.
    pub(super) fn buttons_width(&self, cx: &App) -> Pixels {
        self.button_size(cx).width * 2.0 + BUTTON_GAP + BUTTON_MARGIN * 2.0
    }

    /// The room that wrapped lines leave at their end for what stands on the
    /// texts there. All of a row leave the same, so that a line wraps in the
    /// same place in each of them.
    pub(super) fn wrap_margin(&self, row: &PaneRow, cx: &App) -> Pixels {
        if row.panes.contains(&Pane::Result) {
            let undo = match self.layout() {
                MergeLayout::Cards => self.button_size(cx).width + BUTTON_GAP,
                MergeLayout::Columns | MergeLayout::Stacked => px(0.0),
            };
            crate::ui_scale::UiScale::current(cx).px(BASE_WIDTH) + undo + BUTTON_MARGIN
        } else if row.panes.contains(&Pane::Local) {
            self.buttons_width(cx)
        } else {
            px(0.0)
        }
    }

    /// Where the buttons of a side start that are `width` wide together: next
    /// to the side in the gutter, or else at the right end of its rows.
    fn buttons_left(
        &self,
        side: MergeSide,
        row: &PaneRow,
        numbers: &Numbers,
        width: Pixels,
        cx: &App,
    ) -> Pixels {
        let edges = |pane: Pane| self.panes[pane.index()].scroll.bounds();
        let own = edges(Pane::of_side(side));
        if !row.is_joined {
            return own.right() - BUTTON_MARGIN - width;
        }
        let result = edges(Pane::Result);
        let gutter = match side {
            MergeSide::Local => own.right()..result.left() - numbers.margin(Pane::Result),
            MergeSide::Remote => result.right()..own.left() - numbers.margin(Pane::Remote),
        };
        let both = self.button_size(cx).width * 2.0 + BUTTON_GAP;
        let margin = ((gutter.end - gutter.start - both) / 2.0).max(px(0.0));
        match side {
            MergeSide::Local => gutter.start + margin,
            MergeSide::Remote => gutter.end - margin - width,
        }
    }

    /// The buttons of a side, if this row has its pane.
    fn side_buttons(
        &self,
        side: MergeSide,
        row: &PaneRow,
        frame: Bounds<Pixels>,
        numbers: &Numbers,
        window: &mut Window,
        cx: &mut Context<Self>,
        placed: &mut Vec<Placed>,
    ) {
        let pane = Pane::of_side(side);
        let Some(document) = self.document.clone().filter(|_| row.panes.contains(&pane)) else {
            return;
        };
        let button = self.gutter_button_size(cx);
        let view = self.text_in_view(pane);
        // Two changes can stand so close that their buttons would overlap.
        let mut free = Pixels::MIN;
        for index in self.placement.changes_in(pane, &view) {
            let (Some(change), Some(decision), Some(span)) = (
                document.change(index),
                document.decision(index),
                self.placement.change(pane, index),
            ) else {
                continue;
            };
            if !change.origin.includes(side) || !self.is_marked(index) {
                continue;
            }
            let (top, bottom) = (
                self.window_y(pane, span.start),
                self.window_y(pane, span.end),
            );
            let y = if span.is_empty() {
                top - button.height / 2.0
            } else {
                let first_line = top + (self.line_height(cx) - button.height) / 2.0;
                // Stay in view for as long as the change does.
                first_line
                    .max(frame.top())
                    .min((bottom - button.height).max(first_line))
            };
            let y = y.max(free);
            free = y + button.height;

            let mut buttons = self.change_buttons(side, index, change, decision, cx);
            let content = buttons.layout_as_root(AvailableSpace::min_size(), window, cx);
            let x = self.buttons_left(side, row, numbers, content.width, cx);
            placed.push((point(x, y), buttons));
        }
    }

    /// What can be done with a side of a change: in the space beside the texts,
    /// or on a card.
    pub(super) fn change_buttons(
        &self,
        side: MergeSide,
        index: usize,
        change: &MergeChange,
        decision: ChangeDecision,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let row = div().flex().items_center().gap(BUTTON_GAP);
        if decision.edited || decision.side(side) != SideState::Open {
            let undo = self.undo_button(
                format!("merge_undo_{}_{index}", side_id(side)),
                undo_tooltip(Some(side), change, &decision),
                cx,
            );
            return row
                .child(self.sized(
                    undo.on_click(theme, cx, move |this, _, _, cx| {
                        this.act_beside(side, index, MergeAction::Undo(side), cx);
                    }),
                    cx,
                ))
                .into_any_element();
        }

        let id = format!("merge_ignore_{}_{index}", side_id(side));
        let color = theme.colors.foreground.primary;
        let ignore = self
            .icon_button(id, "icons/generic_close.svg", color, cx)
            .style(ButtonStyle::Outlined)
            .bg(theme.colors.surface.canvas)
            .tooltip(format!("Leave out {}", side_name(side)));
        let ignore = self.sized(
            ignore.on_click(theme, cx, move |this, _, _, cx| {
                this.act_beside(side, index, MergeAction::Ignore(side), cx);
            }),
            cx,
        );
        let take = self.take_button(side, index, change, decision, cx);
        // The arrow is on the side of the result.
        if self.layout() == MergeLayout::Columns && side == MergeSide::Local {
            row.child(ignore).child(take).into_any_element()
        } else {
            row.child(take).child(ignore).into_any_element()
        }
    }

    /// Puts a side into the result. An arrow leaves the other side of a
    /// conflict to be decided. A card has another button for both, so there
    /// this one decides the conflict.
    fn take_button(
        &self,
        side: MergeSide,
        index: usize,
        change: &MergeChange,
        decision: ChangeDecision,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let solid = theme.colors.accent.solid;
        let on_card = self.layout() == MergeLayout::Cards;
        let is_added = decision.side(side.other()) == SideState::Applied;
        let is_conflict = change.is_conflict();
        let id = format!("merge_take_{}_{index}", side_id(side));
        let color = theme.colors.accent.on_solid;
        let button = if on_card {
            let label = if is_added { "Add" } else { "Use" };
            Button::new(id, label).text_color(color).no_focus()
        } else {
            self.icon_button(id, self.arrow_icon(side), color, cx)
        };
        let button = button
            .style(ButtonStyle::Filled)
            .bg(solid)
            .hover_bg(crate::theme::composite_over(solid, theme.hover_overlay()))
            .tooltip(take_tooltip(side, change, &decision, on_card))
            .on_click(theme, cx, move |this, event: &ClickEvent, _, cx| {
                let alone = if on_card {
                    !is_added
                } else {
                    event.modifiers().secondary()
                };
                let action = if is_conflict && alone {
                    MergeAction::TakeOnly(side)
                } else {
                    MergeAction::Take(side)
                };
                this.act_beside(side, index, action, cx);
            });
        if on_card {
            let scale = crate::ui_scale::UiScale::current(cx);
            return button
                .h(self.button_size(cx).height)
                .py(px(0.0))
                .text_size(scale.ui_text(12.0));
        }
        self.sized(button, cx)
    }

    /// Takes a decision back.
    fn undo_button(&self, id: String, tooltip: SharedString, cx: &App) -> Button {
        let theme = self.theme;
        let button = self
            .icon_button(id, "icons/undo.svg", theme.colors.foreground.secondary, cx)
            .style(ButtonStyle::Transparent)
            .tooltip(tooltip);
        // A text behind it has to stay out of it.
        let background = match self.layout() {
            MergeLayout::Columns => return button,
            MergeLayout::Stacked => theme.colors.editor.background,
            MergeLayout::Cards => result_background(theme),
        };
        let hovered = crate::theme::composite_over(background, theme.hover_overlay());
        button.bg(background).hover_bg(hovered)
    }

    fn icon_button(&self, id: String, icon: &'static str, color: gpui::Rgba, cx: &App) -> Button {
        let scale = crate::ui_scale::UiScale::current(cx);
        Button::new(id, "")
            .start_slot(svg_icon(icon, color, scale.px(14.0)))
            .square(self.gutter_button_size(cx).height)
            .no_focus()
    }

    fn sized(&self, button: Stateful<Div>, cx: &App) -> Stateful<Div> {
        let size = match self.layout() {
            MergeLayout::Cards => self.button_size(cx),
            MergeLayout::Columns | MergeLayout::Stacked => self.gutter_button_size(cx),
        };
        button.w(size.width).h(size.height)
    }

    /// A button in the gutter of `side` was pressed. That side stays where it
    /// is, under the pointer, and the others move.
    fn act_beside(
        &mut self,
        side: MergeSide,
        index: usize,
        action: MergeAction,
        cx: &mut Context<Self>,
    ) {
        self.scrolling.leader = Some(Pane::of_side(side));
        self.pick(index, action, cx);
    }

    /// What stands on the rows of the result: the cards, the tag of every
    /// undecided conflict and the rows that stand for one without text, the
    /// buttons of a decided change, and the card with its base.
    fn result_labels(
        &mut self,
        row: &PaneRow,
        frame: Bounds<Pixels>,
        numbers: &Numbers,
        window: &mut Window,
        cx: &mut Context<Self>,
        placed: &mut Vec<Placed>,
    ) {
        let pane = Pane::Result;
        let Some(document) = self.document.clone().filter(|_| row.panes.contains(&pane)) else {
            return;
        };
        let bounds = self.panes[pane.index()].scroll.bounds();
        let across = bounds.left() - numbers.width..bounds.right();
        let line_height = self.line_height(cx);
        let changes = self.placement.changes_in(pane, &self.text_in_view(pane));
        self.prepare_excerpts(changes.clone(), window, cx);
        self.note_commits();
        for index in changes {
            if self.is_card(index) {
                placed.extend(self.card(index, &across, numbers, cx));
                continue;
            }
            if !self.is_marked(index) {
                continue;
            }
            let (Some(decision), Some(rows)) =
                (document.decision(index), self.placement.rows(pane, index))
            else {
                continue;
            };
            let (top, bottom) = (
                self.window_y(pane, rows.start),
                self.window_y(pane, rows.end),
            );
            let gap = self.panes[pane.index()].gap(index, GapKind::EmptyConflict);
            if gap.is_some() {
                let used = decision.applied().next();
                let row = self.empty_row(index, used, bounds.size.width, line_height, cx);
                placed.push((point(bounds.left(), top), row));
                continue;
            }
            let Some(mut label) = self.result_label(index, &document, decision, cx) else {
                continue;
            };
            let size = label.layout_as_root(AvailableSpace::min_size(), window, cx);
            let y = if rows.is_empty() && self.shows_base_of(index) {
                top - size.height
            } else if rows.is_empty() {
                top - size.height / 2.0
            } else {
                let first_line = top + (line_height - size.height) / 2.0;
                first_line
                    .max(frame.top())
                    .min((bottom - size.height).max(first_line))
            };
            let x = bounds.right() - size.width - BUTTON_MARGIN;
            placed.push((point(x, y), label));
        }
        placed.extend(self.base_card(&across, numbers, cx));
    }

    /// What stands at the end of the first row of a change in the result.
    fn result_label(
        &self,
        index: usize,
        document: &MergeDocument,
        decision: ChangeDecision,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if document.is_open_conflict(index) && decision.applied().next().is_none() {
            return Some(self.base_tag(index, self.line_height(cx), cx));
        }
        let base = self
            .has_base_button(index, cx)
            .then(|| self.base_button(index, self.gutter_button_size(cx).height, cx));
        // With one column no side has a button that takes the decision back.
        let undo = (self.layout() == MergeLayout::Cards).then(|| {
            let tooltip = undo_tooltip(None, document.change(index)?, &decision);
            let button = self.undo_button(format!("merge_undo_{index}"), tooltip, cx);
            let size = self.gutter_button_size(cx);
            let undo = button.on_click(self.theme, cx, move |this, _, _, cx| {
                this.pick(index, MergeAction::Reopen, cx);
            });
            Some(undo.w(size.width).h(size.height))
        });
        let undo = undo.flatten();
        if base.is_none() && undo.is_none() {
            return None;
        }
        let row = div().flex().items_center().gap(BUTTON_GAP);
        Some(row.children(base).children(undo).into_any_element())
    }

    /// Whether a change offers to show its base. Only the one people are at
    /// does, since the button is on top of the text.
    fn has_base_button(&self, index: usize, cx: &App) -> bool {
        let is_there = self.selected == Some(index) || self.hovered == Some(index);
        self.shows_base_of(index) || is_there && self.base_unavailable(index, cx).is_none()
    }

    /// The row in place of an open conflict that has no text, because the base
    /// has none or the side that is `used`. A click puts the caret there.
    fn empty_row(
        &self,
        index: usize,
        used: Option<MergeSide>,
        width: Pixels,
        line_height: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = crate::ui_scale::UiScale::current(cx);
        let reason: SharedString = match used {
            Some(side) => format!("{} has nothing here", side_name(side)).into(),
            None if self.has_base() => "The base has nothing here".into(),
            None => "There is no base version".into(),
        };
        div()
            .id(("merge_empty_conflict", index))
            .debug_selector(move || format!("merge_empty_conflict_{index}"))
            .w(width)
            .h(line_height)
            .px(scale.px(8.0))
            .flex()
            .items_center()
            .cursor_text()
            .font(crate::font_preferences::current_ui_font(cx))
            .text_size(scale.ui_text(12.0))
            .text_color(self.theme.colors.foreground.secondary)
            .child(reason)
            .on_activate(
                false,
                ControlActivation::PreserveFocus,
                cx.listener(move |this, _, window, cx| {
                    this.write_into_empty_conflict(index, window, cx);
                }),
            )
            .into_any_element()
    }
}
