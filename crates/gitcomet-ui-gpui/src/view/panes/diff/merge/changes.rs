//! Deciding changes, and keeping the decisions with what is typed and undone
//! in the result.

use super::layout::MergeLayout;
use super::pane::{GapKind, PaneGap};
use super::syntax::TextEdit;
use super::{MergeEvent, MergeView, Pane};
use crate::kit::{RowGap, TextInput, UndoCompanion};
use crate::view::conflict_resolver::document::{MergeAction, MergeState};
use crate::view::panes::diff::helpers::coalesce_edit_deltas;
use gpui::{Context, Entity, Window};
use std::sync::Arc;

/// What was typed in or put into an editor since it was asked before, as one
/// edit.
pub(super) fn folded_edits(input: &mut TextInput) -> Option<TextEdit> {
    coalesce_edit_deltas(&input.drain_recent_utf8_edit_deltas())
}

impl MergeView {
    /// Do something with a change. Returns whether that changed anything.
    pub(in crate::view) fn decide(
        &mut self,
        index: usize,
        action: MergeAction,
        cx: &mut Context<Self>,
    ) -> bool {
        self.decide_all([(index, action)], cx)
    }

    /// Do something with several changes, given in order, as one step to undo.
    pub(in crate::view) fn decide_all(
        &mut self,
        actions: impl IntoIterator<Item = (usize, MergeAction)>,
        cx: &mut Context<Self>,
    ) -> bool {
        let input = self.input(Pane::Result).clone();
        let result = input.read(cx).text_snapshot().rope();
        let Some(edit) = self
            .document
            .as_mut()
            .and_then(|document| document.decide_all(actions, &result))
        else {
            return false;
        };
        let edited = input.update(cx, |input, cx| {
            if edit.is_empty() {
                // Another decision about the same text is a step of its own.
                input.record_undo_step();
            } else {
                input.replace_utf8_range_preserving_view(edit.range, &edit.text, cx);
            }
            folded_edits(input)
        });
        self.record_state(cx);
        self.result_changed(edited, cx);
        true
    }

    /// The result's editor moved its caret, was typed in, or undid a step.
    pub(super) fn result_input_notified(
        &mut self,
        input: Entity<TextInput>,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = &mut self.document else {
            return;
        };
        let kept = input
            .read(cx)
            .undo_companion()
            .map(|companion| companion.downcast::<MergeState>());
        let known = |state: &Option<Arc<MergeState>>| match (state, &self.recorded) {
            (Some(state), Some(recorded)) => Arc::ptr_eq(state, recorded),
            _ => false,
        };
        if kept.as_ref().is_some_and(known) {
            self.follow_caret(cx);
            return;
        }
        let (edited, result) = input.update(cx, |input, _| {
            (folded_edits(input), input.text_snapshot().rope())
        });
        match kept.flatten() {
            // An undo or a redo brought its text's decisions back.
            Some(state) => {
                document.restore(MergeState::clone(&state));
                self.recorded = Some(state);
            }
            None => {
                if let Some((replaced, inserted)) = &edited {
                    document.note_edit(replaced.clone(), inserted.len(), &result);
                }
                self.record_state(cx);
            }
        }
        self.result_changed(edited, cx);
    }

    /// Take back the last step in the result, typed or pressed.
    pub(in crate::view) fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let result = self.input(Pane::Result).clone();
        result.update(cx, |input, cx| input.undo(&crate::kit::Undo, window, cx));
    }

    pub(in crate::view) fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let result = self.input(Pane::Result).clone();
        result.update(cx, |input, cx| input.redo(&crate::kit::Redo, window, cx));
    }

    /// Keep the decisions with the text they belong to.
    pub(super) fn record_state(&mut self, cx: &mut Context<Self>) {
        let Some(document) = &self.document else {
            return;
        };
        let state = Arc::new(document.state().clone());
        self.input(Pane::Result).update(cx, |input, _| {
            input.set_undo_companion(UndoCompanion::new(Arc::clone(&state)));
        });
        self.recorded = Some(state);
    }

    pub(super) fn result_changed(&mut self, edited: Option<TextEdit>, cx: &mut Context<Self>) {
        self.lines_moved(cx);
        if edited.is_some() {
            self.sync_syntax(Pane::Result, edited, cx);
        } else {
            self.bind_highlights(Pane::Result, cx);
        }
        // The colour of a change says whether it is still open.
        for pane in [Pane::Local, Pane::Remote, Pane::Base] {
            self.bind_highlights(pane, cx);
        }
        cx.emit(MergeEvent::Changed);
        cx.notify();
    }

    /// Place everything anew that stands beside or between the lines.
    pub(super) fn lines_moved(&mut self, cx: &mut Context<Self>) {
        self.revision = self.revision.wrapping_add(1);
        self.pointed_mark = None;
        self.drop_needless_base_card(cx);
        self.drop_needless_excerpts(cx);
        let input = self.input(Pane::Result).clone();
        let result = input.read(cx).text_snapshot().rope();
        let mut placed = Vec::new();
        if let Some(document) = &self.document {
            if self.layout() == MergeLayout::Cards {
                let lines = document.all_result_lines(&result);
                for change in document.open_changes() {
                    let kind = GapKind::Card;
                    let (lines, height) = (lines[change].clone(), self.card_height(change, cx));
                    let gap = if lines.is_empty() {
                        RowGap::space(lines.start, height)
                    } else {
                        RowGap::fold(lines, height)
                    };
                    placed.push((PaneGap { change, kind }, gap));
                }
            } else {
                for change in document.open_conflicts_without_text() {
                    if let Some(lines) = document.result_lines(change, &result) {
                        let kind = GapKind::EmptyConflict;
                        let gap = RowGap::space(lines.start, self.card_sizes.line);
                        placed.push((PaneGap { change, kind }, gap));
                    }
                }
            }
            if let Some((change, height)) = self.base_card_place(cx)
                && let Some(lines) = document.result_lines(change, &result)
            {
                let kind = GapKind::BaseCard;
                let owner = PaneGap { change, kind };
                let at = placed.partition_point(|(other, _)| *other < owner);
                placed.insert(at, (owner, RowGap::space(lines.end, height)));
            }
        }
        let (owners, gaps): (Vec<_>, Vec<_>) = placed.into_iter().unzip();
        self.caret = input.update(cx, |input, cx| {
            input.set_row_gaps(gaps, cx);
            // A card that took its place sent it away.
            input.cursor_offset()
        });
        self.panes[Pane::Result.index()].gaps = owners;
    }
}
