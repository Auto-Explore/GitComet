//! Taking over the conflicts as a file marks them, where that is not how the
//! merge has them.

use super::file::Marked;
use super::{Adopted, Stretch};
use crate::document::align::ChangeRows;
use crate::document::build::InputLines;
use crate::document::line_map::LineMap;
use crate::document::{ChangeOrigin, MergeDocument, MergeInput, MergeSide};
use std::collections::HashSet;
use std::ops::Range;

/// Equal lines beside a conflict that say where it is in the base.
const LINES_BESIDE: usize = 1 << 10;

/// The part of `lines` that is among `free` ones, or the nearest place there.
fn within(lines: Range<usize>, free: &Range<usize>) -> Range<usize> {
    let start = lines.start.clamp(free.start, free.end);
    start..lines.end.clamp(start, free.end)
}

/// The text of a stretch in every input, line by line.
struct StretchText<'a> {
    /// Which lines they are.
    lines: &'a InputLines,
    text: [Vec<&'a str>; MergeInput::ALL.len()],
    to_base: [LineMap; 2],
}

impl<'a> StretchText<'a> {
    fn new(document: &'a MergeDocument, lines: &'a InputLines) -> Self {
        let text = MergeInput::ALL.map(|input| {
            let text = document.lines_of(input, lines.of(input));
            text.collect::<Vec<_>>()
        });
        let to_base = MergeSide::ALL.map(|side| {
            let own = &text[MergeInput::from(side) as usize];
            let base = &text[MergeInput::Base as usize];
            LineMap::new(own.iter().copied(), base.iter().copied())
        });
        Self {
            lines,
            text,
            to_base,
        }
    }

    fn slice(&self, input: MergeInput, lines: Range<usize>) -> &[&'a str] {
        let first = self.lines.of(input).start;
        &self.text[input as usize][lines.start - first..lines.end - first]
    }

    /// Where an input says `section` among its `free` lines, as near to the
    /// line `near` as possible.
    fn find(
        &self,
        input: MergeInput,
        section: &str,
        free: &Range<usize>,
        near: usize,
    ) -> Option<Range<usize>> {
        let section: Vec<_> = section.lines().collect();
        let near = near.clamp(free.start, free.end);
        let places = (0..=free.len()).flat_map(|away| [near.checked_sub(away), Some(near + away)]);
        let mut places = places
            .flatten()
            .filter(|place| (free.start..=free.end).contains(place));
        let is_there = |&place: &usize| self.slice(input, place..free.end).starts_with(&section);
        let start = places.find(is_there)?;
        Some(start..start + section.len())
    }

    /// The base lines of a conflict that is about these ones of the sides. The
    /// file may say what they are, as `section`, but not where. `free` are
    /// those that no conflict above it has.
    fn base_of(
        &self,
        sides: &[Range<usize>; 2],
        section: Option<&str>,
        free: &Range<usize>,
    ) -> Range<usize> {
        let start = self.place(sides.each_ref().map(|lines| lines.start), false);
        let end = self.place(sides.each_ref().map(|lines| lines.end), true);
        let near = within(start..end, free);
        section
            .and_then(|section| self.find(MergeInput::Base, section, free, near.start))
            .unwrap_or(near)
    }

    /// The place in the base where a conflict starts or ends that does so at
    /// `lines` of the sides. Outside of it one of them says the same as the
    /// base.
    fn place(&self, lines: [usize; 2], is_end: bool) -> usize {
        let base = &self.lines.base;
        let candidates = MergeSide::ALL.into_iter().flat_map(|side| {
            let input = side.into();
            let own = self.lines.of(input);
            let line = lines[side as usize];
            let places = self.to_base[side as usize].places(line - own.start);
            [*places.start(), *places.end()].map(|place| {
                let place = base.start + place;
                let is_equal = |(own, base): &(&&str, &&str)| own == base;
                let count = if is_end {
                    let own = self.slice(input, line..own.end).iter();
                    let below = own.zip(self.slice(MergeInput::Base, place..base.end));
                    below.take(LINES_BESIDE).take_while(is_equal).count()
                } else {
                    let own = self.slice(input, own.start..line).iter().rev();
                    let base = self.slice(MergeInput::Base, base.start..place).iter().rev();
                    own.zip(base)
                        .take(LINES_BESIDE)
                        .take_while(is_equal)
                        .count()
                };
                (count, place)
            })
        });
        // What could be on either side of the place is part of the conflict.
        let best = candidates.max_by_key(|&(count, place)| {
            let outside = if is_end { place } else { base.end - place };
            (count, outside)
        });
        best.map_or(base.start, |(_, place)| place)
    }
}

/// What a marked conflict is about.
pub(super) struct MarkedLines {
    lines: InputLines,
    /// Whether it still says what the sides have there.
    pub(super) is_unedited: bool,
}

/// What is left of some lines below others.
fn below(lines: &InputLines, free: &InputLines) -> InputLines {
    InputLines::new(|input| lines.of(input).end..free.of(input).end)
}

impl Adopted<'_> {
    /// The lines of every conflict that is marked in a stretch, from the top.
    pub(super) fn lines_of_marks(&self, stretch: &Stretch) -> Vec<MarkedLines> {
        let text = StretchText::new(self.document, &stretch.lines);
        // Those that no conflict above has.
        let mut free = stretch.lines.clone();
        let marked = &self.file.marked[self.file.marked_in(&stretch.pieces())];
        let marks = marked.iter().map(|marked| {
            let own = self.lines_of_mark(marked, &text, &free);
            free = below(&own.lines, &free);
            own
        });
        marks.collect()
    }

    /// Take the conflicts as the file marks them, with what was decided about
    /// one side of them, and what is between them as changes of their own.
    pub(super) fn push_as_marked(&mut self, stretch: &Stretch, marks: Vec<MarkedLines>) {
        let inputs = &self.document.inputs;
        let pieces = stretch.pieces();
        // The lines and the pieces that are not in the document yet.
        let mut free = stretch.lines.clone();
        let mut next = pieces.start;
        let marked = &self.file.marked[self.file.marked_in(&pieces)];
        for (marked, own) in marked.iter().zip(marks) {
            let MarkedLines { lines, is_unedited } = own;
            let own = marked.piece..marked.piece + 1;
            let above = InputLines::new(|input| free.of(input).start..lines.of(input).start);
            self.push_between(above, next..own.start);
            free = below(&lines, &free);
            next = own.end;

            let mut origin = lines.origin(inputs);
            if is_unedited && origin != ChangeOrigin::Both {
                origin = ChangeOrigin::Conflict;
            }
            let mut change = lines.change(origin, false);
            let rows = ChangeRows::new(&change, inputs);
            change.whitespace_only = rows.differ_only_in_whitespace(&(0..rows.len()));
            let conflict = Stretch::new(vec![change], lines, &own);
            if is_unedited {
                self.put(&own, |adopted| adopted.push_fresh(&conflict, marked.begun));
            } else {
                self.push_typed(&conflict, own);
            }
        }
        self.push_between(free, next..pieces.end);
    }

    /// Which of the `free` lines of a stretch a marked conflict is about.
    fn lines_of_mark(
        &self,
        marked: &Marked,
        text: &StretchText<'_>,
        free: &InputLines,
    ) -> MarkedLines {
        let [start, end] = [marked.piece, marked.piece + 1]
            .map(|piece| self.texts.sides.each_ref().map(|side| side.lines_at(piece)));
        let found = MergeSide::ALL.map(|side| {
            let section = self.file.side(marked, side);
            let near = *start[side as usize].end();
            text.find(side.into(), section, free.of(side.into()), near)
        });
        let is_unedited = found.iter().all(Option::is_some);
        let sides = match found {
            [Some(local), Some(remote)] => [local, remote],
            // Lines that the file does not have there may have been in it.
            _ => MergeSide::ALL.map(|side| {
                let near = *start[side as usize].start()..*end[side as usize].end();
                within(near, free.of(side.into()))
            }),
        };
        let base = text.base_of(&sides, self.file.base(marked), &free.base);
        let [local, remote] = sides;
        MarkedLines {
            lines: InputLines {
                base,
                local,
                remote,
            },
            is_unedited,
        }
    }

    /// Lines above, between or below marked conflicts, with changes that end
    /// where those start.
    fn push_between(&mut self, lines: InputLines, pieces: Range<usize>) {
        let texts = self.texts;
        let between = Stretch::new(self.document.changes_in(&lines), lines, &pieces);
        for part in between.parts(|below, lines| texts.places(&between, below, lines)) {
            self.push(part);
        }
    }

    /// Whether the file has these pieces as a tool wrote them that knows
    /// nothing of this merge, so that nobody decided anything there.
    pub(super) fn is_as_written(&self, stretch: &Stretch, pieces: &Range<usize>) -> bool {
        let marked = &self.file.marked[self.file.marked_in(pieces)];
        let is_marked = |piece: &usize| {
            let place = marked.binary_search_by_key(piece, |marked| marked.piece);
            place.is_ok()
        };
        // Every line is one of a side, and in a conflict of the right one.
        let [local, remote] = self.texts.sides.each_ref().map(|side| side.others(pieces));
        let is_typed = |piece: &usize| remote.binary_search(piece).is_ok();
        if local.iter().any(is_typed) || local.iter().chain(&remote).any(is_marked) {
            return false;
        }
        // Lines that are not there are those that this merge replaces, too.
        let is_replaced = |side: MergeSide| {
            let places = &self.texts.sides[side as usize];
            stretch.changes.iter().all(|change| {
                change.origin.only_side() == Some(side.other())
                    || places.missing(change.lines(side.into())).next().is_none()
            })
        };
        let is_removed = |below: usize| {
            let [local, remote] = MergeSide::ALL.map(|side| {
                let lines = stretch.unchanged(side.into(), below);
                let missing = self.texts.sides[side as usize].missing(&lines);
                let missing = missing.map(|line| line - lines.start);
                missing.collect::<HashSet<_>>()
            });
            !local.is_disjoint(&remote)
        };
        MergeSide::ALL.into_iter().all(is_replaced) && !(0..=stretch.changes.len()).any(is_removed)
    }
}
