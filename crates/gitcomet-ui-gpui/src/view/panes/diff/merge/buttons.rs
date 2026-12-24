//! The buttons beside the changes, and what stands on their rows.

use super::layout::PaneRow;
use super::paint::{Numbers, clip_to};
use super::pane::GapKind;
use super::{MergeView, Pane};
use crate::kit::interaction::{ControlActivation, ControlInteractionExt as _};
use crate::view::components::{Button, ButtonStyle};
use crate::view::conflict_resolver::document::{
    ChangeDecision, ChangeOrigin, MergeAction, MergeChange, MergeSide, SideState,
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

fn side_id(side: MergeSide) -> &'static str {
    match side {
        MergeSide::Local => "local",
        MergeSide::Remote => "remote",
    }
}

/// The arrow that points from a side to the result.
pub(super) fn arrow_icon(side: MergeSide) -> &'static str {
    match side {
        MergeSide::Local => "icons/chevrons_right.svg",
        MergeSide::Remote => "icons/chevrons_left.svg",
    }
}

/// Something drawn on top of the texts, and where in the window.
type Placed = (Point<Pixels>, AnyElement);

/// What is drawn on top of a row of panes.
pub(super) struct RowOverlay {
    frame: Bounds<Pixels>,
    elements: Vec<AnyElement>,
}

impl RowOverlay {
    pub(super) fn paint(self, window: &mut Window, cx: &mut App) {
        window.with_content_mask(Some(clip_to(self.frame)), |window| {
            for mut element in self.elements {
                element.paint(window, cx);
            }
        });
    }
}

/// What the button that takes a side does.
pub(super) fn take_tooltip(
    side: MergeSide,
    change: &MergeChange,
    decision: &ChangeDecision,
) -> SharedString {
    let name = side_name(side);
    let other = side_name(side.other());
    if !change.is_conflict() {
        return format!("Use the change from {name}").into();
    }
    if decision.side(side.other()) == SideState::Applied {
        return format!("Add {name} below {other}").into();
    }
    let key = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };
    format!("Use {name}. {key}+click to leave out {other} too").into()
}

/// What the button that takes back a decision does, and how it came about.
fn undo_tooltip(side: MergeSide, change: &MergeChange, decision: &ChangeDecision) -> SharedString {
    let name = side_name(side);
    let done = if let Some(rule) = decision.rule {
        format!("Resolved automatically: {}.", rule.description())
    } else if decision.edited {
        "Edited by hand.".to_string()
    } else if decision.side(side) == SideState::Ignored {
        format!("{name} is left out.")
    } else {
        match change.origin {
            ChangeOrigin::Conflict => format!("{name} is used."),
            ChangeOrigin::Both => "Both sides made this change.".to_string(),
            ChangeOrigin::Local | ChangeOrigin::Remote => {
                format!("Only {name} changed this.")
            }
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
    /// Lay out what belongs on top of the texts, for the changes in view.
    pub(super) fn prepaint_overlay(
        &mut self,
        numbers: &Numbers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<RowOverlay> {
        let rows = self.pane_rows().iter();
        rows.map(|row| {
            let frame = self.row_frame(row, numbers);
            let mut placed = Vec::new();
            for beside in row.panes.windows(2) {
                self.gutter_buttons(
                    beside[0],
                    beside[1],
                    frame,
                    numbers,
                    window,
                    cx,
                    &mut placed,
                );
            }
            self.result_labels(row, frame, numbers, window, cx, &mut placed);
            let elements = window.with_content_mask(Some(clip_to(frame)), |window| {
                let prepaint = |(origin, mut element): Placed| {
                    element.prepaint_as_root(origin, AvailableSpace::min_size(), window, cx);
                    element
                };
                placed.into_iter().map(prepaint).collect()
            });
            RowOverlay { frame, elements }
        })
        .collect()
    }

    /// How large a button beside a change is: never taller than a line, so
    /// those of neighbouring lines do not touch.
    fn gutter_button_size(&self, cx: &App) -> gpui::Size<Pixels> {
        let scale = crate::ui_scale::UiScale::current(cx);
        size(
            scale.row_height(24.0, 28.0),
            self.line_height(cx).min(scale.row_height(22.0, 26.0)),
        )
    }

    /// The buttons between two panes, when one of them is the result.
    fn gutter_buttons(
        &self,
        left: Pane,
        right: Pane,
        frame: Bounds<Pixels>,
        numbers: &Numbers,
        window: &mut Window,
        cx: &mut Context<Self>,
        placed: &mut Vec<Placed>,
    ) {
        let (side, pane) = match (left, right) {
            (Pane::Local, Pane::Result) => (MergeSide::Local, left),
            (Pane::Result, Pane::Remote) => (MergeSide::Remote, right),
            _ => return,
        };
        let Some(document) = self.document.clone() else {
            return;
        };
        let edges = |pane: Pane| self.panes[pane.index()].scroll.bounds();
        let gutter = edges(left).right()..edges(right).left() - numbers.width;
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
            if !change.origin.includes(side) {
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

            let mut row = self.change_buttons(side, index, change, decision, cx);
            let content = row.layout_as_root(AvailableSpace::min_size(), window, cx);
            let space = gutter.end - gutter.start;
            let whole = button.width * 2.0 + px(4.0);
            let margin = ((space - whole) / 2.0).max(px(0.0));
            // What belongs to one side only stands next to that side.
            let x = match side {
                MergeSide::Local => gutter.start + margin,
                MergeSide::Remote => gutter.end - margin - content.width,
            };
            placed.push((point(x, y), row));
        }
    }

    fn change_buttons(
        &self,
        side: MergeSide,
        index: usize,
        change: &MergeChange,
        decision: ChangeDecision,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let row = div().flex().items_center().gap(px(4.0));
        if decision.edited || decision.side(side) != SideState::Open {
            let undo = self
                .gutter_button("undo", side, index, "icons/undo.svg", cx)
                .style(ButtonStyle::Transparent)
                .tooltip(undo_tooltip(side, change, &decision));
            return row
                .child(self.sized(
                    undo.on_click(theme, cx, move |this, _, _, cx| {
                        this.act_beside(side, index, MergeAction::Undo(side), cx);
                    }),
                    cx,
                ))
                .into_any_element();
        }

        let is_conflict = change.is_conflict();
        let ignore = self
            .gutter_button("ignore", side, index, "icons/generic_close.svg", cx)
            .style(ButtonStyle::Outlined)
            .bg(theme.colors.surface.canvas)
            .tooltip(format!("Leave out {}", side_name(side)));
        let ignore = self.sized(
            ignore.on_click(theme, cx, move |this, _, _, cx| {
                this.act_beside(side, index, MergeAction::Ignore(side), cx);
            }),
            cx,
        );
        let take = self
            .gutter_button("take", side, index, arrow_icon(side), cx)
            .style(ButtonStyle::Filled)
            .bg(theme.colors.accent.solid)
            .hover_bg(crate::theme::composite_over(
                theme.colors.accent.solid,
                theme.hover_overlay(),
            ))
            .tooltip(take_tooltip(side, change, &decision));
        let take = self.sized(
            take.on_click(theme, cx, move |this, event: &ClickEvent, _, cx| {
                let action = if is_conflict && event.modifiers().secondary() {
                    MergeAction::TakeOnly(side)
                } else {
                    MergeAction::Take(side)
                };
                this.act_beside(side, index, action, cx);
            }),
            cx,
        );
        match side {
            MergeSide::Local => row.child(ignore).child(take),
            MergeSide::Remote => row.child(take).child(ignore),
        }
        .into_any_element()
    }

    fn gutter_button(
        &self,
        verb: &str,
        side: MergeSide,
        index: usize,
        icon: &'static str,
        cx: &App,
    ) -> Button {
        let scale = crate::ui_scale::UiScale::current(cx);
        let color = match verb {
            "take" => self.theme.colors.accent.on_solid,
            "undo" => self.theme.colors.foreground.secondary,
            _ => self.theme.colors.foreground.primary,
        };
        Button::new(format!("merge_{verb}_{}_{index}", side_id(side)), "")
            .start_slot(svg_icon(icon, color, scale.px(14.0)))
            .square(self.gutter_button_size(cx).height)
            .no_focus()
    }

    fn sized(&self, button: Stateful<Div>, cx: &App) -> Stateful<Div> {
        let size = self.gutter_button_size(cx);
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

    /// What the rows of the result say about the base: the tag of every
    /// undecided conflict and the rows that stand for one without text, the
    /// button of the change people are at, and the card it opens.
    fn result_labels(
        &self,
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
        let line_height = self.line_height(cx);
        for index in self.placement.changes_in(pane, &self.text_in_view(pane)) {
            let (Some(decision), Some(rows)) =
                (document.decision(index), self.placement.rows(pane, index))
            else {
                continue;
            };
            let (top, bottom) = (
                self.window_y(pane, rows.start),
                self.window_y(pane, rows.end),
            );
            let used = decision.applied().next();
            let gap = self.panes[pane.index()].gap(index, GapKind::EmptyConflict);
            if gap.is_some() {
                let row = self.empty_row(index, used, bounds.size.width, line_height, cx);
                placed.push((point(bounds.left(), top), row));
                continue;
            }
            let mut label = if document.is_open_conflict(index) && used.is_none() {
                self.base_tag(index, line_height, cx)
            } else if self.has_base_button(index, cx) {
                self.base_button(index, self.gutter_button_size(cx).height, cx)
            } else {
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
            placed.push((point(bounds.right() - size.width - px(8.0), y), label));
        }
        let across = bounds.left() - numbers.width..bounds.right();
        placed.extend(self.base_card(across, numbers, cx));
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
