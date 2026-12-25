use super::wrap::{WrapProjection, visible_plain_line_range, visible_wrapped_line_range};
use gpui::{Pixels, px};
use smallvec::SmallVec;
use std::ops::Range;
use std::sync::Arc;

/// Lines the host hides and the space it keeps free in their place, for a
/// fold's own row or for content drawn between two lines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowGap {
    /// The line the gap is above. One past the last line is below the text.
    pub line: usize,
    /// How many lines are hidden, from `line` on.
    pub hidden: usize,
    pub height: Pixels,
}

impl RowGap {
    pub fn space(line: usize, height: Pixels) -> Self {
        Self {
            line,
            hidden: 0,
            height,
        }
    }

    pub fn fold(lines: Range<usize>, height: Pixels) -> Self {
        Self {
            line: lines.start,
            hidden: lines.len(),
            height,
        }
    }

    /// The first line below the gap.
    fn end(&self) -> usize {
        self.line + self.hidden
    }
}

/// A gap with what the gaps above it hide and add.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PlacedGap {
    /// Which one it is of those the host passed.
    index: usize,
    gap: RowGap,
    hidden_before: usize,
    height_before: Pixels,
}

/// The gaps of one text, in line order.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct RowGaps(Arc<[PlacedGap]>);

impl RowGaps {
    /// Keeps the gaps that fit a text of `line_count` lines and do not
    /// overlap an earlier one.
    pub(super) fn new(gaps: impl IntoIterator<Item = RowGap>, line_count: usize) -> Self {
        Self::place(gaps.into_iter().enumerate(), line_count)
    }

    fn place(gaps: impl Iterator<Item = (usize, RowGap)>, line_count: usize) -> Self {
        let (mut next_line, mut hidden_before, mut height_before) = (0, 0, Pixels::ZERO);
        let placed = gaps
            .filter_map(|(index, gap)| {
                if gap.line < next_line || gap.end() > line_count {
                    return None;
                }
                let placed = PlacedGap {
                    index,
                    gap: RowGap {
                        height: gap.height.max(Pixels::ZERO),
                        ..gap
                    },
                    hidden_before,
                    height_before,
                };
                next_line = gap.end();
                hidden_before += gap.hidden;
                height_before += placed.gap.height;
                Some(placed)
            })
            .collect();
        Self(placed)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = RowGap> {
        self.0.iter().map(|placed| placed.gap)
    }

    /// The gap that the host passed as number `index`, unless it did not fit
    /// or an edit removed it.
    pub(super) fn get(&self, index: usize) -> Option<RowGap> {
        Some(self.0[self.position(index)?].gap)
    }

    fn position(&self, index: usize) -> Option<usize> {
        self.0
            .binary_search_by_key(&index, |placed| placed.index)
            .ok()
    }

    /// The gaps after an edit replaced lines `old` by `new`: those below move
    /// with their lines. A gap inside the edit goes, since its lines did.
    pub(super) fn after_edit(
        &self,
        old: &Range<usize>,
        new: &Range<usize>,
        line_count: usize,
    ) -> Self {
        let above = self
            .0
            .partition_point(|placed| placed.gap.end() <= old.start);
        let (above, others) = self.0.split_at(above);
        let inside = others.partition_point(|placed| placed.gap.line < old.end);
        if inside == 0 && old.len() == new.len() {
            return self.clone();
        }
        let kept = above.iter().map(|placed| (placed.index, placed.gap));
        let moved = others[inside..].iter().map(|placed| {
            let line = placed.gap.line - old.end + new.end;
            (placed.index, RowGap { line, ..placed.gap })
        });
        Self::place(kept.chain(moved), line_count)
    }

    /// The last gap starting at or above `line`.
    fn at_or_above(&self, line: usize) -> Option<&PlacedGap> {
        let count = self.0.partition_point(|placed| placed.gap.line <= line);
        count.checked_sub(1).map(|index| &self.0[index])
    }

    /// The lines of the fold that hides `line`.
    pub(super) fn fold_at(&self, line: usize) -> Option<Range<usize>> {
        let gap = self.at_or_above(line)?.gap;
        (line < gap.end()).then(|| gap.line..gap.end())
    }

    pub(super) fn hides(&self, line: usize) -> bool {
        self.fold_at(line).is_some()
    }

    /// The first shown line from `line` on. One past the last line when all of
    /// them are hidden.
    pub(super) fn shown_from(&self, mut line: usize) -> usize {
        while let Some(fold) = self.fold_at(line) {
            line = fold.end;
        }
        line
    }

    /// The last shown line up to `line`.
    pub(super) fn shown_up_to(&self, mut line: usize) -> Option<usize> {
        while let Some(fold) = self.fold_at(line) {
            line = fold.start.checked_sub(1)?;
        }
        Some(line)
    }

    /// `lines` without the hidden ones.
    pub(super) fn shown(&self, lines: Range<usize>) -> LineRuns {
        let mut runs = LineRuns::default();
        let mut start = lines.start;
        let first = self
            .0
            .partition_point(|placed| placed.gap.end() <= lines.start);
        for placed in &self.0[first..] {
            if placed.gap.line >= lines.end {
                break;
            }
            if placed.gap.hidden == 0 {
                continue;
            }
            runs.push(start..placed.gap.line.max(start));
            start = placed.gap.end();
        }
        runs.push(start..lines.end);
        runs
    }
}

fn total_height<'a>(gaps: impl Iterator<Item = &'a PlacedGap>) -> Pixels {
    gaps.fold(Pixels::ZERO, |sum, placed| sum + placed.gap.height)
}

/// Runs of consecutive lines, in order. One, unless a fold hides lines
/// between them.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct LineRuns(SmallVec<[Range<usize>; 1]>);

impl LineRuns {
    pub(super) fn one(lines: Range<usize>) -> Self {
        let mut runs = Self::default();
        runs.push(lines);
        runs
    }

    fn push(&mut self, lines: Range<usize>) {
        if lines.start < lines.end {
            self.0.push(lines);
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = Range<usize>> {
        self.0.iter().cloned()
    }

    pub(super) fn lines(&self) -> impl Iterator<Item = usize> {
        self.iter().flatten()
    }

    pub(super) fn len(&self) -> usize {
        self.0.iter().map(Range::len).sum()
    }

    pub(super) fn contains(&self, line: usize) -> bool {
        self.0.iter().any(|run| run.contains(&line))
    }
}

/// Where the lines of a [`TextInput`](super::TextInput) sit, from the top of
/// its text. A cheap snapshot for whatever a host draws beside the text.
#[derive(Clone, Debug)]
pub struct LineGeometry {
    line_count: usize,
    line_height: Pixels,
    gaps: RowGaps,
    wrapped: Option<WrappedOffsets>,
}

/// A wrapped text's own offsets, gaps included.
#[derive(Clone, Debug)]
pub(super) struct WrappedOffsets {
    pub(super) offsets: Arc<[Pixels]>,
    pub(super) projection: WrapProjection,
}

impl LineGeometry {
    pub(super) fn new(
        line_count: usize,
        line_height: Pixels,
        gaps: RowGaps,
        wrapped: Option<WrappedOffsets>,
    ) -> Self {
        Self {
            line_count,
            line_height: if line_height > Pixels::ZERO {
                line_height
            } else {
                px(1.0)
            },
            gaps,
            wrapped: wrapped.filter(|wrapped| wrapped.offsets.len() == line_count),
        }
    }

    pub fn line_count(&self) -> usize {
        self.line_count
    }

    pub fn line_height(&self) -> Pixels {
        self.line_height
    }

    /// The top of `line`, or of the gap that hides it. One past the last line
    /// is the bottom of the text.
    pub fn line_top(&self, line: usize) -> Pixels {
        if line >= self.line_count {
            return self.text_bottom();
        }
        if let Some(wrapped) = &self.wrapped {
            return wrapped.offsets[line];
        }
        let Some(placed) = self.gaps.at_or_above(line) else {
            return self.line_height * line as f32;
        };
        if line < placed.gap.end() {
            return self.plain_gap_top(placed);
        }
        self.line_height * (line - placed.hidden_before - placed.gap.hidden) as f32
            + placed.height_before
            + placed.gap.height
    }

    /// The bottom of the last line, or of the fold that hides it.
    fn text_bottom(&self) -> Pixels {
        let Some(last) = self.line_count.checked_sub(1) else {
            return Pixels::ZERO;
        };
        match self.gaps.at_or_above(last) {
            Some(placed) if last < placed.gap.end() => self.line_top(last) + placed.gap.height,
            _ => self.line_bottom(last),
        }
    }

    /// The bottom of `line`, or the top of the gap that hides it.
    pub fn line_bottom(&self, line: usize) -> Pixels {
        let top = self.line_top(line);
        if line >= self.line_count || self.gaps.hides(line) {
            return top;
        }
        let rows = self
            .wrapped
            .as_ref()
            .map_or(1, |wrapped| wrapped.projection.rows_of_line(line));
        top + self.line_height * rows as f32
    }

    /// From the top of the first line to the bottom of the last. No height,
    /// where the lines would be, when `lines` is empty.
    pub fn lines_span(&self, lines: &Range<usize>) -> Range<Pixels> {
        let top = self.line_top(lines.start);
        if lines.is_empty() {
            return top..top;
        }
        top..self.line_bottom(lines.end - 1).max(top)
    }

    /// The shown line at `y`: the nearest above when `y` is in a gap, and the
    /// first or last one beyond the text.
    pub fn line_at(&self, y: Pixels) -> usize {
        let Some(last) = self.line_count.checked_sub(1) else {
            return 0;
        };
        let line = match &self.wrapped {
            Some(wrapped) => wrapped
                .offsets
                .partition_point(|&offset| offset <= y)
                .saturating_sub(1),
            None => self.plain_line_at(y),
        };
        self.shown_line_near(line.min(last))
    }

    fn plain_line_at(&self, y: Pixels) -> usize {
        let rows = |y: Pixels| (y / self.line_height).max(0.0) as usize;
        let above = self
            .gaps
            .0
            .partition_point(|placed| self.plain_gap_top(placed) <= y);
        let Some(placed) = above.checked_sub(1).map(|index| &self.gaps.0[index]) else {
            return rows(y);
        };
        let below = self.plain_gap_top(placed) + placed.gap.height;
        if y < below {
            // Hidden lines and gaps at the text's end resolve in the caller.
            let is_space = usize::from(placed.gap.hidden == 0);
            return placed.gap.line.saturating_sub(is_space);
        }
        placed.gap.end() + rows(y - below)
    }

    /// `line`, or for a hidden one the last shown line above its fold, or the
    /// first below when there is none.
    fn shown_line_near(&self, line: usize) -> usize {
        self.gaps.shown_up_to(line).unwrap_or_else(|| {
            let below = self.gaps.shown_from(line);
            below.min(self.line_count.saturating_sub(1))
        })
    }

    fn plain_gap_top(&self, placed: &PlacedGap) -> Pixels {
        self.line_height * (placed.gap.line - placed.hidden_before) as f32 + placed.height_before
    }

    /// Where the gap `index`, as passed to
    /// [`set_row_gaps`](super::TextInput::set_row_gaps), keeps its space.
    pub fn gap_span(&self, index: usize) -> Option<Range<Pixels>> {
        Some(self.placed_span(self.gaps.position(index)?))
    }

    /// Where the gap at `position` among those that are placed is.
    fn placed_span(&self, position: usize) -> Range<Pixels> {
        let placed = &self.gaps.0[position];
        let top = match &self.wrapped {
            None => self.plain_gap_top(placed),
            Some(_) if placed.gap.hidden > 0 => self.line_top(placed.gap.line),
            Some(_) if placed.gap.line < self.line_count => {
                // The line sits below every space above it, or in a fold that
                // starts below them.
                let spaces = self.gaps.0[position..]
                    .iter()
                    .take_while(|other| other.gap.line == placed.gap.line && other.gap.hidden == 0);
                self.line_top(placed.gap.line) - total_height(spaces)
            }
            Some(_) => {
                let spaces = self.gaps.0[..position]
                    .iter()
                    .rev()
                    .take_while(|other| other.gap.line == placed.gap.line);
                self.text_bottom() + total_height(spaces)
            }
        };
        top..top + placed.gap.height
    }

    /// `y` moved out of any gap it is in, down or up past the gap.
    pub(super) fn skip_gaps(&self, mut y: Pixels, down: bool) -> Pixels {
        let gaps = 0..self.gaps.0.len();
        let mut skip = |position: usize| {
            let span = self.placed_span(position);
            if span.contains(&y) {
                let height = span.end - span.start;
                y += if down { height } else { -height };
            }
        };
        if down {
            gaps.for_each(&mut skip);
        } else {
            gaps.rev().for_each(&mut skip);
        }
        y
    }

    /// The height of the whole text, gaps included.
    pub fn height(&self) -> Pixels {
        let below = self
            .gaps
            .0
            .iter()
            .rev()
            .take_while(|placed| placed.gap.line >= self.line_count);
        self.text_bottom() + total_height(below)
    }

    /// The shown lines in `view`, and perhaps one below it.
    pub fn lines_in(&self, view: &Range<Pixels>) -> impl Iterator<Item = usize> {
        let runs = self.lines_between(view.start, view.end, 0);
        runs.0.into_iter().flatten()
    }

    /// The shown lines from `top` to `bottom`, with `guard` rows either side.
    pub(super) fn lines_between(&self, top: Pixels, bottom: Pixels, guard: usize) -> LineRuns {
        if self.line_count == 0 {
            return LineRuns::default();
        }
        if self.gaps.is_empty() {
            return LineRuns::one(match &self.wrapped {
                Some(wrapped) => visible_wrapped_line_range(
                    &wrapped.offsets,
                    self.line_height,
                    top,
                    bottom,
                    guard,
                ),
                None => {
                    visible_plain_line_range(self.line_count, self.line_height, top, bottom, guard)
                }
            });
        }
        let guard = self.line_height * guard as f32;
        let first = self.line_at((top - guard).max(Pixels::ZERO));
        let last = self.line_at((bottom + guard).max(Pixels::ZERO));
        self.gaps.shown(first..last.max(first) + 1)
    }
}
