//! Folds over the lines that no side changed. Every text hides the same ones,
//! so what is left stays side by side.

use super::{MergeDocument, MergeInput, MergeSide, lines_of};
use gitcomet_text::rope::Rope;
use std::ops::Range;

/// How many unchanged lines stay in view beside a change.
const CONTEXT: usize = 3;
/// A fold takes a row itself, so it hides two lines at least.
const FEWEST: usize = 2;
/// How many more lines a fold shows at a time.
const STEP: usize = 20;

/// Where to show more lines of a fold.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FoldEdge {
    Top,
    Bottom,
}

/// Unchanged lines that every text hides.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Fold {
    /// How many changes are above it.
    above: usize,
    /// Its lines in Local.
    lines: Range<usize>,
    /// Its first line in the result.
    in_result: usize,
}

impl Fold {
    pub fn changes_above(&self) -> usize {
        self.above
    }

    /// How many lines it hides.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Its lines in an input, or in the result.
    pub fn lines(&self, document: &MergeDocument, input: Option<MergeInput>) -> Range<usize> {
        let start = match input {
            None => self.in_result,
            Some(input) => {
                let start = |input| document.unchanged_lines(input, self.above).start;
                start(input) + self.lines.start - start(MergeInput::Local)
            }
        };
        start..start + self.len()
    }

    /// Whether so few lines are left that they are shown at once.
    pub fn is_short(&self) -> bool {
        self.len() <= STEP
    }
}

/// The folds of a merge, from the top, and what people opened.
#[derive(Clone, Debug, Default)]
pub struct Folds {
    folds: Vec<Fold>,
    /// Lines of Local to show although they are unchanged, in order.
    opened: Vec<Range<usize>>,
}

impl std::ops::Deref for Folds {
    type Target = [Fold];

    fn deref(&self) -> &Self::Target {
        &self.folds
    }
}

impl Folds {
    /// Fold the unchanged lines of `document`, whose changes have the lines
    /// `own` in `result`.
    ///
    /// `moved` says where the first line of a fold is in the result by now, if
    /// nobody touched its lines. The others are looked for. What was typed
    /// where a fold would be stays in view.
    pub fn update(
        &mut self,
        document: &MergeDocument,
        result: &Rope,
        own: &[Range<usize>],
        moved: impl Fn(usize) -> Option<usize>,
    ) {
        let before = std::mem::take(&mut self.folds);
        let mut known = before.iter().enumerate().peekable();
        for (above, lines) in unchanged(document, &self.opened) {
            while known
                .next_if(|(_, fold)| fold.lines.end <= lines.start)
                .is_some()
            {}
            // Some of its lines may have been opened since.
            let known = known
                .peek()
                .filter(|(_, fold)| fold.lines.start <= lines.start && lines.end <= fold.lines.end);
            let in_result = known.and_then(|&(index, fold)| {
                let first = moved(index)? + lines.start - fold.lines.start;
                debug_assert!(is_there(document, result, first, &lines));
                Some(first)
            });
            match in_result.or_else(|| find(document, result, own, above, &lines)) {
                Some(in_result) => self.folds.push(Fold {
                    above,
                    lines,
                    in_result,
                }),
                None => self.show(lines),
            }
        }
    }

    /// Forget the folds, and what was opened.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Show every line of a fold.
    pub fn open(&mut self, index: usize) {
        if let Some(fold) = self.folds.get(index) {
            self.show(fold.lines.clone());
        }
    }

    /// Show some more lines at one end of a fold.
    pub fn open_edge(&mut self, index: usize, edge: FoldEdge) {
        let Some(Range { start, end }) = self.folds.get(index).map(|fold| fold.lines.clone())
        else {
            return;
        };
        let shown = STEP.min(end - start);
        self.show(match edge {
            FoldEdge::Top => start..start + shown,
            FoldEdge::Bottom => end - shown..end,
        });
    }

    /// Show a line of an input, or of the result, with some lines around it.
    /// Returns whether it was hidden.
    pub fn open_line(
        &mut self,
        document: &MergeDocument,
        input: Option<MergeInput>,
        line: usize,
    ) -> bool {
        let below = self
            .folds
            .partition_point(|fold| fold.lines(document, input).start <= line);
        let fold = below.checked_sub(1).map(|index| &self.folds[index]);
        let Some((fold, hidden)) = fold
            .map(|fold| (fold, fold.lines(document, input)))
            .filter(|(_, hidden)| hidden.contains(&line))
        else {
            return false;
        };
        let line = fold.lines.start + line - hidden.start;
        self.show(line.saturating_sub(CONTEXT)..line + CONTEXT + 1);
        true
    }

    fn show(&mut self, lines: Range<usize>) {
        let first = self.opened.partition_point(|own| own.end < lines.start);
        let touching = self.opened[first..].partition_point(|own| own.start <= lines.end);
        let touching = first..first + touching;
        let all = self.opened[touching.clone()]
            .iter()
            .fold(lines, |all, own| {
                all.start.min(own.start)..all.end.max(own.end)
            });
        self.opened.splice(touching, [all]);
    }
}

/// The lines of Local that a fold can hide, each with the number of changes
/// above them. Nothing in a merge without a change.
fn unchanged(document: &MergeDocument, opened: &[Range<usize>]) -> Vec<(usize, Range<usize>)> {
    let last = document.changes().len();
    let mut found = Vec::new();
    let mut opened = opened.iter().peekable();
    for above in (0..=last).filter(|_| last > 0) {
        let run = document.unchanged_lines(MergeInput::Local, above);
        let mut start = run.start + if above > 0 { CONTEXT } else { 0 };
        let end = if above < last {
            run.end.saturating_sub(CONTEXT)
        } else {
            run.end
        };
        while start < end {
            while opened.next_if(|own| own.end <= start).is_some() {}
            let shown = opened.peek().filter(|own| own.start < end);
            let hidden = start..shown.map_or(end, |own| own.start);
            start = shown.map_or(end, |own| own.end);
            if hidden.len() >= FEWEST {
                found.push((above, hidden));
            }
        }
    }
    found
}

/// The first line in the result of `lines` in Local, which are below the change
/// `above` them: as far from there, or as far from the next change. One of the
/// two is right when text was typed only below them, or only above.
fn find(
    document: &MergeDocument,
    result: &Rope,
    own: &[Range<usize>],
    above: usize,
    lines: &Range<usize>,
) -> Option<usize> {
    let start = above.checked_sub(1).map_or(0, |above| own[above].end);
    let end = own.get(above).map_or_else(
        || lines_of(0..result.len(), result).end,
        |below| below.start,
    );
    let run = document.unchanged_lines(MergeInput::Local, above);
    let from_top = start + lines.start - run.start;
    let from_bottom = (end + lines.start).checked_sub(run.end);
    [Some(from_top), from_bottom]
        .into_iter()
        .flatten()
        .filter(|&first| first >= start && first + lines.len() <= end)
        .find(|&first| is_there(document, result, first, lines))
}

/// Whether the result says `lines` of Local from the line `first` on.
fn is_there(document: &MergeDocument, result: &Rope, first: usize, lines: &Range<usize>) -> bool {
    let row = |line: usize| result.line_range(line as u32);
    let own = row(first).start..row(first + lines.len() - 1).end;
    let says = |text: &str| {
        // The last line of a file can be without an ending.
        let mut rest = text.strip_suffix('\n').unwrap_or(text);
        let mut is_next = |chunk: &str| match rest.strip_prefix(chunk) {
            Some(after) => {
                rest = after;
                true
            }
            None => false,
        };
        result.chunks_in_range(own.clone()).all(&mut is_next) && rest.is_empty()
    };
    let inputs = document.inputs();
    let local = inputs.side(MergeSide::Local);
    says(local.slice(lines)) || says(&inputs.lines_text(MergeInput::Local, lines))
}
