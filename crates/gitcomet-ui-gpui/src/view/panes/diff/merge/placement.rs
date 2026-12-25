//! Where the lines and the changes are in every pane.

use super::pane::GapKind;
use super::scroll_map::{ChangeSpan, PANES, PerPane, ScrollMap, ScrollPositions};
use super::{MergeView, Pane};
use crate::kit::LineGeometry;
use gpui::{App, Pixels, Window, px};
use std::ops::Range;

/// What a placement was made from.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PlacementKey {
    revision: u64,
    shown: [bool; PANES],
    line_height: Pixels,
    /// The rows of a wrapped text are measured as they come into view.
    wrapped: [u64; PANES],
}

/// Heights in pixels from the top of every pane's text.
#[derive(Default)]
pub(super) struct Placement {
    key: Option<PlacementKey>,
    lines: [Option<LineGeometry>; PANES],
    changes: Vec<ChangeSpan>,
    folds: Vec<ChangeSpan>,
    /// The change of the result that has a card below it, and how high that is
    /// with the space around it.
    card: Option<(usize, Pixels)>,
    map: ScrollMap,
    viewport: PerPane,
    positions: ScrollPositions,
}

fn spans_in(spans: &[ChangeSpan], pane: Pane, view: &Range<Pixels>) -> Range<usize> {
    let pane = pane.index();
    let (top, bottom) = (f64::from(view.start), f64::from(view.end));
    let first = spans.partition_point(|span| span.bottom[pane] < top);
    let count = spans[first..].partition_point(|span| span.top[pane] <= bottom);
    first..first + count
}

impl Placement {
    pub(super) fn is_shown(&self, pane: Pane) -> bool {
        self.lines[pane.index()].is_some()
    }

    /// Where the lines of a pane are, if it is shown.
    pub(super) fn lines(&self, pane: Pane) -> Option<&LineGeometry> {
        self.lines[pane.index()].as_ref()
    }

    pub(super) fn map(&self) -> &ScrollMap {
        &self.map
    }

    /// Where the panes are scrolled to in views of these heights.
    pub(super) fn positions(&mut self, viewport: PerPane) -> &ScrollPositions {
        if self.viewport != viewport {
            self.viewport = viewport;
            self.positions = self.map.positions(viewport);
        }
        &self.positions
    }

    /// Where a change is in a pane, with the card below it.
    pub(super) fn change(&self, pane: Pane, index: usize) -> Option<Range<Pixels>> {
        Some(self.changes.get(index)?.in_pane(pane.index()))
    }

    /// Where a fold is in a pane.
    pub(super) fn fold(&self, pane: Pane, index: usize) -> Option<Range<Pixels>> {
        Some(self.folds.get(index)?.in_pane(pane.index()))
    }

    /// Where the rows of a change are in a pane.
    pub(super) fn rows(&self, pane: Pane, index: usize) -> Option<Range<Pixels>> {
        let span = self.change(pane, index)?;
        let card = self
            .card
            .filter(|(change, _)| *change == index && pane == Pane::Result)
            .map_or(px(0.0), |(_, height)| height);
        Some(span.start..span.end - card)
    }

    /// The changes with a part inside `view` of a pane, or on its edge.
    pub(super) fn changes_in(&self, pane: Pane, view: &Range<Pixels>) -> Range<usize> {
        spans_in(&self.changes, pane, view)
    }

    /// The folds with a part inside `view` of a pane, or on its edge.
    pub(super) fn folds_in(&self, pane: Pane, view: &Range<Pixels>) -> Range<usize> {
        spans_in(&self.folds, pane, view)
    }

    /// The change at height `y` of a pane, of those that `counts` accepts. One
    /// without lines there counts for `reach` above and below its place.
    pub(super) fn change_at(
        &self,
        pane: Pane,
        y: Pixels,
        reach: Pixels,
        counts: impl Fn(&usize) -> bool + Copy,
    ) -> Option<usize> {
        let near = self
            .changes_in(pane, &(y - reach..y + reach))
            .filter(counts);
        let contains = |index: &usize| {
            self.change(pane, *index)
                .is_some_and(|span| span.contains(&y))
        };
        near.clone().find(contains).or_else(|| {
            let mut empty =
                near.filter(|&index| self.change(pane, index).is_some_and(|span| span.is_empty()));
            empty.next()
        })
    }
}

impl MergeView {
    /// The height of one row of text, before the first one is drawn too.
    pub(super) fn line_height(&self, cx: &App) -> Pixels {
        self.theme
            .editor_row_height(crate::ui_scale::current(cx).percent)
    }

    /// Bring the placement up to date with the texts and the decisions.
    /// Returns whether it changed.
    pub(super) fn place(&mut self, shown: [bool; PANES], window: &Window, cx: &App) -> bool {
        let lines = Pane::ALL.map(|pane| {
            shown[pane.index()].then(|| self.input(pane).read(cx).line_geometry(window))
        });
        let line_height = lines
            .iter()
            .flatten()
            .map(LineGeometry::line_height)
            .fold(px(0.0), Pixels::max);
        let key = PlacementKey {
            revision: self.revision,
            shown,
            line_height,
            wrapped: Pane::ALL.map(|pane| {
                lines[pane.index()].as_ref().map_or(0, |lines| {
                    let input = self.input(pane).read(cx);
                    input.wrap_projection(lines.line_count()).generation()
                })
            }),
        };
        if self.placement.key == Some(key) {
            return false;
        }

        let mut changes = vec![
            ChangeSpan::default();
            self.document
                .as_ref()
                .map_or(0, |document| document.changes().len())
        ];
        let mut end = PerPane::default();
        for pane in Pane::ALL {
            let (Some(document), Some(lines)) = (&self.document, &lines[pane.index()]) else {
                continue;
            };
            end[pane.index()] = f64::from(lines.height());
            let mut place = |index: usize, own: &Range<usize>| {
                let span = self.change_span(pane, index, own, lines);
                changes[index].top[pane.index()] = f64::from(span.start);
                changes[index].bottom[pane.index()] = f64::from(span.end);
            };
            match pane.input() {
                Some(input) => {
                    for (index, change) in document.changes().iter().enumerate() {
                        place(index, change.lines(input));
                    }
                }
                None => {
                    let result = self.input(pane).read(cx).text_snapshot().rope();
                    for (index, own) in document.all_result_lines(&result).iter().enumerate() {
                        place(index, own);
                    }
                }
            }
        }
        let place_fold = |index| {
            let mut fold = ChangeSpan::default();
            for pane in Pane::ALL {
                if let Some(lines) = &lines[pane.index()]
                    && let Some(gap) = self.fold_gap(pane, index)
                    && let Some(span) = lines.gap_span(gap)
                {
                    fold.top[pane.index()] = f64::from(span.start);
                    fold.bottom[pane.index()] = f64::from(span.end);
                }
            }
            fold
        };
        let folds = (0..self.folds.len()).map(place_fold).collect();
        let map = ScrollMap::new(&changes, end, shown, f64::from(line_height));
        let result = &self.panes[Pane::Result.index()];
        let card = self.base_card.as_ref().and_then(|card| {
            let gap = result.gap(card.change, GapKind::BaseCard)?;
            let span = lines[Pane::Result.index()].as_ref()?.gap_span(gap)?;
            Some((card.change, span.end - span.start))
        });
        self.placement = Placement {
            key: Some(key),
            lines,
            changes,
            folds,
            card,
            map,
            ..Placement::default()
        };
        true
    }

    /// The height a change takes in a pane: its lines, or the row that stands
    /// for them, and the card below.
    fn change_span(
        &self,
        pane: Pane,
        index: usize,
        own: &Range<usize>,
        lines: &LineGeometry,
    ) -> Range<Pixels> {
        let gap = |kind| {
            let gap = self.panes[pane.index()].gap(index, kind)?;
            lines.gap_span(gap)
        };
        // It hides the lines of the change.
        if let Some(card) = gap(GapKind::Card) {
            return card;
        }
        let mut span = lines.lines_span(own);
        if own.is_empty()
            && let Some(row) = gap(GapKind::EmptyConflict)
        {
            span = row;
        }
        if let Some(card) = gap(GapKind::BaseCard) {
            let start = if span.is_empty() {
                card.start
            } else {
                span.start
            };
            span = start..card.end;
        }
        span
    }
}
