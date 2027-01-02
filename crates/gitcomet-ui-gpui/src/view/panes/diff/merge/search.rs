//! Searching in the merge. Every match is marked; one of them is selected, and
//! brought into view when the search goes to it.

use super::{MergeLayout, MergeVersion, MergeView, Pane};
use crate::kit::rope::Rope;
use crate::kit::text_runs::overlay_highlights;
use crate::kit::{LineGeometry, TextInput};
use crate::view::conflict_resolver::document::{MergeDocument, MergeInput, ResultLines};
use crate::view::panes::diff::diff_search::{DiffSearchMatcher, file_editor_search_ranges};
use crate::view::panes::diff::helpers::reveal_scroll_x;
use crate::view::rows::query_highlight_style;
use gpui::{App, Context, Entity, HighlightStyle, Pixels, ScrollHandle, Window, point, px};
use std::ops::Range;
use std::sync::Arc;

type Highlights = Vec<(Range<usize>, HighlightStyle)>;

/// How many frames the way to a match may take: its place in the line is only
/// known once that is laid out.
const ATTEMPTS: u8 = 4;

/// A match in one of the panes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct MergeMatch {
    pub(super) pane: Pane,
    pub(super) bytes: Range<usize>,
    /// The change it is in.
    change: Option<usize>,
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
    /// The sides are only on screen where nothing is decided.
    on_cards: bool,
}

impl MergeTexts {
    /// What the matches of a query depend on.
    pub(in crate::view) fn key(&self) -> (MergeVersion, bool) {
        (self.version.clone(), self.on_cards)
    }

    /// The matches to go through, `most` at the most, in the order of the
    /// file: all of the result, and those in a change of Local or Remote that
    /// can be seen and that the result does not say too.
    pub(in crate::view) fn matches(
        &self,
        matcher: &DiffSearchMatcher,
        most: usize,
    ) -> Vec<MergeMatch> {
        let result = &self.version.text;
        let rope = result.rope();
        let lines = ResultLines::of(&self.document, &rope);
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
            let found_there = MergeMatch {
                pane: Pane::Result,
                bytes,
                change: change.map(|_| index),
                row,
            };
            found.push((place, found_there));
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
            if self.on_cards && !self.document.needs_decision(index) {
                continue;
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
                let there = MergeMatch {
                    pane,
                    bytes,
                    change: Some(index),
                    row: lines.get(index).map_or(0, |own| own.start),
                };
                ((0, index, line), there)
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
    pub(super) fn current_in(&self, pane: Pane) -> Option<Range<usize>> {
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
    /// The change with the card it is on, where `bytes` are those of the text
    /// on the card.
    card: Option<usize>,
    /// Its line is in view. What is left is to scroll to its place there, for as
    /// many frames as this says.
    within_line: Option<u8>,
}

/// Scroll so that `wanted` is in the middle, unless it is in a view of this
/// `height` already.
fn scroll_to_middle(
    scroll: &ScrollHandle,
    lines: &LineGeometry,
    wanted: Range<Pixels>,
    height: Pixels,
    window: &Window,
) {
    let offset = scroll.offset();
    let top = -offset.y;
    if wanted.start >= top && wanted.end <= top + height {
        return;
    }
    let furthest = (lines.height() - height).max(px(0.0));
    let middle = (wanted.start + wanted.end - height) / 2.0;
    let top = window.pixel_snap(middle.clamp(px(0.0), furthest));
    scroll.set_offset(point(offset.x, -top));
}

impl MergeView {
    /// The texts as they are now, for a search.
    pub(in crate::view) fn texts(&self, cx: &App) -> Option<MergeTexts> {
        Some(MergeTexts {
            version: self.version(cx),
            document: self.document.clone()?,
            on_cards: self.layout() == MergeLayout::Cards,
        })
    }

    /// Where a match is to be seen. A card hides the lines that the result has
    /// there, which are those of a text on the card.
    fn seen_match(&self, found: &MergeMatch) -> Option<MergeMatch> {
        let index = found.change.filter(|&index| self.is_card(index));
        let Some(index) = index.filter(|_| found.pane == Pane::Result) else {
            return Some(found.clone());
        };
        let document = self.document.as_ref()?;
        let applied = document.decision(index)?.applied().next();
        let input = applied.map_or(MergeInput::Base, MergeInput::from);
        let lines = document.change(index)?.lines(input);
        let start = document.inputs().text(input)?.bytes(lines).start;
        let hidden = document.result_range(index)?.start;
        let there = |offset: usize| start + offset.saturating_sub(hidden);
        Some(MergeMatch {
            pane: Pane::of_input(input),
            bytes: there(found.bytes.start)..there(found.bytes.end),
            ..found.clone()
        })
    }

    /// Mark what `matcher` finds. The search is at `current`.
    pub(in crate::view) fn show_search(
        &mut self,
        matcher: Option<Arc<DiffSearchMatcher>>,
        current: Option<MergeMatch>,
        cx: &mut Context<Self>,
    ) {
        let current = current.and_then(|current| self.seen_match(&current));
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
        let Some(found) = self.seen_match(found) else {
            return;
        };
        let MergeMatch { pane, bytes, .. } = found;
        let card = found.change.filter(|&index| self.is_card(index));
        if card.is_none() {
            let text = self.input(pane).read(cx).text_snapshot();
            self.unfold_line(pane, text.row_for_offset(bytes.start), cx);
        }
        let (input, bytes) = match card.zip(pane.input()) {
            Some((index, text)) => {
                self.selected = Some(index);
                if text == MergeInput::Base && !self.card_shows_base(index) {
                    self.toggle_base_in_card(index, cx);
                }
                let Some(excerpt) = self.excerpt(text, index, cx) else {
                    return;
                };
                (excerpt.input.clone(), excerpt.own_bytes(bytes))
            }
            None => (self.input(pane).clone(), bytes),
        };
        input.update(cx, |input, cx| {
            input.set_selected_range(bytes.clone(), false, window, cx);
        });
        self.scrolling.aim.sought = Some(SoughtMatch {
            pane,
            bytes,
            card,
            within_line: None,
        });
        cx.notify();
    }

    /// The editor with a match, and what scrolls it.
    fn sought_editor(&self, sought: &SoughtMatch) -> Option<(&Entity<TextInput>, &ScrollHandle)> {
        let Some(index) = sought.card else {
            let pane = &self.panes[sought.pane.index()];
            return Some((&pane.input, &pane.scroll));
        };
        let excerpt = self.excerpts.get(&(index, sought.pane.input()?))?;
        Some((&excerpt.input, &excerpt.scroll))
    }

    /// Bring the text with a match on the card of change `index` into view, and
    /// all of the card if there is room for it.
    fn scroll_to_card(
        &self,
        index: usize,
        input: MergeInput,
        height: Pixels,
        window: &Window,
        cx: &App,
    ) {
        let card = self.placement.change(Pane::Result, index);
        let Some((card, lines)) = card.zip(self.placement.lines(Pane::Result)) else {
            return;
        };
        let text = self.card_text_span(index, input, cx);
        let wanted = match text {
            Some(text) if card.end - card.start > height => {
                card.start + text.start..card.start + text.end
            }
            _ => card,
        };
        let scroll = &self.panes[Pane::Result.index()].scroll;
        scroll_to_middle(scroll, lines, wanted, height, window);
    }

    /// Scroll the pane of the match that is looked for, if there is one. The
    /// other panes then follow that one.
    pub(super) fn scroll_to_sought(
        &mut self,
        heights: &[Pixels; super::scroll_map::PANES],
        window: &mut Window,
        cx: &App,
    ) {
        let Some(mut sought) = self.scrolling.aim.sought.take() else {
            return;
        };
        let Some((input, scroll)) = self.sought_editor(&sought) else {
            return;
        };
        let input = input.read(cx);
        let Some(attempts) = sought.within_line else {
            let line = input.text_snapshot().row_for_offset(sought.bytes.start);
            let lines = input.line_geometry(window);
            let span = lines.lines_span(&(line..line + 1));
            let pane = match sought.card.zip(sought.pane.input()) {
                Some((index, text)) => {
                    let height = self.card_sizes.rows(lines.line_count());
                    scroll_to_middle(scroll, &lines, span, height, window);
                    let height = heights[Pane::Result.index()];
                    self.scroll_to_card(index, text, height, window, cx);
                    Pane::Result
                }
                None => {
                    let height = heights[sought.pane.index()];
                    scroll_to_middle(scroll, &lines, span, height, window);
                    sought.pane
                }
            };
            // The other panes are to follow this one, also when it is in place
            // already.
            self.scrolling.leader = Some(pane);
            sought.within_line = Some(ATTEMPTS);
            self.scrolling.aim.sought = Some(sought);
            window.request_animation_frame();
            return;
        };

        let is_laid_out = if self.wraps() {
            // Its line can have more rows than there is room for.
            let row = input.cursor_vertical_span(sought.bytes.start);
            if let Some((top, bottom)) = row {
                let height = scroll.bounds().size.height;
                let lines = input.line_geometry(window);
                scroll_to_middle(scroll, &lines, top..bottom, height, window);
            }
            row.is_some()
        } else {
            let start = input.cursor_content_x(sought.bytes.start);
            let ends = start.zip(input.cursor_content_x(sought.bytes.end));
            if let Some((left, right)) = ends {
                let offset = scroll.offset();
                let width = scroll.bounds().size.width;
                let most = scroll.max_offset().x;
                if let Some(x) = reveal_scroll_x(left, right, width, most, offset.x) {
                    scroll.set_offset(point(x, offset.y));
                }
            }
            ends.is_some()
        };
        if !is_laid_out && attempts > 1 {
            sought.within_line = Some(attempts - 1);
            self.scrolling.aim.sought = Some(sought);
            window.request_animation_frame();
        }
    }
}
