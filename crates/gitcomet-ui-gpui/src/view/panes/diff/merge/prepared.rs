//! A merge with its texts read for their editors, and what stays as it is on
//! screen when it takes the place of another one. Reading long texts takes a
//! while, and can happen on another thread.

use super::scroll_map::PANES;
use super::scrolling::{Anchor, Place};
use super::{MergeView, Pane};
use crate::kit::PreparedText;
use crate::view::conflict_resolver::document::{
    MarkedConflicts, MarkerLines, MergeChange, MergeDocument, ResultLines,
};
use gpui::App;

pub(in crate::view) struct PreparedMerge {
    pub(super) document: MergeDocument,
    pub(super) texts: [PreparedText; PANES],
    pub(super) marker_lines: MarkerLines,
    pub(super) result_lines: ResultLines,
    /// Which conflicts of the open merge became which changes. `None` when this
    /// one is not made of what that one says.
    marked: Option<MarkedConflicts>,
}

impl PreparedMerge {
    /// The merge `document` whose result reads `result`, for editors with this
    /// `tab_size`.
    pub(in crate::view) fn new(
        document: MergeDocument,
        result: &str,
        marked: Option<MarkedConflicts>,
        tab_size: usize,
    ) -> Self {
        let texts = Pane::ALL.map(|pane| {
            let text = match pane.input() {
                Some(input) => document.inputs().text(input).map(|text| &**text.text()),
                None => Some(result),
            };
            PreparedText::new(text.unwrap_or_default(), tab_size)
        });
        let result = texts[Pane::Result.index()].snapshot().rope();
        Self {
            marker_lines: MarkerLines::of(&result, document.marker_size()),
            result_lines: ResultLines::of(&document, &result),
            document,
            texts,
            marked,
        }
    }
}

/// What somebody has before them, in the merge that takes the place of it.
pub(super) struct Kept {
    /// The selected conflict.
    pub(super) conflict: Option<usize>,
    pub(super) caret: Option<usize>,
    pub(super) anchor: Option<Anchor>,
}

impl MergeView {
    /// `None` when no merge is open yet.
    pub(super) fn kept_in(&self, merge: &PreparedMerge, cx: &App) -> Option<Kept> {
        let (open, now) = (self.document.as_ref()?, &merge.document);
        let is_conflict = |&index: &usize| open.change(index).is_some_and(MergeChange::is_conflict);
        let conflict = self.selected.filter(is_conflict).and_then(|index| {
            let marked = merge.marked.as_ref();
            marked
                .and_then(|marked| marked.change(open, now, index))
                .or_else(|| now.conflict(open.conflicts_before(index)))
        });
        let selected = self.anchor().zip(conflict).map(|(anchor, change)| Anchor {
            place: Place::Change(change),
            ..anchor
        });
        let marked = merge.marked.as_ref();
        Some(Kept {
            conflict,
            caret: marked.and_then(|marked| marked.place(open, self.caret)),
            anchor: selected.or_else(|| self.first_line_in(merge, cx)),
        })
    }

    /// The first line in view of the result, in the other merge.
    fn first_line_in(&self, merge: &PreparedMerge, cx: &App) -> Option<Anchor> {
        let (open, now) = (self.document.as_ref()?, &merge.document);
        let marked = merge.marked.as_ref()?;
        let pane = Pane::Result;
        let first = self.first_line(pane)?;
        let Place::Line(line) = first.place else {
            return None;
        };
        let result = self.input(pane).read(cx).text_snapshot();
        let start = result.line_range(line).start;
        if let Some(start) = marked.place(open, start) {
            let result = merge.texts[pane.index()].snapshot();
            let place = Place::Line(result.row_for_offset(start));
            return Some(Anchor { place, ..first });
        }
        // It belongs to an open conflict, which starts above it.
        let own = open.changes_in_result(start..start).start;
        let change = marked.change(open, now, own)?;
        let top = self.placement.change(pane, own)?.start;
        Some(self.anchor_at(pane, Place::Change(change), top))
    }
}
