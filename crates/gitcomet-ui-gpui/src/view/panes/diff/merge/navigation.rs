//! Which change is selected, and how to get to another one.

use super::{MergeEvent, MergeView, Pane};
use crate::view::conflict_resolver::document::{MergeAction, MergeDocument, MergeSide};
use gpui::{Context, MouseButton, MouseDownEvent, Window, px};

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
    fn target(self, document: &MergeDocument, selected: Option<usize>) -> Option<usize> {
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
            Self::FirstChange => Some(0),
            Self::LastChange => Some(last),
        }
    }
}

impl MergeView {
    pub(in crate::view) fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub(in crate::view) fn can_step(&self, step: MergeStep) -> bool {
        self.document
            .as_ref()
            .is_some_and(|document| step.target(document, self.selected).is_some())
    }

    /// Select another change and bring it into view.
    pub(in crate::view) fn step(&mut self, step: MergeStep, cx: &mut Context<Self>) {
        let target = self
            .document
            .as_ref()
            .and_then(|document| step.target(document, self.selected));
        if let Some(target) = target {
            self.show_change(target, cx);
        }
    }

    pub(in crate::view) fn show_change(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = Some(index);
        self.scrolling.reveal = Some(index);
        cx.notify();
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
        cx.notify();
        if was_open && !is_open(self) && self.advances() {
            let next = self.document.as_ref().and_then(|document| {
                document
                    .next_open_conflict(Some(index))
                    .or_else(|| document.next_open_conflict(None))
            });
            if let Some(next) = next {
                self.show_change(next, cx);
            }
        }
        is_done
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
        let start = self
            .document
            .as_ref()
            .and_then(|document| document.result_range(index))
            .map(|range| range.start);
        self.input(Pane::Result).clone().update(cx, |input, cx| {
            if let Some(start) = start {
                input.set_caret(start, cx);
            }
            window.focus(&input.focus_handle(), cx);
        });
    }

    /// Select the change under the pointer. A right click asks for its menu.
    pub(super) fn pane_pressed(
        &mut self,
        pane: Pane,
        event: &MouseDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let scroll = &self.panes[pane.index()].scroll;
        // Every press in the window comes by here.
        let bounds = scroll.bounds();
        if !(bounds.top()..bounds.bottom()).contains(&event.position.y)
            || !(bounds.left()..bounds.right()).contains(&event.position.x)
        {
            return;
        }
        let y = event.position.y - bounds.top() - scroll.offset().y;
        let reach = self.line_height(cx) / 2.0;
        let pressed = self.placement.change_at(pane, y.max(px(0.0)), reach);
        // A press beside every change leaves the selection to the keys.
        if pressed.is_some() && self.selected != pressed {
            self.selected = pressed;
            cx.notify();
        }
        if event.button == MouseButton::Right {
            cx.emit(MergeEvent::Menu {
                pane,
                change: pressed,
                position: event.position,
                window: window.window_handle(),
            });
        }
    }
}
