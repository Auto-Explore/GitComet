//! Opening a file that already has a text: one that was resolved in part
//! before, by hand or by another tool.
//!
//! The file is compared with both sides, each time with that side in place of
//! every conflict that it marks, and with the text that the merge starts with.
//! A change ends in the file where all of them agree on what is above and what
//! is below. Tools do not agree on which lines belong together, so that place
//! can be some unchanged lines away from the change, or below other changes.
//!
//! What the file says stays, whatever that is. Only where it still marks a
//! conflict, or says what a side does, somebody can decide or decide again.

mod compare;
mod decided;
mod file;
mod marks;

use super::build::{Builder, InputLines, Part};
use super::marked::{KeptText, Mark};
use super::{ChangeDecision, MarkedConflicts, MergeChange, MergeDocument, MergeInput};
use compare::Comparisons;
use decided::Decided;
use file::FileText;
use std::ops::{Range, RangeInclusive};
use std::sync::Arc;

/// Changes that only have a place in the file together, and which one.
struct Stretch {
    changes: Vec<MergeChange>,
    /// Which one of the document the first is. They can be others.
    first: Option<usize>,
    /// Their lines, with the unchanged ones above and below that belong to
    /// them.
    lines: InputLines,
    /// Which pieces of the file can be the first, and which can be the next
    /// one below it. No text of the merge has those between.
    start: RangeInclusive<usize>,
    end: RangeInclusive<usize>,
}

impl Stretch {
    /// Some changes that these pieces of the file are about.
    fn new(changes: Vec<MergeChange>, lines: InputLines, pieces: &Range<usize>) -> Self {
        Self {
            changes,
            first: None,
            lines,
            start: pieces.start..=pieces.start,
            end: pieces.end..=pieces.end,
        }
    }

    /// The parts of it that have a place of their own in the file, from the
    /// top. `places` says which one that is below so many of the unchanged
    /// lines above a change, if there is any.
    fn parts(&self, places: impl Fn(usize, usize) -> Option<RangeInclusive<usize>>) -> Vec<Self> {
        let mut parts = Vec::new();
        // Where the next part starts: its first change, how many of the lines
        // above that are not in it, and its place.
        let mut start: Option<(usize, usize, RangeInclusive<usize>)> = None;
        for below in 0..=self.changes.len() {
            let count = self.unchanged(MergeInput::Local, below).len();
            let place = |lines| {
                let is_start = below == 0 && lines == 0;
                let is_end = below == self.changes.len() && lines == count;
                let place = places(below, lines)
                    .or_else(|| is_start.then(|| self.start.clone()))
                    .or_else(|| is_end.then(|| self.end.clone()))?;
                Some((below, lines, place))
            };
            let Some(end) = (0..=count).find_map(place) else {
                continue;
            };
            let next = (0..=count).rev().find_map(place);
            if let Some((first, above, start)) = std::mem::replace(&mut start, next) {
                let line = |input, below, lines| {
                    let unchanged = self.unchanged(input, below);
                    // There is none in a base that does not exist.
                    unchanged.end.min(unchanged.start + lines)
                };
                parts.push(Self {
                    changes: self.changes[first..below].to_vec(),
                    first: self.first.map(|own| own + first),
                    lines: InputLines::new(|input| {
                        line(input, first, above)..line(input, below, end.1)
                    }),
                    start,
                    end: end.2,
                });
            }
        }
        parts
    }

    /// The unchanged lines above a change, or below all of them.
    fn unchanged(&self, input: MergeInput, below: usize) -> Range<usize> {
        let all = self.lines.of(input);
        let above = below.checked_sub(1).map(|above| &self.changes[above]);
        let below = self.changes.get(below);
        above.map_or(all.start, |change| change.lines(input).end)
            ..below.map_or(all.end, |change| change.lines(input).start)
    }

    /// Leave the pieces above `piece` to the stretch above. Lines that no text
    /// has can belong to either.
    fn keep_below(&mut self, piece: usize) {
        for places in [&mut self.start, &mut self.end] {
            *places = piece.max(*places.start())..=piece.max(*places.end());
        }
    }

    /// Every piece that can belong to it.
    fn pieces(&self) -> Range<usize> {
        *self.start.start()..*self.end.end()
    }

    /// Only those that have to.
    fn inner_pieces(&self) -> Range<usize> {
        let start = *self.start.end();
        start..start.max(*self.end.start())
    }
}

impl MergeDocument {
    /// This document with an existing text of the file as its result.
    ///
    /// `fresh` is the text the document starts with. Conflicts the file still
    /// marks are undecided, and a change whose text is that of a side is
    /// decided for that side. Whatever else is in the file stays as it is.
    pub fn adopt(&self, fresh: &str, text: &str) -> (Self, String, MarkedConflicts) {
        self.adopt_from(None, fresh, text)
    }

    /// The same for a text that `before` wrote. What was decided there about one
    /// side of a conflict that is still open goes along, since no marker says
    /// that.
    pub(super) fn adopt_from(
        &self,
        before: Option<&Self>,
        fresh: &str,
        text: &str,
    ) -> (Self, String, MarkedConflicts) {
        let versions = MergeInput::ALL.into_iter();
        let versions = versions.filter_map(|input| Some(&**self.inputs.text(input)?.text()));
        let versions: Vec<_> = versions.collect();
        let file = FileText::new(text, &versions, self.marker_size, before);
        let texts = Comparisons::new(self, fresh, &file);
        let mut adopted = Adopted::new(self, &file, &texts);
        let all = InputLines::new(|input| {
            let text = self.inputs.text(input);
            0..text.map_or(0, |text| text.line_count())
        });
        let pieces = 0..file.piece_count();
        let mut all = Stretch::new(self.state.changes.to_vec(), all, &pieces);
        all.first = Some(0);
        for part in all.parts(|below, lines| texts.places(&all, below, lines)) {
            adopted.push(part);
        }
        adopted.finish()
    }

    fn lines_of(&self, input: MergeInput, lines: &Range<usize>) -> std::str::Lines<'_> {
        let text = self.inputs.text(input);
        text.map_or("", |text| text.slice(lines)).lines()
    }
}

/// The document that takes over the text of a file, from top to bottom.
struct Adopted<'a> {
    document: &'a MergeDocument,
    file: &'a FileText<'a>,
    texts: &'a Comparisons,
    /// The first piece that is not in it yet.
    next: usize,
    builder: Builder<'a>,
    marks: Vec<Mark>,
    kept: Vec<KeptText>,
    /// Whether it ends with what the merge starts with, and not with text of
    /// the file.
    ends_anew: bool,
}

impl<'a> Adopted<'a> {
    fn new(document: &'a MergeDocument, file: &'a FileText<'a>, texts: &'a Comparisons) -> Self {
        let capacity = file.bytes(&(0..file.piece_count())).len();
        let marks = file.marked.iter().map(|marked| Mark {
            bytes: marked.bytes(),
            changes: 0..0,
        });
        Self {
            document,
            file,
            texts,
            next: 0,
            builder: Builder::new(&document.inputs, capacity),
            marks: marks.collect(),
            kept: Vec::new(),
            ends_anew: false,
        }
    }

    fn push(&mut self, mut stretch: Stretch) {
        stretch.keep_below(self.next);
        if let Some(decided) = self.find_decided(&stretch) {
            return self.push_decided(&stretch, decided);
        }
        let marked = &self.file.marked[self.file.marked_in(&stretch.pieces())];
        let inner = stretch.inner_pieces();
        let (Some(first), Some(last)) = (marked.first(), marked.last()) else {
            return self.push_unmarked(&stretch);
        };
        let pieces = inner.start.min(first.piece)..inner.end.max(last.piece + 1);
        let is_as_written = self.is_as_written(&stretch, &pieces);
        let is_begun = marked.iter().any(|marked| marked.begun.is_begun());
        // What somebody has begun to decide stays the conflict that it was, as
        // long as it can be told from the lines around it.
        let begun = match marked {
            [only] => only.begun,
            _ => ChangeDecision::default(),
        };
        let marks = (is_begun || !is_as_written).then(|| self.lines_of_marks(&stretch));
        match marks {
            Some(marks) if !is_as_written || marks.iter().all(|mark| mark.is_unedited) => {
                self.push_as_marked(&stretch, marks);
            }
            _ => self.put(&pieces, |own| own.push_fresh(&stretch, begun)),
        }
    }

    /// A stretch with something typed, and without marked conflicts.
    fn push_unmarked(&mut self, stretch: &Stretch) {
        let Some(parts) = self.parts_as_in_fresh(stretch) else {
            return self.push_typed(stretch, stretch.pieces());
        };
        for (part, decided) in parts {
            match decided {
                Some(decided) => self.push_decided(&part, decided),
                None => self.push_typed(&part, part.pieces()),
            }
        }
    }

    /// The parts of a stretch in a text that somebody made of the one that the
    /// merge starts with, whatever the sides have there. `None` when it was made
    /// in another way, which leaves lines of a side between them.
    fn parts_as_in_fresh(&self, stretch: &Stretch) -> Option<Vec<(Stretch, Option<Decided>)>> {
        let texts = self.texts;
        let all = stretch.pieces();
        let mut next = all.start;
        let mut parts = Vec::new();
        for mut part in stretch.parts(|below, lines| texts.places_in_fresh(stretch, below, lines)) {
            part.keep_below(next);
            let decided = self.find_decided(&part);
            let own = match &decided {
                Some(decided) => decided.pieces.clone(),
                None => part.pieces(),
            };
            if texts.has_lines_of_a_side(&(next..own.start)) {
                return None;
            }
            next = own.end;
            parts.push((part, decided));
        }
        (!texts.has_lines_of_a_side(&(next..all.end))).then_some(parts)
    }

    /// Take over the text of the file up to some pieces, and put something in
    /// for those.
    fn put(&mut self, pieces: &Range<usize>, put: impl FnOnce(&mut Self)) {
        self.keep_until(pieces.start);
        let first = self.builder.change_count();
        put(self);
        for mark in &mut self.marks[self.file.marked_in(pieces)] {
            mark.changes = first..self.builder.change_count();
        }
        self.next = pieces.end;
    }

    /// One change with the text that the file has for the stretch.
    fn push_typed(&mut self, stretch: &Stretch, pieces: Range<usize>) {
        let change = match &stretch.changes[..] {
            [change] if change.local == stretch.lines.local => change.clone(),
            _ => {
                let origin = stretch.lines.origin(&self.document.inputs);
                stretch.lines.change(origin, false)
            }
        };
        let decision = ChangeDecision::for_text(change.origin, None);
        let bytes = self.file.bytes(&pieces);
        self.put(&pieces, |own| own.keep_change(change, decision, bytes));
    }

    /// The stretch as the merge starts it, but for what was decided about one
    /// side of its conflicts.
    fn push_fresh(&mut self, stretch: &Stretch, begun: ChangeDecision) {
        let inputs = &self.document.inputs;
        let input = inputs.unchanged();
        for (index, change) in stretch.changes.iter().enumerate() {
            let above = stretch.unchanged(input, index);
            self.builder.push_text(&inputs.lines_text(input, &above));
            self.builder.push_change(&if change.is_conflict() {
                Part::new(change.clone(), begun, None)
            } else {
                Part::automatic(change.clone())
            });
        }
        let below = stretch.unchanged(input, stretch.changes.len());
        self.builder.push_text(&inputs.lines_text(input, &below));
        self.ends_anew = true;
    }

    /// Take over the lines above a piece that belong to no change.
    fn keep_until(&mut self, piece: usize) {
        self.keep(self.file.bytes(&(self.next..piece)));
        self.next = piece;
    }

    fn keep(&mut self, bytes: Range<usize>) {
        self.note_kept(&bytes);
        self.builder.push_text(self.file.slice(bytes));
    }

    fn keep_change(&mut self, change: MergeChange, decision: ChangeDecision, bytes: Range<usize>) {
        self.note_kept(&bytes);
        let text = Some(self.file.slice(bytes));
        self.builder.push_change(&Part::new(change, decision, text));
    }

    /// The text of the file that comes next.
    fn note_kept(&mut self, bytes: &Range<usize>) {
        if bytes.is_empty() {
            return;
        }
        self.ends_anew = false;
        match self.kept.last_mut() {
            Some(last) if last.bytes.end == bytes.start => last.bytes.end = bytes.end,
            _ => self.kept.push(KeptText {
                bytes: bytes.clone(),
                start: self.builder.len(),
            }),
        }
    }

    fn finish(mut self) -> (MergeDocument, String, MarkedConflicts) {
        self.keep_until(self.file.piece_count());
        if self.ends_anew {
            self.builder.end_like_inputs();
        }
        let (mut state, text) = self.builder.finish();
        let own = &self.document.state;
        state.compared = Arc::clone(&own.compared);
        state.alignments = Arc::clone(&own.alignments);
        if state.changes == own.changes {
            state.changes = Arc::clone(&own.changes);
        }
        let document = MergeDocument {
            inputs: Arc::clone(&self.document.inputs),
            state,
            marker_size: self.document.marker_size,
        };
        let literal = self.file.literal.iter().map(|bytes| Mark {
            bytes: bytes.clone(),
            changes: 0..0,
        });
        self.marks.extend(literal);
        self.marks.sort_by_key(|mark| mark.bytes.start);
        let marked = MarkedConflicts::new(self.marks, self.kept, self.file.style());
        (document, text, marked)
    }
}
