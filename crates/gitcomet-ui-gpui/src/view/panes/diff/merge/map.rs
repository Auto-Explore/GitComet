//! The marker map beside the merge: every change of the file at its place in
//! the whole, in the colours of its rows.

use super::super::marker_map::{EditSpan, MapView, Section};
use super::tones::Tone;
use super::{MergeView, Pane};
use crate::theme::AppTheme;
use gpui::{Context, Pixels, ScrollHandle, px};

/// The changes as the map shows them, with their heights in one pane.
#[derive(Default)]
pub(super) struct ChangeMarks {
    pub(super) edits: Vec<EditSpan>,
    /// Which of them are open conflicts.
    pub(super) conflicts: Vec<usize>,
    /// Raised with every new list, so a press on an old one leads nowhere.
    revision: u64,
}

impl MergeView {
    /// The pane the map measures: the result, unless that fits the view as a
    /// whole while another one scrolls.
    pub(super) fn mapped_pane(&self) -> Pane {
        let height = |pane: &Pane| {
            let handle = &self.panes[pane.index()].scroll;
            if self.placement.is_shown(*pane) {
                handle.max_offset().y
            } else {
                px(0.0)
            }
        };
        if height(&Pane::Result) > px(0.0) {
            return Pane::Result;
        }
        Pane::ALL
            .into_iter()
            .find(|pane| height(pane) > px(0.0))
            .unwrap_or(Pane::Result)
    }

    /// List the changes for the map, after they moved or were decided.
    pub(super) fn mark_changes(&mut self) {
        let pane = self.mapped_pane();
        let marks = &mut self.marks;
        marks.revision = marks.revision.wrapping_add(1);
        marks.edits.clear();
        marks.conflicts.clear();
        let Some(document) = &self.document else {
            return;
        };
        for index in 0..document.changes().len() {
            let (Some(tone), Some(lines)) = (
                Tone::of(document, index),
                self.placement.change(pane, index),
            ) else {
                continue;
            };
            if tone == Tone::Conflict {
                marks.conflicts.push(marks.edits.len());
            }
            marks.edits.push(EditSpan::merge(index, lines, tone));
        }
        self.marked_pane = pane;
    }
}

impl MapView for MergeView {
    type Lane = ();

    fn map_handle(&self, (): ()) -> ScrollHandle {
        self.panes[self.marked_pane.index()].scroll.clone()
    }

    fn map_theme(&self) -> AppTheme {
        self.theme
    }

    fn map_len(&self) -> usize {
        usize::from(self.document.is_some())
    }

    fn map_section(&self, _: usize) -> Section<'_> {
        Section {
            revision: self.marks.revision,
            body: Pixels::ZERO,
            boundary: None,
            block: None,
            edits: &self.marks.edits,
            conflicts: &self.marks.conflicts,
        }
    }

    fn map_pressed(&mut self) {
        self.scrolling.reveal = None;
    }

    fn map_jump(&mut self, _: usize, edit: EditSpan, cx: &mut Context<Self>) {
        self.show_change(edit.first, cx);
    }
}
