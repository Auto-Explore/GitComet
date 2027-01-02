//! How the texts of a merge compare to a file.

use super::Stretch;
use super::file::FileText;
use crate::document::line_map::LineMap;
use crate::document::{MergeDocument, MergeInput, MergeSide};
use std::collections::HashMap;
use std::ops::{Range, RangeInclusive};

/// A text of the merge, line by line.
#[derive(Default)]
struct OwnText<'a> {
    lines: Vec<&'a str>,
    /// The lines of every change.
    changes: Vec<Range<usize>>,
}

impl<'a> OwnText<'a> {
    fn of_side(side: MergeSide, document: &'a MergeDocument) -> Self {
        let changes = document.state.changes.iter();
        Self {
            lines: document.inputs.side(side).text().lines().collect(),
            changes: changes
                .map(|change| change.lines(side.into()).clone())
                .collect(),
        }
    }

    /// The text that the merge starts with, but with a name in place of every
    /// open conflict.
    fn fresh(document: &MergeDocument, text: &'a str, names: &'a [String]) -> Self {
        let mut own = Self::default();
        let mut names = names.iter();
        let mut position = 0;
        for record in document.state.records.iter() {
            let start = position + record.gap;
            own.lines.extend(text[position..start].lines());
            position = start + record.len;
            let first = own.lines.len();
            if record.is_open_conflict() {
                own.lines.extend(names.next().map(String::as_str));
            } else {
                own.lines.extend(text[start..position].lines());
            }
            own.changes.push(first..own.lines.len());
        }
        own.lines.extend(text[position..].lines());
        own
    }
}

/// Gives conflicts whose sides say the same the same name, one that is no line
/// of any text: those have no NUL in them.
#[derive(Default)]
struct Names<'a>(HashMap<[Vec<&'a str>; 2], usize>);

impl<'a> Names<'a> {
    fn of(&mut self, sides: [&'a str; 2]) -> String {
        let next = self.0.len();
        let sides = sides.map(|side| side.lines().collect());
        format!("\0{}", self.0.entry(sides).or_insert(next))
    }
}

/// Where the same names are in two lists, as far as they are in the same order.
/// Only those count that both have equally often: nobody can say from the names
/// alone which of several is missing in one of them.
fn shared_names(own: &[String], other: &[String]) -> Vec<(usize, usize)> {
    let mut counts: HashMap<&str, [usize; 2]> = HashMap::new();
    for (list, names) in [own, other].into_iter().enumerate() {
        for name in names {
            counts.entry(name).or_default()[list] += 1;
        }
    }
    let [own, other] = [own, other].map(|names| {
        let names = names.iter().map(String::as_str).enumerate();
        names
            .filter(|(_, name)| counts[name][0] == counts[name][1])
            .collect::<Vec<_>>()
    });
    let map = LineMap::new(
        own.iter().map(|&(_, name)| name),
        other.iter().map(|&(_, name)| name),
    );
    let own = own.iter().enumerate();
    own.filter_map(|(line, &(position, _))| Some((position, other[map.line(line)?].0)))
        .collect()
}

/// One text of the merge beside the file, with what that text says in place of
/// every marked conflict.
pub(super) struct Comparison {
    /// From the lines of the text to those of the file, and back.
    to_file: LineMap,
    to_text: LineMap,
    /// The piece of the file that each of its lines is in.
    pieces: Vec<usize>,
    piece_count: usize,
}

impl Comparison {
    /// `marks` are what the text says in place of the marked conflicts, and
    /// `anchors` which of those are a change of the merge.
    fn new<'a>(
        text: &OwnText<'_>,
        file: &FileText<'a>,
        marks: impl Iterator<Item = &'a str>,
        anchors: &[(usize, usize)],
    ) -> Self {
        let (mut lines, mut pieces) = (Vec::new(), Vec::new());
        let mut marked = file.marked.iter().zip(marks).peekable();
        for piece in 0..file.piece_count() {
            match marked.next_if(|(marked, _)| marked.piece == piece) {
                Some((_, text)) => lines.extend(text.lines()),
                None => lines.push(file.line(piece)),
            }
            pieces.resize(lines.len(), piece);
        }
        let anchors = anchors.iter().map(|&(change, mark)| {
            let own = text.changes[change].clone();
            let start = pieces.partition_point(|&piece| piece < file.marked[mark].piece);
            let end = start + own.len();
            (own, start..end)
        });
        let to_file = LineMap::anchored(&text.lines, &lines, anchors);
        Self {
            to_text: to_file.reversed(),
            to_file,
            pieces,
            piece_count: file.piece_count(),
        }
    }

    /// The places in the file that can be the one above `line`: the first and
    /// the last. The last is above the first when a marked conflict goes on
    /// there.
    fn places(&self, line: usize) -> (usize, usize) {
        let places = self.to_file.places(line);
        let last_above = places.start().checked_sub(1);
        let first = last_above.map_or(0, |line| self.pieces[line] + 1);
        let last = self.pieces.get(*places.end()).copied();
        (first, last.unwrap_or(self.piece_count))
    }

    /// Which lines of the text can be the first below the top of a piece.
    pub(super) fn lines_at(&self, piece: usize) -> RangeInclusive<usize> {
        let line = self.pieces.partition_point(|&own| own < piece);
        self.to_text.places(line)
    }

    /// The pieces among these ones with lines that the text does not have
    /// there.
    pub(super) fn others(&self, pieces: &Range<usize>) -> Vec<usize> {
        let line = |piece| self.pieces.partition_point(|&own| own < piece);
        let lines = line(pieces.start)..line(pieces.end);
        let mut others: Vec<_> = self
            .to_text
            .own_lines(&lines)
            .map(|line| self.pieces[line])
            .collect();
        others.dedup();
        others
    }

    /// The lines among these ones of the text that the file does not have
    /// there.
    pub(super) fn missing<'a>(
        &'a self,
        lines: &'a Range<usize>,
    ) -> impl Iterator<Item = usize> + 'a {
        self.to_file.own_lines(lines)
    }
}

/// How the sides, and the text that the merge starts with, compare to a file.
pub(super) struct Comparisons {
    pub(super) sides: [Comparison; 2],
    fresh: Comparison,
    gaps: Vec<Gap>,
}

/// The unchanged lines above a change, or below all of them.
struct Gap {
    /// The first one in Local, and in the text that the merge starts with.
    local: usize,
    fresh: usize,
}

impl Comparisons {
    pub(super) fn new(document: &MergeDocument, fresh: &str, file: &FileText<'_>) -> Self {
        let mut names = Names::default();
        let (changes, conflicts): (Vec<_>, Vec<_>) = document
            .open_conflicts()
            .map(|(index, change)| {
                let lines = |side: MergeSide| {
                    let text = document.inputs.side(side);
                    text.slice(change.lines(side.into()))
                };
                (index, names.of(MergeSide::ALL.map(lines)))
            })
            .unzip();
        let marks = file.marked.iter();
        let marks: Vec<_> = marks
            .map(|marked| names.of(MergeSide::ALL.map(|side| file.side(marked, side))))
            .collect();
        // What is marked the way this merge would do it is that conflict,
        // whatever is around it.
        let anchors: Vec<_> = shared_names(&conflicts, &marks)
            .into_iter()
            .map(|(conflict, mark)| (changes[conflict], mark))
            .collect();
        let sides = MergeSide::ALL.map(|side| {
            let marks = file.marked.iter().map(|marked| file.side(marked, side));
            Comparison::new(&OwnText::of_side(side, document), file, marks, &anchors)
        });
        let own = OwnText::fresh(document, fresh, &conflicts);
        let marks = marks.iter().map(String::as_str);
        let changes = document.state.changes.iter().zip(&own.changes);
        let below = changes.map(|(change, fresh)| Gap {
            local: change.local.end,
            fresh: fresh.end,
        });
        let gaps = [Gap { local: 0, fresh: 0 }].into_iter().chain(below);
        Self {
            sides,
            fresh: Comparison::new(&own, file, marks, &anchors),
            gaps: gaps.collect(),
        }
    }

    /// Whether some pieces of the file have lines of a side that the merge does
    /// not start with there. Nobody typed those.
    pub(super) fn has_lines_of_a_side(&self, pieces: &Range<usize>) -> bool {
        let sides = self.sides.each_ref().map(|side| side.others(pieces));
        let is_typed = |piece: &usize| sides.iter().all(|side| side.binary_search(piece).is_ok());
        !self.fresh.others(pieces).iter().all(is_typed)
    }

    /// The places in the file for the one below `lines` of the unchanged lines
    /// above the change `below` of a stretch, if all texts have one in common.
    pub(super) fn places(
        &self,
        stretch: &Stretch,
        below: usize,
        lines: usize,
    ) -> Option<RangeInclusive<usize>> {
        let sides = self.sides.iter().zip(MergeSide::ALL).map(|(places, side)| {
            let unchanged = stretch.unchanged(side.into(), below);
            places.places(unchanged.start + lines)
        });
        let fresh = self.in_fresh(stretch, below, lines);
        common_places(sides.chain(fresh), stretch)
    }

    /// The same, going by nothing but the text that the merge starts with.
    pub(super) fn places_in_fresh(
        &self,
        stretch: &Stretch,
        below: usize,
        lines: usize,
    ) -> Option<RangeInclusive<usize>> {
        let fresh = self.in_fresh(stretch, below, lines);
        common_places(fresh.into_iter(), stretch)
    }

    fn in_fresh(&self, stretch: &Stretch, below: usize, lines: usize) -> Option<(usize, usize)> {
        let gap = self.gaps.get(stretch.first? + below)?;
        let line = stretch.unchanged(MergeInput::Local, below).start + lines;
        Some(self.fresh.places(gap.fresh + (line - gap.local)))
    }
}

/// The places that all have in common, within the pieces of a stretch.
fn common_places(
    places: impl Iterator<Item = (usize, usize)>,
    stretch: &Stretch,
) -> Option<RangeInclusive<usize>> {
    let common = |a: (usize, usize), b: (usize, usize)| (a.0.max(b.0), a.1.min(b.1));
    let places = places.reduce(common)?;
    let pieces = stretch.pieces();
    let (first, last) = common(places, (pieces.start, pieces.end));
    (first <= last).then_some(first..=last)
}
