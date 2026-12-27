//! The merge of one file as it is edited: every change between the inputs,
//! what was decided about it, and where its text is in the result.
//!
//! The result itself lives in an editor. This model only keeps how many bytes
//! every change and the unchanged text between two of them take there, so that
//! typing anywhere moves the changes along, and a decision becomes one edit.
//!
//! An undecided conflict shows its base text. Everything else follows from the
//! sides that were applied, unless the text was typed or merged from both.

mod adopt;
mod align;
mod build;
mod decide;
mod edit;
mod folds;
mod inputs;
mod line_map;
mod marked;
mod marker_lines;
mod output;
mod recompare;
mod regroup;
mod result_lines;
mod simple;

pub use align::MarkedLines;
pub use decide::{MergeAction, MergeEdit};
pub use folds::{Fold, FoldEdge, Folds};
pub use inputs::{InputText, MergeInputs};
pub use marked::MarkedConflicts;
pub use marker_lines::MarkerLines;
pub use output::MarkerStyle;
pub use result_lines::ResultLines;
pub use simple::{SimpleMerges, SimpleRule};

use gitcomet_core::conflict_session::{AutosolveRule, MarkerSize};
use gitcomet_core::merge::{IgnoredDifferences, ManualAlignmentList};
use gitcomet_text::rope::{Point, Rope};
use gpui_sum_tree::{Bias, ContextLessSummary, Dimension, Dimensions, Item, SumTree};
use std::ops::Range;
use std::sync::Arc;

/// A side that takes part in the merge.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum MergeSide {
    Local,
    Remote,
}

impl MergeSide {
    pub const ALL: [Self; 2] = [Self::Local, Self::Remote];

    pub fn other(self) -> Self {
        match self {
            Self::Local => Self::Remote,
            Self::Remote => Self::Local,
        }
    }
}

/// A text the merge reads.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum MergeInput {
    Base,
    Local,
    Remote,
}

impl MergeInput {
    pub const ALL: [Self; 3] = [Self::Base, Self::Local, Self::Remote];
}

impl From<MergeSide> for MergeInput {
    fn from(side: MergeSide) -> Self {
        match side {
            MergeSide::Local => Self::Local,
            MergeSide::Remote => Self::Remote,
        }
    }
}

/// Who changed the base text.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ChangeOrigin {
    Local,
    Remote,
    /// Both sides, in the same way.
    Both,
    /// Both sides, in different ways.
    Conflict,
}

impl ChangeOrigin {
    pub fn includes(self, side: MergeSide) -> bool {
        match self {
            Self::Local => side == MergeSide::Local,
            Self::Remote => side == MergeSide::Remote,
            Self::Both | Self::Conflict => true,
        }
    }

    /// The side that made this change alone.
    pub fn only_side(self) -> Option<MergeSide> {
        match self {
            Self::Local => Some(MergeSide::Local),
            Self::Remote => Some(MergeSide::Remote),
            Self::Both | Self::Conflict => None,
        }
    }
}

/// What a change did to the base text.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ChangeKind {
    Added,
    Modified,
    Removed,
}

/// One stretch where the inputs differ, as line ranges of each.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MergeChange {
    pub origin: ChangeOrigin,
    pub base: Range<usize>,
    pub local: Range<usize>,
    pub remote: Range<usize>,
    /// The sides of this conflict only differ in whitespace.
    pub whitespace_only: bool,
}

impl MergeChange {
    pub fn is_conflict(&self) -> bool {
        self.origin == ChangeOrigin::Conflict
    }

    pub fn lines(&self, input: MergeInput) -> &Range<usize> {
        match input {
            MergeInput::Base => &self.base,
            MergeInput::Local => &self.local,
            MergeInput::Remote => &self.remote,
        }
    }

    pub fn kind(&self) -> ChangeKind {
        let removed = MergeSide::ALL
            .into_iter()
            .filter(|&side| self.origin.includes(side))
            .all(|side| self.lines(side.into()).is_empty());
        if self.base.is_empty() {
            ChangeKind::Added
        } else if removed {
            ChangeKind::Removed
        } else {
            ChangeKind::Modified
        }
    }

    /// Which inputs a decision takes the text of this change from, in their
    /// order: the base until a side is applied.
    fn sources(&self, decision: &ChangeDecision) -> Vec<MergeInput> {
        // Sides that agree say the same thing once.
        let count = if self.is_conflict() { 2 } else { 1 };
        let sides = decision.applied().take(count).map(MergeInput::from);
        let mut sources: Vec<_> = sides.collect();
        if sources.is_empty() {
            sources.push(MergeInput::Base);
        }
        sources
    }

    /// Append the text a decision gives this change.
    fn push_text(&self, decision: &ChangeDecision, inputs: &MergeInputs, out: &mut String) {
        for source in self.sources(decision) {
            inputs.push_lines(source, self.lines(source), out);
        }
    }
}

/// How much two ranges have in common.
fn overlap(a: &Range<usize>, b: &Range<usize>) -> usize {
    a.end.min(b.end).saturating_sub(a.start.max(b.start))
}

/// The lines `range` of the result has text in. None, above the line it stands
/// before, for an empty one.
fn lines_of(range: Range<usize>, result: &Rope) -> Range<usize> {
    let start = result.offset_to_point(range.start);
    // Only the end of a text without a final newline is inside a line.
    let row = |point: Point| point.row as usize + usize::from(point.column > 0);
    if range.is_empty() {
        return row(start)..row(start);
    }
    start.row as usize..row(result.offset_to_point(range.end))
}

/// The newline `text` ends with, or nothing.
fn trailing_newline(text: &str) -> &str {
    let content = text.strip_suffix('\n').unwrap_or(text);
    let content = if content.len() < text.len() {
        content.strip_suffix('\r').unwrap_or(content)
    } else {
        content
    };
    &text[content.len()..]
}

/// Grow or shrink the last piece of text `records` place: the last change with
/// text, or the unchanged text before a change if that comes later.
fn resize_last_piece(records: &mut [ChangeRecord], grow: usize, shrink: usize) -> bool {
    for record in records.iter_mut().rev() {
        for piece in [&mut record.len, &mut record.gap] {
            if *piece > 0 {
                *piece = (*piece + grow).saturating_sub(shrink);
                return true;
            }
        }
    }
    false
}

/// What was decided about one side of a change.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SideState {
    #[default]
    Open,
    Applied,
    /// Handled without using it. Also a side that did not change the base.
    Ignored,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ChangeDecision {
    pub local: SideState,
    pub remote: SideState,
    /// The remote text comes first when both sides are applied.
    pub remote_first: bool,
    /// The text was typed, or merged from both sides, so the applied sides no
    /// longer say what it is.
    pub edited: bool,
    /// The rule that made this decision, when it was not the user.
    pub rule: Option<AutosolveRule>,
}

impl ChangeDecision {
    pub fn side(&self, side: MergeSide) -> SideState {
        match side {
            MergeSide::Local => self.local,
            MergeSide::Remote => self.remote,
        }
    }

    fn set_side(&mut self, side: MergeSide, state: SideState) {
        match side {
            MergeSide::Local => self.local = state,
            MergeSide::Remote => self.remote = state,
        }
    }

    /// Nothing is left to decide.
    pub fn is_resolved(&self) -> bool {
        self.edited || (self.local != SideState::Open && self.remote != SideState::Open)
    }

    /// Something was decided about one side, and maybe about the other.
    fn is_begun(&self) -> bool {
        self.edited || self.local != SideState::Open || self.remote != SideState::Open
    }

    /// The applied sides, in the order of their texts.
    pub fn applied(&self) -> impl Iterator<Item = MergeSide> + use<> {
        let decision = *self;
        let order = if self.remote_first {
            [MergeSide::Remote, MergeSide::Local]
        } else {
            [MergeSide::Local, MergeSide::Remote]
        };
        order
            .into_iter()
            .filter(move |&side| decision.side(side) == SideState::Applied)
    }
}

/// How much of the result one change takes, and what was decided about it.
#[derive(Clone, Debug, PartialEq)]
struct ChangeRecord {
    /// Bytes of unchanged text between the change before and this one.
    gap: usize,
    /// Bytes of the change's own text.
    len: usize,
    decision: ChangeDecision,
    is_conflict: bool,
}

impl ChangeRecord {
    fn is_open_conflict(&self) -> bool {
        self.is_conflict && !self.decision.is_resolved()
    }
}

#[derive(Clone, Debug, Default)]
struct RecordSummary {
    count: usize,
    bytes: usize,
    open_conflicts: usize,
    applied: usize,
}

impl Item for ChangeRecord {
    type Summary = RecordSummary;

    fn summary(&self, _: ()) -> RecordSummary {
        RecordSummary {
            count: 1,
            bytes: self.gap + self.len,
            open_conflicts: usize::from(self.is_open_conflict()),
            applied: usize::from(!self.is_conflict && self.decision.applied().next().is_some()),
        }
    }
}

impl ContextLessSummary for RecordSummary {
    fn zero() -> Self {
        Self::default()
    }

    fn add_summary(&mut self, other: &Self) {
        self.count += other.count;
        self.bytes += other.bytes;
        self.open_conflicts += other.open_conflicts;
        self.applied += other.applied;
    }
}

macro_rules! record_dimension {
    ($(#[$doc:meta])* $name:ident, $field:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
        struct $name(usize);

        impl Dimension<'_, RecordSummary> for $name {
            fn zero(_: ()) -> Self {
                Self::default()
            }

            fn add_summary(&mut self, summary: &RecordSummary, _: ()) {
                self.0 += summary.$field;
            }
        }
    };
}

record_dimension!(
    /// Changes before a position.
    ChangeCount,
    count
);
record_dimension!(
    /// Bytes of the result before a position.
    ResultBytes,
    bytes
);
record_dimension!(
    /// Undecided conflicts before a position.
    OpenConflictCount,
    open_conflicts
);

/// The changes and decisions at one moment. Cheap to keep, so undo stores one
/// beside every text it can go back to.
#[derive(Clone, Debug)]
pub struct MergeState {
    changes: Arc<[MergeChange]>,
    records: SumTree<ChangeRecord>,
    /// Bytes in the whole result.
    len: usize,
    /// See [`MergeDocument::compared`].
    compared: Arc<[MergeChange]>,
    /// The lines that were put beside each other by hand for that comparison.
    alignments: Arc<ManualAlignmentList>,
}

impl MergeState {
    fn new(changes: Vec<MergeChange>, records: Vec<ChangeRecord>, len: usize) -> Self {
        debug_assert_eq!(changes.len(), records.len());
        let changes: Arc<[_]> = changes.into();
        Self {
            compared: Arc::clone(&changes),
            changes,
            records: SumTree::from_iter(records, ()),
            len,
            alignments: Arc::default(),
        }
    }

    /// The record of a change, and the bytes before it and its gap.
    fn record(&self, index: usize) -> Option<(usize, &ChangeRecord)> {
        let mut cursor = self
            .records
            .cursor::<Dimensions<ChangeCount, ResultBytes>>(());
        cursor.seek(&ChangeCount(index), Bias::Right);
        cursor
            .item()
            .map(|record| (cursor.start().1.0, record))
            .filter(|_| index < self.changes.len())
    }

    /// Replace the records of `indices`.
    fn splice(&mut self, indices: Range<usize>, records: impl IntoIterator<Item = ChangeRecord>) {
        let mut cursor = self.records.cursor::<ChangeCount>(());
        let mut spliced = cursor.slice(&ChangeCount(indices.start), Bias::Right);
        spliced.extend(records, ());
        cursor.seek(&ChangeCount(indices.end), Bias::Right);
        spliced.append(cursor.suffix(), ());
        drop(cursor);
        self.records = spliced;
    }

    fn records_in(&self, indices: Range<usize>) -> Vec<ChangeRecord> {
        let mut cursor = self.records.cursor::<ChangeCount>(());
        cursor.seek(&ChangeCount(indices.start), Bias::Right);
        cursor.take(indices.len()).cloned().collect()
    }
}

/// The merge of one file; see the module documentation.
#[derive(Clone, Debug)]
pub struct MergeDocument {
    inputs: Arc<MergeInputs>,
    state: MergeState,
    marker_size: MarkerSize,
}

impl MergeDocument {
    pub fn inputs(&self) -> &Arc<MergeInputs> {
        &self.inputs
    }

    /// How long the conflict markers of the file are.
    pub fn marker_size(&self) -> MarkerSize {
        self.marker_size
    }

    /// The decisions as they are now, to [`Self::restore`] later.
    pub fn state(&self) -> &MergeState {
        &self.state
    }

    /// Go back to an earlier state of this document, whose text the result has
    /// again.
    pub fn restore(&mut self, state: MergeState) {
        self.state = state;
    }

    /// The changes as the inputs were compared last, before some were split or
    /// joined.
    pub fn compared(&self) -> &Arc<[MergeChange]> {
        &self.state.compared
    }

    pub fn changes(&self) -> &Arc<[MergeChange]> {
        &self.state.changes
    }

    pub fn change(&self, index: usize) -> Option<&MergeChange> {
        self.state.changes.get(index)
    }

    pub fn decision(&self, index: usize) -> Option<ChangeDecision> {
        self.state.record(index).map(|(_, record)| record.decision)
    }

    /// Which inputs have the lines that a change has in the result, in their
    /// order. `None` when its text was typed, or merged from both sides.
    pub fn sources(&self, index: usize) -> Option<Vec<MergeInput>> {
        let (change, decision) = (self.change(index)?, self.decision(index)?);
        (!decision.edited).then(|| change.sources(&decision))
    }

    /// Whether nothing was decided about a change, not even about one side.
    pub fn is_undecided(&self, index: usize) -> bool {
        let decided = self.change(index).zip(self.decision(index));
        decided.is_some_and(|(change, decision)| decision == ChangeDecision::open(change.origin))
    }

    /// The changes nothing was decided about, in order.
    fn undecided(&self) -> impl Iterator<Item = usize> + '_ {
        let changes = self.state.changes.iter().enumerate();
        changes
            .zip(self.state.records.iter())
            .filter(|((_, change), record)| record.decision == ChangeDecision::open(change.origin))
            .map(|((index, _), _)| index)
    }

    /// Whether somebody still has to decide a change: it is an open conflict, or
    /// another change that was taken back.
    pub fn needs_decision(&self, index: usize) -> bool {
        self.decision(index)
            .is_some_and(|decision| !decision.is_resolved())
    }

    /// Whether all that a change does is `ignored`: both sides say the same as
    /// the base otherwise.
    pub fn changes_only(&self, index: usize, ignored: IgnoredDifferences) -> bool {
        let Some(change) = self.change(index) else {
            return false;
        };
        let text = |input| self.inputs.lines_text(input, change.lines(input));
        let base = text(MergeInput::Base);
        let mut sides = MergeSide::ALL.into_iter();
        sides.all(|side| ignored.is_same(&base, &text(side.into())))
    }

    pub fn is_open_conflict(&self, index: usize) -> bool {
        self.state
            .record(index)
            .is_some_and(|(_, record)| record.is_open_conflict())
    }

    /// Every change, and whether it is an open conflict. This takes less than
    /// to ask for one after the other, which looks each of them up.
    pub fn changes_with_open(&self) -> impl Iterator<Item = (&MergeChange, bool)> {
        let records = self.state.records.iter();
        let is_open = records.map(ChangeRecord::is_open_conflict);
        self.state.changes.iter().zip(is_open)
    }

    /// The bytes of the result this document describes.
    pub fn result_len(&self) -> usize {
        self.state.len
    }

    /// The bytes of a change in the result.
    pub fn result_range(&self, index: usize) -> Option<Range<usize>> {
        let (before, record) = self.state.record(index)?;
        let start = before + record.gap;
        Some(start..start + record.len)
    }

    /// The lines of a change in the result. Empty, above the line it stands
    /// before, for a change without text.
    pub fn result_lines(&self, index: usize, result: &Rope) -> Option<Range<usize>> {
        Some(lines_of(self.result_range(index)?, result))
    }

    /// Where every change is in the result, in order.
    fn result_ranges(&self) -> impl Iterator<Item = Range<usize>> {
        let mut end = 0;
        self.state.records.iter().map(move |record| {
            let start = end + record.gap;
            end = start + record.len;
            start..end
        })
    }

    /// The changes with text in `range` of the result, or without any text but
    /// placed in or beside it.
    pub fn changes_in_result(&self, range: Range<usize>) -> Range<usize> {
        let mut cursor = self
            .state
            .records
            .cursor::<Dimensions<ResultBytes, ChangeCount>>(());
        cursor.seek(&ResultBytes(range.start), Bias::Left);
        // This change may end where the range starts.
        if let Some(record) = cursor.item()
            && record.len > 0
            && cursor.end().0.0 == range.start
        {
            cursor.next();
        }
        let first = cursor.start().1.0;
        let mut end = first;
        while let Some(record) = cursor.item()
            && {
                let start = cursor.start().0.0 + record.gap;
                start < range.end || (start == range.end && record.len == 0)
            }
        {
            end += 1;
            cursor.next();
        }
        first..end
    }

    /// The changes with lines in `lines` of an input, or without any but placed
    /// in or beside them.
    pub fn changes_in_lines(&self, input: MergeInput, lines: &Range<usize>) -> Range<usize> {
        let changes = &self.state.changes;
        let first = changes.partition_point(|change| {
            let own = change.lines(input);
            own.end < lines.start || (own.end == lines.start && !own.is_empty())
        });
        let count = changes[first..].partition_point(|change| {
            let own = change.lines(input);
            own.start < lines.end || (own.start == lines.end && own.is_empty())
        });
        first..first + count
    }

    /// The lines of an input that no side changed, between the change `below`
    /// them and the one above. Those after the last change are below all of
    /// them.
    pub fn unchanged_lines(&self, input: MergeInput, below: usize) -> Range<usize> {
        let changes = &self.state.changes;
        let above = below.checked_sub(1).and_then(|above| changes.get(above));
        let start = above.map_or(0, |change| change.lines(input).end);
        let end = match changes.get(below) {
            Some(change) => change.lines(input).start,
            None => self.inputs.text(input).map_or(0, InputText::line_count),
        };
        start..end.max(start)
    }

    pub fn conflict_count(&self) -> usize {
        self.state
            .changes
            .iter()
            .filter(|change| change.is_conflict())
            .count()
    }

    /// How many conflicts are above a change, decided or not.
    pub fn conflicts_before(&self, index: usize) -> usize {
        let changes = self.state.changes.iter().take(index);
        changes.filter(|change| change.is_conflict()).count()
    }

    /// The conflict with `position` others above it, decided or not.
    pub fn conflict(&self, position: usize) -> Option<usize> {
        let changes = self.state.changes.iter().enumerate();
        let mut conflicts = changes.filter(|(_, change)| change.is_conflict());
        conflicts.nth(position).map(|(index, _)| index)
    }

    pub fn open_conflict_count(&self) -> usize {
        self.state.records.summary().open_conflicts
    }

    /// The undecided conflicts that have no text in the result, since the base
    /// has none there.
    pub fn open_conflicts_without_text(&self) -> impl Iterator<Item = usize> + '_ {
        self.state
            .records
            .iter()
            .enumerate()
            .filter(|(_, record)| record.is_open_conflict() && record.len == 0)
            .map(|(index, _)| index)
    }

    /// Everything that needs a decision, in order.
    pub fn open_changes(&self) -> impl Iterator<Item = usize> + '_ {
        self.state
            .records
            .iter()
            .enumerate()
            .filter(|(_, record)| !record.decision.is_resolved())
            .map(|(index, _)| index)
    }

    /// Changes only one side made, or both in the same way, that are in the
    /// result.
    pub fn applied_change_count(&self) -> usize {
        self.state.records.summary().applied
    }

    /// How many undecided conflicts come before a change.
    pub fn open_conflicts_before(&self, index: usize) -> usize {
        let mut cursor = self
            .state
            .records
            .cursor::<Dimensions<ChangeCount, OpenConflictCount>>(());
        cursor.seek(&ChangeCount(index), Bias::Right);
        cursor.start().1.0
    }

    /// The undecided conflict with `position` others before it.
    pub fn open_conflict(&self, position: usize) -> Option<usize> {
        let mut cursor = self
            .state
            .records
            .cursor::<Dimensions<OpenConflictCount, ChangeCount>>(());
        cursor.seek(&OpenConflictCount(position), Bias::Right);
        cursor.item().map(|_| cursor.start().1.0)
    }

    pub fn next_open_conflict(&self, after: Option<usize>) -> Option<usize> {
        self.open_conflict(after.map_or(0, |index| self.open_conflicts_before(index + 1)))
    }

    pub fn previous_open_conflict(&self, before: usize) -> Option<usize> {
        let position = self.open_conflicts_before(before).checked_sub(1)?;
        self.open_conflict(position)
    }

    /// The nearest conflict after a change, decided or not.
    pub fn next_conflict(&self, after: Option<usize>) -> Option<usize> {
        let first = after.map_or(0, |index| index + 1);
        let changes = self.state.changes.get(first..)?;
        let distance = changes.iter().position(MergeChange::is_conflict)?;
        Some(first + distance)
    }

    pub fn previous_conflict(&self, before: usize) -> Option<usize> {
        self.state
            .changes
            .get(..before)?
            .iter()
            .rposition(MergeChange::is_conflict)
    }
}

#[cfg(test)]
mod tests;
