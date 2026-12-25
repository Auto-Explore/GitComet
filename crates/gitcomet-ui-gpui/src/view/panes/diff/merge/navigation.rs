//! Which change is selected, and how to get to another one.

use super::{MergeEvent, MergeLayout, MergeView, Pane};
use crate::view::conflict_resolver::document::{MergeAction, MergeSide};
use gpui::{App, Context, MouseDownEvent, Pixels, Point, Window, px};

/// Where to go from the selected change.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum MergeStep {
    PreviousConflict,
    NextConflict,
    PreviousOpen,
    NextOpen,
    FirstChange,
    LastChange,
}

impl MergeStep {
    /// The change this step leads to. From the only conflict it leads back to
    /// that one, since it may be out of view.
    fn target(self, view: &MergeView) -> Option<usize> {
        let (document, selected) = (view.document.as_ref()?, view.selected);
        let last = document.changes().len().checked_sub(1)?;
        let own = |is_there: bool| selected.filter(|_| is_there);
        match self {
            Self::PreviousConflict => {
                let before = selected.unwrap_or(last + 1);
                document.previous_conflict(before).or_else(|| {
                    own(document.next_conflict(selected).is_none()
                        && document
                            .change(before)
                            .is_some_and(|change| change.is_conflict()))
                })
            }
            Self::NextConflict => document.next_conflict(selected).or_else(|| {
                let selected = selected?;
                own(document.previous_conflict(selected).is_none()
                    && document
                        .change(selected)
                        .is_some_and(|change| change.is_conflict()))
            }),
            Self::PreviousOpen => document
                .previous_open_conflict(selected.unwrap_or(last + 1))
                .or_else(|| {
                    own(document.open_conflict_count() == 1)
                        .filter(|&own| document.is_open_conflict(own))
                }),
            Self::NextOpen => document.next_open_conflict(selected).or_else(|| {
                own(document.open_conflict_count() == 1)
                    .filter(|&own| document.is_open_conflict(own))
            }),
            Self::FirstChange => (0..=last).find(|&index| view.is_marked(index)),
            Self::LastChange => (0..=last).rev().find(|&index| view.is_marked(index)),
        }
    }
}

impl MergeView {
    pub(in crate::view) fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub(in crate::view) fn can_step(&self, step: MergeStep) -> bool {
        step.target(self).is_some()
    }

    /// Select another change and bring it into view.
    pub(in crate::view) fn step(&mut self, step: MergeStep, cx: &mut Context<Self>) {
        if let Some(target) = step.target(self) {
            self.show_change(target, cx);
        }
    }

    pub(in crate::view) fn show_change(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = Some(index);
        self.scrolling.aim.reveal = Some(index);
        // Whoever types goes on there.
        self.put_caret_at_selected(cx);
        cx.notify();
    }

    /// Put the caret of the result where the selected change starts.
    pub(super) fn put_caret_at_selected(&mut self, cx: &mut Context<Self>) {
        let document = self.document.as_ref().zip(self.selected);
        let Some(range) = document.and_then(|(document, index)| document.result_range(index))
        else {
            return;
        };
        self.put_caret_at(range.start, cx);
    }

    /// Put the caret of the result to a byte of it.
    pub(super) fn put_caret_at(&mut self, offset: usize, cx: &mut Context<Self>) {
        let input = self.input(Pane::Result).clone();
        self.caret = input.update(cx, |input, cx| {
            input.set_caret(offset, cx);
            // Beside its card, when it has one.
            input.cursor_offset()
        });
    }

    /// Select the change that the caret of the result was moved to.
    pub(super) fn follow_caret(&mut self, cx: &mut Context<Self>) {
        let input = self.input(Pane::Result).read(cx);
        let caret = input.cursor_offset();
        if std::mem::replace(&mut self.caret, caret) == caret {
            return;
        }
        let (Some(document), result) = (&self.document, input.text_snapshot().rope()) else {
            return;
        };
        let row = result.offset_to_point(caret).row;
        let line = result.line_range(row);
        let is_there = |index: &usize| {
            let lines = document.result_lines(*index, &result);
            lines.is_some_and(|lines| lines.contains(&(row as usize))) && self.is_marked(*index)
        };
        let change = document.changes_in_result(line).find(is_there);
        // Beside every change the last one stays with the keys.
        if change.is_some() && self.selected != change {
            self.selected = change;
            cx.notify();
        }
    }

    /// Do what a button or a key asks for, and go on to the next conflict when
    /// that decided this one.
    pub(in crate::view) fn pick(
        &mut self,
        index: usize,
        action: MergeAction,
        cx: &mut Context<Self>,
    ) -> bool {
        let is_open = |this: &Self| {
            let document = this.document.as_ref();
            document.is_some_and(|document| document.is_open_conflict(index))
        };
        self.selected = Some(index);
        let was_open = is_open(self);
        let is_done = self.decide(index, action, cx);
        if self.layout() == MergeLayout::Cards {
            // What is in place of the card, or the card, can be out of view.
            self.scrolling.aim.reveal = Some(index);
        }
        cx.notify();
        if was_open && !is_open(self) && self.advances() {
            self.show_next_open(cx);
        }
        is_done
    }

    /// Go to the nearest open conflict below the selected change, or else to the
    /// first one.
    pub(super) fn show_next_open(&mut self, cx: &mut Context<Self>) {
        let next = self.document.as_ref().and_then(|document| {
            document
                .next_open_conflict(self.selected)
                .or_else(|| document.next_open_conflict(None))
        });
        if let Some(next) = next {
            self.show_change(next, cx);
        }
    }

    /// Use one side for every conflict that is left.
    pub(in crate::view) fn pick_all(&mut self, side: MergeSide, cx: &mut Context<Self>) {
        let Some(document) = &self.document else {
            return;
        };
        let open: Vec<_> = (0..document.open_conflict_count())
            .filter_map(|position| document.open_conflict(position))
            .map(|index| (index, MergeAction::TakeOnly(side)))
            .collect();
        self.decide_all(open, cx);
    }

    /// Do the same with every change, also with those that are decided.
    pub(in crate::view) fn pick_everywhere(
        &mut self,
        action: MergeAction,
        cx: &mut Context<Self>,
    ) -> bool {
        let count = self
            .document
            .as_ref()
            .map_or(0, |document| document.changes().len());
        self.decide_all((0..count).map(|index| (index, action.clone())), cx)
    }

    /// Put an empty line where a conflict has no text, and the caret on it.
    pub(super) fn write_into_empty_conflict(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = &self.document else {
            return;
        };
        let text = document.inputs().line_ending().to_string();
        self.selected = Some(index);
        self.decide(index, MergeAction::Write { text, rule: None }, cx);
        self.put_caret_at_selected(cx);
        let focus = self.input(Pane::Result).read(cx).focus_handle();
        window.focus(&focus, cx);
    }

    /// The change at a place in the window, which `pane` has to be at.
    fn change_under(&self, pane: Pane, position: Point<Pixels>, cx: &App) -> Option<usize> {
        let scroll = &self.panes[pane.index()].scroll;
        let y = position.y - scroll.bounds().top() - scroll.offset().y;
        let reach = self.line_height(cx) / 2.0;
        let is_marked = |index: &usize| self.is_marked(*index);
        self.placement
            .change_at(pane, y.max(px(0.0)), reach, is_marked)
    }

    /// The pointer moved over a pane.
    pub(super) fn pane_hovered(
        &mut self,
        pane: Pane,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.hover(self.change_under(pane, position, cx), cx);
    }

    pub(super) fn hover(&mut self, change: Option<usize>, cx: &mut Context<Self>) {
        if self.hovered != change {
            self.hovered = change;
            cx.notify();
        }
    }

    /// Whether a place in a pane is not on the strip with the scrollbar below
    /// its text.
    fn is_over_text(&self, pane: Pane, position: Point<Pixels>) -> bool {
        position.y < self.panes[pane.index()].scroll.bounds().bottom()
    }

    /// Select the change under the pointer.
    pub(super) fn pane_pressed(
        &mut self,
        pane: Pane,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        if !self.is_over_text(pane, event.position) {
            return;
        }
        let pressed = self.change_under(pane, event.position, cx);
        // A press beside every change leaves the selection to the keys.
        if pressed.is_some() && self.selected != pressed {
            self.selected = pressed;
            cx.notify();
        }
    }

    /// Ask for the menu of the change under the pointer.
    pub(super) fn pane_right_clicked(
        &mut self,
        pane: Pane,
        event: &MouseDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_over_text(pane, event.position) {
            let change = self.change_under(pane, event.position, cx);
            self.ask_for_menu(pane, change, event, window, cx);
        }
    }

    pub(super) fn ask_for_menu(
        &self,
        pane: Pane,
        change: Option<usize>,
        event: &MouseDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        cx.emit(MergeEvent::Menu {
            pane,
            change,
            position: event.position,
            window: window.window_handle(),
        });
    }
}
