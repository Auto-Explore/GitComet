//! Searching in the merge. Every match is marked; one of them is selected, and
//! brought into view when the search goes to it.

use super::{MergeVersion, MergeView, Pane};
use crate::kit::rope::Rope;
use crate::kit::text_runs::overlay_highlights;
use crate::view::conflict_resolver::document::{MergeDocument, MergeInput};
use crate::view::panes::diff::diff_search::{DiffSearchMatcher, file_editor_search_ranges};
use crate::view::panes::diff::helpers::reveal_scroll_x;
use crate::view::rows::query_highlight_style;
use gpui::{App, Context, HighlightStyle, Pixels, Window, point, px};
use std::ops::Range;
use std::sync::Arc;

type Highlights = Vec<(Range<usize>, HighlightStyle)>;

/// How many frames the way to a match may take: it can only be scrolled to
/// sideways once its line is laid out.
const SIDEWAYS_ATTEMPTS: u8 = 4;

/// A match in one of the panes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct MergeMatch {
    pub(super) pane: Pane,
    pub(super) bytes: Range<usize>,
    row: usize,
}

impl MergeMatch {
    /// The line of the result where the match is, or where the change with the
    /// match starts.
    pub(in crate::view) fn row(&self) -> usize {
        self.row
    }
}

/// The texts of a merge at one moment, to be searched on any thread.
#[derive(Clone, Debug)]
pub(in crate::view) struct MergeTexts {
    version: MergeVersion,
    document: MergeDocument,
}

impl MergeTexts {
    pub(in crate::view) fn version(&self) -> &MergeVersion {
        &self.version
    }

    /// The matches to go through, `most` at the most, in the order of the
    /// file: all of the result, and those in a change of Local or Remote that
    /// the result does not say too.
    pub(in crate::view) fn matches(
        &self,
        matcher: &DiffSearchMatcher,
        most: usize,
    ) -> Vec<MergeMatch> {
        let result = &self.version.text;
        let rope = result.rope();
        let lines = self.document.all_result_lines(&rope);
        let mut found = Vec::new();

        for bytes in file_editor_search_ranges(result, matcher, most) {
            let row = result.row_for_offset(bytes.start);
            let index = lines.partition_point(|own| own.end <= row);
            let change = lines.get(index).filter(|own| own.start <= row);
            // The lines after a change come after everything in it, also when
            // the change has no lines itself.
            let (row, place) = match change {
                Some(own) => (own.start, (0, index, row - own.start)),
                None => (row, (1, 0, 0)),
            };
            let pane = Pane::Result;
            found.push((place, MergeMatch { pane, bytes, row }));
        }

        for pane in [Pane::Local, Pane::Remote] {
            let Some(input) = pane.input() else { continue };
            self.search_side(pane, input, matcher, most, &rope, &lines, &mut found);
        }
        found.sort_by_key(|(place, found)| {
            (found.row, *place, found.pane.index(), found.bytes.start)
        });
        found.truncate(most);
        found.into_iter().map(|(_, found)| found).collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn search_side(
        &self,
        pane: Pane,
        input: MergeInput,
        matcher: &DiffSearchMatcher,
        most: usize,
        result: &Rope,
        lines: &[Range<usize>],
        found: &mut Vec<((u8, usize, usize), MergeMatch)>,
    ) {
        let Some(text) = self.document.inputs().text(input) else {
            return;
        };
        let mut left = most;
        let mut own_matches = Vec::new();
        for (index, change) in self.document.changes().iter().enumerate() {
            if left == 0 || matcher.is_cancelled() {
                return;
            }
            let bytes = text.bytes(change.lines(input));
            let own = &text.text()[bytes.clone()];
            matcher.find_ranges_into(own, &mut own_matches, left);
            if own_matches.is_empty() {
                continue;
            }
            let in_result = self.document.result_range(index);
            if in_result.is_some_and(|range| result.text_for_range(range).contains(own)) {
                continue;
            }
            left -= own_matches.len();
            found.extend(own_matches.iter().map(|range| {
                let line = own[..range.start].matches('\n').count();
                let bytes = bytes.start + range.start..bytes.start + range.end;
                let row = lines.get(index).map_or(0, |own| own.start);
                ((0, index, line), MergeMatch { pane, bytes, row })
            }));
        }
    }
}

/// What the view shows of a search.
#[derive(Default)]
pub(super) struct ShownSearch {
    matcher: Option<Arc<DiffSearchMatcher>>,
    current: Option<MergeMatch>,
}

impl ShownSearch {
    fn current_in(&self, pane: Pane) -> Option<Range<usize>> {
        let current = self.current.as_ref();
        current
            .filter(|current| current.pane == pane)
            .map(|current| current.bytes.clone())
    }
}

/// Marks the matches in one pane, in the part that is in view.
pub(super) struct MatchMarks {
    matcher: Arc<DiffSearchMatcher>,
    text: Rope,
    /// The selection marks this one, and is drawn under every highlight.
    current: Option<Range<usize>>,
    style: HighlightStyle,
}

impl MatchMarks {
    pub(super) fn paint(&self, highlights: Highlights, bytes: Range<usize>) -> Highlights {
        let last = self.text.line_count().saturating_sub(1);
        // A query of several lines can reach into the view from outside.
        let more = self.matcher.query().matches('\n').count() as u32;
        let line_of = |offset: usize| self.text.offset_to_point(offset.min(self.text.len())).row;
        let start = self
            .text
            .line_range(line_of(bytes.start).saturating_sub(more))
            .start;
        let end = self
            .text
            .line_range(line_of(bytes.end).saturating_add(more).min(last))
            .end;
        let mut found = Vec::new();
        self.matcher.find_ranges_into(
            &self.text.text_for_range(start..end),
            &mut found,
            usize::MAX,
        );
        let marks: Vec<Range<usize>> = found
            .into_iter()
            .map(|range| start + range.start..start + range.end)
            .filter(|range| Some(range) != self.current.as_ref())
            .map(|range| range.start.max(bytes.start)..range.end.min(bytes.end))
            .filter(|range| !range.is_empty())
            .collect();
        overlay_highlights(highlights, &marks, self.style)
    }
}

/// A match on its way into view.
#[derive(Clone, Debug)]
pub(super) struct SoughtMatch {
    pane: Pane,
    bytes: Range<usize>,
    /// Its line is in view. What is left is to scroll sideways, for as many
    /// frames as this says.
    sideways: Option<u8>,
}

impl MergeView {
    /// The texts as they are now, for a search.
    pub(in crate::view) fn texts(&self, cx: &App) -> Option<MergeTexts> {
        Some(MergeTexts {
            version: self.version(cx),
            document: self.document.clone()?,
        })
    }

    /// Mark what `matcher` finds. The search is at `current`.
    pub(in crate::view) fn show_search(
        &mut self,
        matcher: Option<Arc<DiffSearchMatcher>>,
        current: Option<MergeMatch>,
        cx: &mut Context<Self>,
    ) {
        let next = ShownSearch { matcher, current };
        let previous = std::mem::replace(&mut self.search, next);
        let is_same_query = match (&previous.matcher, &self.search.matcher) {
            (Some(previous), Some(next)) => Arc::ptr_eq(previous, next),
            (previous, next) => previous.is_none() && next.is_none(),
        };
        for pane in Pane::ALL {
            if !is_same_query || previous.current_in(pane) != self.search.current_in(pane) {
                self.bind_highlights(pane, cx);
            }
        }
    }

    pub(super) fn match_marks(&self, pane: Pane, text: &Rope) -> Option<MatchMarks> {
        Some(MatchMarks {
            matcher: self.search.matcher.clone()?,
            text: text.clone(),
            current: self.search.current_in(pane),
            style: query_highlight_style(self.theme),
        })
    }

    /// Select a match and bring it into view.
    pub(in crate::view) fn go_to_match(
        &mut self,
        found: &MergeMatch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let MergeMatch { pane, bytes, .. } = found.clone();
        self.input(pane).clone().update(cx, |input, cx| {
            input.set_selected_range(bytes.clone(), false, window, cx);
        });
        self.scrolling.sought = Some(SoughtMatch {
            pane,
            bytes,
            sideways: None,
        });
        cx.notify();
    }

    /// Scroll the pane of the match that is looked for, if there is one. The
    /// other panes then follow that one.
    pub(super) fn scroll_to_sought(
        &mut self,
        heights: &[Pixels; super::scroll_map::PANES],
        window: &mut Window,
        cx: &App,
    ) {
        let Some(mut sought) = self.scrolling.sought.take() else {
            return;
        };
        let scroll = self.panes[sought.pane.index()].scroll.clone();
        let offset = scroll.offset();
        let Some(attempts) = sought.sideways else {
            let snapshot = self.input(sought.pane).read(cx).text_snapshot();
            let line = snapshot.row_for_offset(sought.bytes.start);
            if let Some(lines) = self.placement.lines(sought.pane) {
                let span = lines.lines_span(&(line..line + 1));
                let height = heights[sought.pane.index()];
                let top = -offset.y;
                if span.start < top || span.end > top + height {
                    let furthest = (lines.height() - height).max(px(0.0));
                    let middle = (span.start + span.end - height) / 2.0;
                    let top = window.pixel_snap(middle.clamp(px(0.0), furthest));
                    scroll.set_offset(point(offset.x, -top));
                }
                // The other panes are to follow this one, also when it is in
                // place already.
                self.scrolling.leader = Some(sought.pane);
            }
            sought.sideways = Some(SIDEWAYS_ATTEMPTS);
            self.scrolling.sought = Some(sought);
            window.request_animation_frame();
            return;
        };

        let input = self.input(sought.pane).read(cx);
        let start = input.cursor_content_x(sought.bytes.start);
        match start.zip(input.cursor_content_x(sought.bytes.end)) {
            Some((left, right)) => {
                let width = scroll.bounds().size.width;
                let most = scroll.max_offset().x;
                if let Some(x) = reveal_scroll_x(left, right, width, most, offset.x) {
                    scroll.set_offset(point(x, offset.y));
                }
            }
            None if attempts > 1 => {
                sought.sideways = Some(attempts - 1);
                self.scrolling.sought = Some(sought);
                window.request_animation_frame();
            }
            None => {}
        }
    }
}
