//! Taking over the changes that another comparison of the same inputs found,
//! without losing what was decided and typed elsewhere.

use super::adopt::LineMap;
use super::build::{Builder, Part};
use super::{ChangeRecord, MergeChange, MergeDocument, MergeInput};
use gitcomet_core::merge::differing_line_ranges;
use gitcomet_text::rope::Rope;
use std::borrow::Cow;
use std::sync::Arc;

/// A place between two lines, by how many lines of every input are above it.
type Cut = [usize; MergeInput::ALL.len()];

fn start_of(change: &MergeChange) -> Cut {
    MergeInput::ALL.map(|input| change.lines(input).start)
}

fn end_of(change: &MergeChange) -> Cut {
    MergeInput::ALL.map(|input| change.lines(input).end)
}

fn is_above(cut: &Cut, other: &Cut) -> bool {
    cut.iter().zip(other).all(|(own, other)| own <= other)
}

/// Lines of all inputs in which two comparisons found other changes.
#[derive(Clone, Copy, PartialEq)]
struct Place {
    start: Cut,
    end: Cut,
}

impl Place {
    fn of(change: &MergeChange) -> Self {
        Self {
            start: start_of(change),
            end: end_of(change),
        }
    }

    fn cover(&mut self, other: &Self) {
        for (own, other) in self.start.iter_mut().zip(other.start) {
            *own = other.min(*own);
        }
        for (own, other) in self.end.iter_mut().zip(other.end) {
            *own = other.max(*own);
        }
    }

    /// Grow until no change is partly in it, and until it starts and ends
    /// between the same unchanged lines of all `inputs`. Returns whether it is
    /// larger now.
    fn fit(&mut self, changes: &[MergeChange], inputs: &[MergeInput]) -> bool {
        let before = *self;
        let first = changes.partition_point(|change| is_above(&end_of(change), &self.start));
        let is_in = |place: &Self, change: &MergeChange| !is_above(&place.end, &start_of(change));
        let mut next = first;
        while let Some(change) = changes.get(next).filter(|change| is_in(self, change)) {
            self.cover(&Self::of(change));
            next += 1;
        }

        let above = |index: usize| match index.checked_sub(1) {
            Some(index) => end_of(&changes[index]),
            None => Cut::default(),
        };
        let straighten = |cut: &mut Cut, above: Cut, pick: fn(usize, usize) -> usize| {
            let inputs = inputs.iter().map(|&input| input as usize);
            let lines = inputs.clone().map(|input| cut[input] - above[input]);
            let lines = lines.reduce(pick).unwrap_or_default();
            inputs.for_each(|input| cut[input] = above[input] + lines);
        };
        straighten(&mut self.start, above(first), usize::min);
        straighten(&mut self.end, above(next), usize::max);
        *self != before
    }
}

/// Where the changes of two comparisons are not the same, from the top.
fn differing_places(own: &[MergeChange], other: &[MergeChange]) -> Vec<Place> {
    let mut places: Vec<Place> = Vec::new();
    // Whether the last place goes on with the next change.
    let mut goes_on = false;
    let (mut own, mut other) = (own.iter().peekable(), other.iter().peekable());
    loop {
        let change = match (own.peek(), other.peek()) {
            (Some(first), Some(second)) if first == second => {
                own.next();
                other.next();
                goes_on = false;
                continue;
            }
            (Some(first), Some(second)) if start_of(first) <= start_of(second) => own.next(),
            (Some(_), None) => own.next(),
            (_, _) => other.next(),
        };
        let Some(change) = change.map(Place::of) else {
            return places;
        };
        match places.last_mut().filter(|_| goes_on) {
            Some(place) => place.cover(&change),
            None => places.push(change),
        }
        goes_on = true;
    }
}

/// The text of a merge, from top to bottom.
struct Pieces<'a> {
    document: &'a MergeDocument,
    text: &'a str,
    records: Vec<ChangeRecord>,
    /// The next change, and where its text starts.
    next: usize,
    next_start: usize,
    /// How much of the text and of the inputs is above.
    position: usize,
    above: Cut,
}

impl<'a> Pieces<'a> {
    fn new(document: &'a MergeDocument, text: &'a str) -> Self {
        let records = document.state.records_in(0..document.state.changes.len());
        Self {
            document,
            text,
            next: 0,
            next_start: records.first().map_or(text.len(), |record| record.gap),
            records,
            position: 0,
            above: Cut::default(),
        }
    }

    /// The text above `cut` that is not passed yet, a piece at a time. The cut
    /// is at an edge of a change or outside all of them. Whatever was typed
    /// between the two lines there is above it when `with_typed`.
    fn pass(
        &mut self,
        cut: &Cut,
        with_typed: bool,
        mut piece: impl FnMut(&'a str, Option<(&'a MergeChange, &ChangeRecord)>),
    ) {
        while let Some((change, record)) = self.next_change()
            && is_above(&end_of(change), cut)
        {
            let own = self.next_start..self.next_start + record.len;
            piece(&self.text[self.position..own.start], None);
            piece(&self.text[own.clone()], Some((change, &record)));
            self.position = own.end;
            self.above = end_of(change);
            self.next += 1;
            self.next_start = match self.records.get(self.next) {
                Some(below) => own.end + below.gap,
                None => self.text.len(),
            };
        }
        let end = self.position + self.unchanged_above(cut, with_typed);
        piece(&self.text[self.position..end], None);
        self.position = end;
        self.above = *cut;
    }

    fn next_change(&self) -> Option<(&'a MergeChange, ChangeRecord)> {
        let change = self.document.state.changes.get(self.next)?;
        Some((change, self.records.get(self.next)?.clone()))
    }

    /// The bytes above `cut` in the unchanged text here.
    fn unchanged_above(&self, cut: &Cut, with_typed: bool) -> usize {
        let inputs = &self.document.inputs;
        let input = inputs.unchanged();
        let text = &self.text[self.position..self.next_start];
        let start = self.above[input as usize];
        let end = match self.document.state.changes.get(self.next) {
            Some(change) => change.lines(input).start,
            None => inputs.text(input).map_or(start, |text| text.line_count()),
        };
        let line = cut[input as usize].saturating_sub(start);
        let original = inputs.lines_text(input, &(start..end));
        let map = LineMap(differing_line_ranges(original.lines(), text.lines()));
        let line = if with_typed {
            map.start(line, false)
        } else {
            map.end(line, false)
        };
        text.split_inclusive('\n').take(line).map(str::len).sum()
    }
}

/// Puts a text together from pieces of others.
struct Joined<'a> {
    builder: Builder<'a>,
    /// Whether the next piece is not from the text above it.
    is_other_text: bool,
}

impl Joined<'_> {
    fn push(&mut self, text: &str, change: Option<(&MergeChange, &ChangeRecord)>) {
        if !text.is_empty() && std::mem::take(&mut self.is_other_text) {
            self.builder.end_line();
        }
        match change {
            Some((change, record)) => {
                let text = Some(Cow::Borrowed(text));
                let part = Part::new(change.clone(), record.decision, text);
                self.builder.push_change(&part);
            }
            None => self.builder.push_text(text),
        }
    }
}

impl MergeDocument {
    /// The first change that is not above `change`, which can be one of other
    /// changes of the same inputs. It has lines of that one, or is the next.
    pub fn change_from(&self, change: &MergeChange) -> usize {
        let start = start_of(change);
        let changes = &self.state.changes;
        changes.partition_point(|own| is_above(&end_of(own), &start))
    }

    /// This merge with the changes of `other`, a new comparison of the same
    /// inputs whose text is `fresh`, wherever that found other ones than the
    /// comparison before it. Everything else stays as it was decided and typed.
    pub fn with_changes_of(&self, other: &Self, fresh: &str, result: &Rope) -> (Self, String) {
        let text = result.text_for_range(0..result.len());
        let inputs = MergeInput::ALL.into_iter();
        let inputs = inputs.filter(|&input| self.inputs.text(input).is_some());
        let inputs: Vec<_> = inputs.collect();
        let (own, new) = (&self.state.changes, &other.state.changes);
        let mut places: Vec<Place> = Vec::new();
        for mut place in differing_places(&self.state.compared, &other.state.compared) {
            loop {
                // Changes that were split or joined here can go beyond it, and
                // then so can the new ones there.
                while place.fit(own, &inputs) | place.fit(new, &inputs) {}
                match places.pop_if(|above| !is_above(&above.end, &place.start)) {
                    Some(above) => place.cover(&above),
                    None => break,
                }
            }
            places.push(place);
        }
        debug_assert!(places.is_sorted_by(|above, below| is_above(&above.end, &below.start)));

        let end = MergeInput::ALL.map(|input| {
            let text = self.inputs.text(input);
            text.map_or(0, |text| text.line_count())
        });
        let ends_anew = places.last().is_some_and(|place| place.end == end);
        let mut joined = Joined {
            builder: Builder::new(&self.inputs, text.len()),
            is_other_text: false,
        };
        let mut own = Pieces::new(self, &text);
        let mut new = Pieces::new(other, fresh);
        for place in &places {
            own.pass(&place.start, true, |text, change| joined.push(text, change));
            own.pass(&place.end, false, |_, _| {});
            new.pass(&place.start, true, |_, _| {});
            joined.is_other_text = true;
            new.pass(&place.end, true, |text, change| joined.push(text, change));
            joined.is_other_text = true;
        }
        own.pass(&end, true, |text, change| joined.push(text, change));
        if ends_anew {
            joined.builder.end_like(fresh);
        }
        let (mut state, text) = joined.builder.finish();
        state.compared = Arc::clone(&other.state.compared);
        state.alignments = Arc::clone(&other.state.alignments);
        let inputs = Arc::clone(&self.inputs);
        (Self { inputs, state }, text)
    }
}
