//! Deciding changes, and keeping the decisions with what is typed and undone
//! in the result.

use super::base::BaseCard;
use super::layout::MergeLayout;
use super::pane::{GapKind, PaneGap};
use super::syntax::TextEdit;
use super::{MergeEvent, MergeView, Pane};
use crate::kit::{RowGap, TextInput, UndoCompanion};
use crate::view::conflict_resolver::document::{
    MergeAction, MergeChange, MergeDocument, MergeEdit, MergeState, ResultLines,
};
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
        let result = self.input(Pane::Result).read(cx).text_snapshot().rope();
        let Some(edit) = self
            .document
            .as_mut()
            .and_then(|document| document.decide_all(actions, &result))
        else {
            return false;
        };
        self.apply_edit(edit, cx);
        true
    }

    /// Put an edit of the document into the result, as one step to undo.
    pub(super) fn apply_edit(&mut self, edit: MergeEdit, cx: &mut Context<Self>) {
        let edited = self.input(Pane::Result).clone().update(cx, |input, cx| {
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
    }

    /// Follow the merge when it has other changes now: some were split or
    /// joined, or lines compared with others. What is about one of `previous`
    /// goes along to the change in its place.
    pub(super) fn follow_changes(&mut self, previous: &Arc<[MergeChange]>, cx: &mut Context<Self>) {
        let Some(document) = &self.document else {
            return;
        };
        if Arc::ptr_eq(previous, document.changes()) {
            return;
        }
        let in_place = |index: usize| {
            let last = document.changes().len().checked_sub(1)?;
            Some(document.change_from(previous.get(index)?).min(last))
        };
        // Only the same lines have the same texts.
        let same = |index: usize| {
            in_place(index).filter(|&new| document.change(new) == previous.get(index))
        };
        self.selected = self.selected.and_then(in_place);
        self.scrolling.aim.reveal = self.scrolling.aim.reveal.and_then(in_place);
        self.hovered = None;
        self.toggled_bases = self
            .toggled_bases
            .iter()
            .copied()
            .filter_map(same)
            .collect();

        let mut gone = Vec::new();
        self.base_card = self
            .base_card
            .take()
            .and_then(|card| match same(card.change) {
                Some(change) => Some(BaseCard { change, ..card }),
                None => {
                    gone.extend(card.text);
                    None
                }
            });
        let excerpts = std::mem::take(&mut self.excerpts);
        for ((index, input), excerpt) in excerpts {
            match same(index) {
                Some(index) => {
                    self.excerpts.insert((index, input), excerpt);
                }
                None => gone.push(excerpt),
            }
        }
        self.rows_on_cards = std::mem::take(&mut self.rows_on_cards)
            .into_iter()
            .filter_map(|((index, input), rows)| Some(((same(index)?, input), rows)))
            .collect();
        self.drop_excerpts(gone, cx);
        self.find_simple(cx);
    }

    /// Show another state of the merge that is open, whose result reads
    /// `result`, as one step to undo.
    pub(super) fn change_into(
        &mut self,
        document: MergeDocument,
        result: String,
        cx: &mut Context<Self>,
    ) {
        let text = self.input(Pane::Result).read(cx).text_snapshot().rope();
        let edit = MergeEdit::between(&text, result);
        let previous = self.document.replace(document);
        if let Some(previous) = previous {
            self.follow_changes(previous.changes(), cx);
        }
        self.apply_edit(edit, cx);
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
                let previous = Arc::clone(document.changes());
                document.restore(MergeState::clone(&state));
                self.recorded = Some(state);
                self.follow_changes(&previous, cx);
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
        if let Some(document) = &self.document {
            let result = self.input(Pane::Result).read(cx).text_snapshot().rope();
            // A decision about the same text can still move the changes.
            let (replaced, inserted) = edited
                .as_ref()
                .map_or((0..0, 0), |(replaced, text)| (replaced.clone(), text.len()));
            self.marker_lines
                .note_edit(replaced.clone(), inserted, &result);
            self.result_lines
                .note_edit(replaced, inserted, document, &result);
            debug_assert_eq!(self.result_lines, ResultLines::of(document, &result));
        }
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
        self.update_marks(cx);
        self.drop_needless_base_card(cx);
        self.drop_needless_excerpts(cx);
        let input = self.input(Pane::Result).clone();
        let result = input.read(cx).text_snapshot().rope();
        let lines = std::mem::take(&mut self.result_lines);
        let mut placed = self.fold_unchanged(&lines, &result, cx);
        if let Some(document) = &self.document {
            if self.layout() == MergeLayout::Cards {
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
                    let kind = GapKind::EmptyConflict;
                    let gap = RowGap::space(lines[change].start, self.card_sizes.line);
                    placed.push((PaneGap { change, kind }, gap));
                }
            }
        }
        if let Some((change, height)) = self.base_card_place(cx) {
            let kind = GapKind::BaseCard;
            let gap = RowGap::space(lines[change].end, height);
            placed.push((PaneGap { change, kind }, gap));
        }
        self.result_lines = lines;
        placed.sort_by_key(|(owner, _)| *owner);
        let (owners, gaps): (Vec<_>, Vec<_>) = placed.into_iter().unzip();
        let is_fold = |(_, owner): &(usize, &PaneGap)| owner.kind == GapKind::Fold;
        let folds = owners.iter().enumerate().filter(is_fold);
        self.fold_gaps = folds.map(|(gap, _)| gap).collect();
        self.caret = input.update(cx, |input, cx| {
            input.set_row_gaps(gaps, cx);
            // A card that took its place sent it away.
            input.cursor_offset()
        });
        self.panes[Pane::Result.index()].gaps = owners;
    }
}
