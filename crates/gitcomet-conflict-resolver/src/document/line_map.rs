//! Where lines of one text are in another one.

use gitcomet_core::merge::differing_line_ranges;
use std::ops::{Range, RangeInclusive};

/// The lines in which two texts differ. The number of a line also stands for
/// the place above it.
pub(super) struct LineMap(Vec<(Range<usize>, Range<usize>)>);

impl LineMap {
    pub(super) fn new<'a>(
        own: impl IntoIterator<Item = &'a str>,
        other: impl IntoIterator<Item = &'a str>,
    ) -> Self {
        Self(differing_line_ranges(own, other))
    }

    /// The same, when it is known that some lines are each other's. `anchors`
    /// are those of both texts, in order.
    pub(super) fn anchored(
        own: &[&str],
        other: &[&str],
        anchors: impl IntoIterator<Item = (Range<usize>, Range<usize>)>,
    ) -> Self {
        let end = (own.len()..own.len(), other.len()..other.len());
        let mut hunks = Vec::new();
        let mut above = (0, 0);
        for anchor in anchors.into_iter().chain([end]) {
            let between = Self::new(
                own[above.0..anchor.0.start].iter().copied(),
                other[above.1..anchor.1.start].iter().copied(),
            );
            let moved = |lines: Range<usize>, by| lines.start + by..lines.end + by;
            let between = between.0.into_iter();
            hunks.extend(between.map(|(own, other)| (moved(own, above.0), moved(other, above.1))));
            above = (anchor.0.end, anchor.1.end);
        }
        Self(hunks)
    }

    /// From the other text to this one.
    pub(super) fn reversed(&self) -> Self {
        let hunks = self.0.iter();
        Self(
            hunks
                .map(|(own, other)| (other.clone(), own.clone()))
                .collect(),
        )
    }

    /// The lines among `lines` that the other text does not have there.
    pub(super) fn own_lines<'a>(
        &'a self,
        lines: &'a Range<usize>,
    ) -> impl Iterator<Item = usize> + 'a {
        let first = self.0.partition_point(|(own, _)| own.end <= lines.start);
        let hunks = self.0[first..].iter();
        hunks
            .take_while(|(own, _)| own.start < lines.end)
            .flat_map(|(own, _)| own.start.max(lines.start)..own.end.min(lines.end))
    }

    /// The line of the other text that `line` is there.
    pub(super) fn line(&self, line: usize) -> Option<usize> {
        let below = self.0.partition_point(|(own, _)| own.end <= line);
        let is_other = |(own, _): &(Range<usize>, Range<usize>)| own.start <= line;
        if self.0.get(below).is_some_and(is_other) {
            return None;
        }
        Some(match below.checked_sub(1).map(|above| &self.0[above]) {
            Some((own, other)) => line - own.end + other.end,
            None => line,
        })
    }

    /// The hunk that covers or touches the place above `line`, or that place in
    /// the other text.
    fn at(&self, line: usize) -> Result<&(Range<usize>, Range<usize>), usize> {
        let index = self.0.partition_point(|(own, _)| own.end < line);
        match self.0.get(index) {
            Some(hunk) if hunk.0.start <= line => Ok(hunk),
            _ => Err(match index.checked_sub(1).map(|above| &self.0[above]) {
                Some((own, other)) => line - own.end + other.end,
                None => line,
            }),
        }
    }

    /// The places in the other text that can be the one above `line`. There is
    /// more than one beside lines that are different.
    pub(super) fn places(&self, line: usize) -> RangeInclusive<usize> {
        match self.at(line) {
            Ok((_, other)) => other.start..=other.end,
            Err(line) => line..=line,
        }
    }

    /// The place above `line`, below the lines that only the other text has
    /// there.
    pub(super) fn start(&self, line: usize) -> usize {
        match self.at(line) {
            Err(line) => line,
            Ok((own, other)) if line == own.end => other.end,
            Ok((own, other)) => other.start + (line - own.start).min(other.len()),
        }
    }

    /// The place above `line`, above the lines that only the other text has
    /// there.
    pub(super) fn end(&self, line: usize) -> usize {
        match self.at(line) {
            Err(line) => line,
            Ok((own, other)) if line == own.start => other.start,
            Ok((own, other)) => other.end - (own.end - line).min(other.len()),
        }
    }
}
