//! The marker map beside the merge: every change of the file at its place in
//! the whole, in the colours of its rows.

use super::super::marker_map::{EditSpan, MapView, Section};
use super::tones::Tone;
use super::{MergeView, Pane};
use crate::theme::AppTheme;
use gpui::{Context, Pixels, Point, ScrollHandle, px};

/// The changes as the map shows them, with their heights in one pane.
#[derive(Default)]
pub(super) struct ChangeMarks {
    pub(super) edits: Vec<EditSpan>,
    /// Which of them are open conflicts.
    pub(super) conflicts: Vec<usize>,
    /// Raised with every new list, so a press on an old one leads nowhere.
    revision: u64,
}

/// The mark on the map that the pointer is at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PointedMark {
    pub(super) change: usize,
    /// How far down the map the pointer came to it.
    pub(super) y: Pixels,
    pub(super) map_height: Pixels,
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

    /// The pointer moved over the map, or left it.
    pub(super) fn point_at_mark(&mut self, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let pointed = at.and_then(|at| {
            let (edit, map) = self.map.edit_at(self, at)?;
            Some(PointedMark {
                change: edit.first,
                y: at.y - map.top(),
                map_height: map.size.height,
            })
        });
        let change = |mark: &Option<PointedMark>| mark.map(|mark| mark.change);
        // What it says stays in its place while the pointer is at one mark.
        if change(&self.pointed_mark) != change(&pointed) {
            self.pointed_mark = pointed;
            cx.notify();
        }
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
        for (index, (change, is_open)) in document.changes_with_open().enumerate() {
            let Some(lines) = self.placement.rows(pane, index) else {
                continue;
            };
            if self.unmarked.contains(document, index) {
                continue;
            }
            let tone = Tone::of_change(change, is_open);
            if is_open {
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
        self.scrolling.aim.reveal = None;
        self.pointed_mark = None;
    }

    fn map_jump(&mut self, _: usize, edit: EditSpan, cx: &mut Context<Self>) {
        self.show_change(edit.first, cx);
    }
}
