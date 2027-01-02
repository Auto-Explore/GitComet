//! Changes whose text in a file is that of a side, of both sides or of the
//! base.

use super::file::FileText;
use super::{Adopted, Stretch};
use crate::document::build::Part;
use crate::document::{ChangeDecision, MergeAction, MergeChange, MergeDocument, MergeSide};
use std::ops::Range;

/// How many places a text is looked for at, and how many changes are tried to
/// be decided in all of them. Few places have lines that no side has, so more
/// only takes time in files that repeat the same line over and over.
const MAX_PLACES: usize = 1 << 10;
const MAX_STEPS: usize = 1 << 10;

/// Every decision that gives a change a text of its own, the likeliest first.
fn decisions_about(change: &MergeChange) -> Vec<ChangeDecision> {
    if !change.is_conflict() {
        let without = ChangeDecision::for_sides(change.origin, |_| false, None);
        return vec![Part::automatic(change.clone()).decision, without];
    }
    let [local, remote] = MergeSide::ALL;
    let actions = [
        MergeAction::TakeOnly(local),
        MergeAction::TakeOnly(remote),
        MergeAction::TakeBoth { first: local },
        MergeAction::TakeBoth { first: remote },
        MergeAction::TakeBase,
    ];
    let open = ChangeDecision::open(change.origin);
    let decisions = actions
        .iter()
        .map(|action| open.after(action, change.origin));
    decisions.flatten().map(|(decision, _)| decision).collect()
}

/// Looks for the decisions that make a stretch say what the file says.
struct Search<'a> {
    document: &'a MergeDocument,
    file: &'a FileText<'a>,
    stretch: &'a Stretch,
    steps: usize,
    /// What was decided about its first changes, and their texts in the file.
    decided: Vec<(ChangeDecision, Range<usize>)>,
}

impl Search<'_> {
    /// The first of the pieces `starts` from which the file says what decisions
    /// give the stretch, and the next piece below that, which has to be right.
    fn find(
        &mut self,
        starts: impl Iterator<Item = usize>,
        is_right: impl Fn(usize, usize) -> bool,
    ) -> Option<Range<usize>> {
        starts.take(MAX_PLACES).find_map(|start| {
            let end_of = |byte| {
                let end = self.file.piece_at(byte)?;
                is_right(start, end).then_some(end)
            };
            let bytes = self.file.bytes(&(start..start));
            let end = self.decide_from(bytes.start, &end_of)?;
            Some(start..end)
        })
    }

    /// Decide the next change and all below it, with the unchanged lines above
    /// it at the byte `start`.
    fn decide_from(
        &mut self,
        start: usize,
        end_of: &dyn Fn(usize) -> Option<usize>,
    ) -> Option<usize> {
        let (document, stretch) = (self.document, self.stretch);
        let index = self.decided.len();
        let input = document.inputs.unchanged();
        let above = document.lines_of(input, &stretch.unchanged(input, index));
        let start = self.file.end_of(start, above)?;
        let Some(change) = stretch.changes.get(index) else {
            return end_of(start);
        };
        self.steps = self.steps.checked_sub(1)?;
        decisions_about(change).into_iter().find_map(|decision| {
            let sources = change.sources(&decision).into_iter();
            let lines = sources.flat_map(|input| document.lines_of(input, change.lines(input)));
            let end = self.file.end_of(start, lines)?;
            self.decided.push((decision, start..end));
            let found = self.decide_from(end, end_of);
            if found.is_none() {
                self.decided.pop();
            }
            found
        })
    }
}

/// The decisions that give a stretch what the file says.
pub(super) struct Decided {
    /// Where the file says that.
    pub(super) pieces: Range<usize>,
    /// What was decided about every change, and its text in the file.
    changes: Vec<(ChangeDecision, Range<usize>)>,
}

impl Adopted<'_> {
    pub(super) fn find_decided(&self, stretch: &Stretch) -> Option<Decided> {
        let mut search = Search {
            document: self.document,
            file: self.file,
            stretch,
            steps: MAX_STEPS,
            decided: Vec::new(),
        };
        let all = stretch.pieces();
        let marked = self.file.marked_in(&all);
        let is_place =
            |start, end| stretch.end.contains(&end) && self.file.marked_in(&(start..end)) == marked;
        // Lines that no side has are part of a text somebody typed, or beside
        // the change. Those of a conflict without any other text are typed.
        let starts = || stretch.start.clone();
        let mut pieces = search
            .find([all.start].into_iter(), |_, end| end == all.end)
            .or_else(|| search.find(starts(), |start, end| start < end && is_place(start, end)));
        if pieces.is_none() && !stretch.changes.iter().any(MergeChange::is_conflict) {
            pieces = search.find(starts(), |start, end| start == end && is_place(start, end));
        }
        Some(Decided {
            pieces: pieces?,
            changes: search.decided,
        })
    }

    pub(super) fn push_decided(&mut self, stretch: &Stretch, decided: Decided) {
        let bytes = self.file.bytes(&decided.pieces);
        self.put(&decided.pieces, |own| {
            let mut above = bytes.start;
            for (change, (decision, text)) in stretch.changes.iter().zip(decided.changes) {
                own.keep(above..text.start);
                above = text.end;
                own.keep_change(change.clone(), decision, text);
            }
            own.keep(above..bytes.end);
        });
    }
}
