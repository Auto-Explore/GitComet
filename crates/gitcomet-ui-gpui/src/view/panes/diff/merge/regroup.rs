//! Making two conflicts of one, and one of several.

use super::{MergeView, Pane};
use crate::kit::rope::Rope;
use crate::view::conflict_resolver::document::{MergeDocument, MergeEdit, MergeInput};
use gpui::{App, Context};
use std::ops::Range;
use std::sync::Arc;

impl MergeView {
    /// Let `regroup` change which lines belong together, and go to the change
    /// that it returns.
    fn regroup(
        &mut self,
        regroup: impl FnOnce(&mut MergeDocument, &Rope) -> Option<(usize, MergeEdit)>,
        cx: &mut Context<Self>,
    ) {
        let result = self.input(Pane::Result).read(cx).text_snapshot().rope();
        let Some(document) = &mut self.document else {
            return;
        };
        let previous = Arc::clone(document.changes());
        let Some((change, edit)) = regroup(document, &result) else {
            return;
        };
        self.follow_changes(&previous, cx);
        self.apply_edit(edit, cx);
        self.show_change(change, cx);
    }

    /// The selected lines of an input that [`Self::split`] would give a
    /// conflict of their own.
    fn lines_to_split(&self, conflict: usize, cx: &App) -> Option<(MergeInput, Range<usize>)> {
        let document = self.document.as_ref()?;
        let (pane, lines) = self.selected_lines(cx)?;
        let (input, lines) = match pane.input() {
            Some(input) => (input, lines),
            None => {
                let result = self.input(Pane::Result).read(cx).text_snapshot().rope();
                document.input_of_result_lines(conflict, &lines, &result)?
            }
        };
        let lines = document.lines_to_split(conflict, input, &lines)?;
        Some((input, lines))
    }

    /// Why the selection cannot become a conflict of its own.
    pub(in crate::view) fn split_unavailable(
        &self,
        conflict: usize,
        cx: &App,
    ) -> Option<&'static str> {
        let decision = self.document.as_ref()?.decision(conflict)?;
        if decision.edited {
            return Some("The text of this conflict was typed or merged. Unresolve it first.");
        }
        let lines = self.lines_to_split(conflict, cx);
        lines
            .is_none()
            .then_some("Select some lines of this conflict first, but not all of them.")
    }

    /// Give the selected lines a conflict of their own.
    pub(in crate::view) fn split(&mut self, conflict: usize, cx: &mut Context<Self>) {
        let Some((input, lines)) = self.lines_to_split(conflict, cx) else {
            return;
        };
        self.regroup(
            |document, result| document.split(conflict, input, &lines, result),
            cx,
        );
    }

    /// A change with the conflict above it or below it, and with everything
    /// between them.
    pub(in crate::view) fn with_neighbour(
        &self,
        change: usize,
        is_below: bool,
    ) -> Option<Range<usize>> {
        let document = self.document.as_ref()?;
        Some(if is_below {
            change..document.next_conflict(Some(change))? + 1
        } else {
            document.previous_conflict(change)?..change + 1
        })
    }

    /// Make one conflict of several changes in a row.
    pub(in crate::view) fn join(&mut self, changes: Range<usize>, cx: &mut Context<Self>) {
        let joined = changes.start;
        self.regroup(
            |document, result| Some((joined, document.join(changes, result)?)),
            cx,
        );
    }
}
