//! Which lines of the inputs are beside each other, and putting others beside
//! each other by hand.

use super::build::InputLines;
use super::{MergeChange, MergeDocument, MergeInput, MergeInputs};
use gitcomet_core::merge::{
    AlignedRow, InteractiveMergePlanBudget, ManualAlignment, ManualAlignmentList, MergeOptions,
    MergePlan, MergeSource, build_merge_plan_with_optional_base,
    try_build_interactive_merge_plan_with_alignments,
};
use std::ops::Range;

/// The lines of one change, row by row, with those in a row that belong
/// together.
pub(super) struct ChangeRows {
    rows: Vec<AlignedRow>,
    /// The first line of the change in every input.
    first: [usize; 3],
    has_base: bool,
}

impl InputLines {
    /// How these lines merge on their own.
    pub(super) fn plan(&self, inputs: &MergeInputs) -> MergePlan {
        let text = |input| Some(inputs.text(input)?.slice(self.of(input)));
        build_merge_plan_with_optional_base(
            text(MergeInput::Base),
            text(MergeInput::Local).unwrap_or_default(),
            text(MergeInput::Remote).unwrap_or_default(),
            &MergeOptions::default(),
        )
    }
}

impl ChangeRows {
    pub(super) fn new(change: &MergeChange, inputs: &MergeInputs) -> Self {
        let plan = InputLines::new(|input| change.lines(input).clone()).plan(inputs);
        Self {
            has_base: plan.has_base(),
            rows: plan.rows,
            first: MergeInput::ALL.map(|input| change.lines(input).start),
        }
    }

    pub(super) fn len(&self) -> usize {
        self.rows.len()
    }

    fn has_line(&self, row: &AlignedRow, input: MergeInput) -> bool {
        self.line(row, input).is_some()
    }

    fn line(&self, row: &AlignedRow, input: MergeInput) -> Option<usize> {
        let source = match input {
            // Without a base the plan calls the sides A and B.
            MergeInput::Base => self.has_base.then_some(MergeSource::A)?,
            MergeInput::Local if self.has_base => MergeSource::B,
            MergeInput::Local => MergeSource::A,
            MergeInput::Remote if self.has_base => MergeSource::C,
            MergeInput::Remote => MergeSource::B,
        };
        Some(self.first[input as usize] + row.line(source)?)
    }

    /// The rows from the first of some lines of an input to the last.
    pub(super) fn with_lines(&self, input: MergeInput, lines: &Range<usize>) -> Range<usize> {
        let has = |row: &AlignedRow| {
            self.line(row, input)
                .is_some_and(|line| lines.contains(&line))
        };
        let start = self.rows.iter().position(has).unwrap_or(self.rows.len());
        let end = self.rows.iter().rposition(has).map_or(start, |row| row + 1);
        start..end
    }

    /// The lines of an input in some rows.
    fn lines_of(&self, input: MergeInput, rows: &Range<usize>) -> Range<usize> {
        let count = |rows: &[AlignedRow]| {
            let with_line = rows.iter().filter(|row| self.has_line(row, input));
            with_line.count()
        };
        let start = self.first[input as usize] + count(&self.rows[..rows.start]);
        start..start + count(&self.rows[rows.clone()])
    }

    pub(super) fn lines(&self, rows: &Range<usize>) -> InputLines {
        InputLines {
            base: self.lines_of(MergeInput::Base, rows),
            local: self.lines_of(MergeInput::Local, rows),
            remote: self.lines_of(MergeInput::Remote, rows),
        }
    }

    pub(super) fn differ_only_in_whitespace(&self, rows: &Range<usize>) -> bool {
        let mut rows = self.rows[rows.clone()].iter();
        rows.all(|row| row.differs_only_in_whitespace(self.has_base))
    }
}

/// Lines somebody marked in each input, by [`MergeInput::ALL`].
pub type MarkedLines = [Option<Range<usize>>; MergeInput::ALL.len()];

impl MergeDocument {
    /// The lines that were put beside each other by hand.
    pub fn alignments(&self) -> &ManualAlignmentList {
        &self.state.alignments
    }

    /// The lines of another input that are beside `lines` of `input` now. Empty,
    /// at the place they would have, when there are none.
    pub(super) fn lines_beside(
        &self,
        input: MergeInput,
        lines: &Range<usize>,
        other: MergeInput,
    ) -> Range<usize> {
        let changes = &self.state.changes;
        // What is beside the first line at `at.start`, up to and with the last
        // one of `at`. Outside the changes every line has one of each input.
        let beside = |line: usize| {
            let next = changes.partition_point(|change| change.lines(input).end <= line);
            match changes.get(next) {
                Some(change) if change.lines(input).start <= line => {
                    let rows = ChangeRows::new(change, &self.inputs);
                    let row = rows.with_lines(input, &(line..line + 1));
                    rows.lines_of(other, &row)
                }
                _ => {
                    let above = next.checked_sub(1).map(|above| &changes[above]);
                    let end = |input| above.map_or(0, |above| above.lines(input).end);
                    let line = line - end(input) + end(other);
                    line..line + 1
                }
            }
        };
        let start = beside(lines.start).start;
        let end = lines
            .end
            .checked_sub(1)
            .map_or(start, |last| beside(last).end);
        start..end.max(start)
    }

    /// The alignments that put the marked lines beside each other, and keep
    /// those from before that are not in the way.
    pub fn alignments_with(&self, marked: &MarkedLines) -> ManualAlignmentList {
        let mut alignments = ManualAlignmentList::new();
        alignments.insert(self.alignment_of(marked));
        for earlier in self.state.alignments.iter() {
            alignments.insert(earlier.clone());
        }
        alignments
    }

    /// What puts the marked lines beside each other. An input without a mark
    /// takes part with the lines beside a marked one, best with the same ones.
    pub(super) fn alignment_of(&self, marked: &MarkedLines) -> ManualAlignment {
        let marks = || {
            let lines = MergeInput::ALL.into_iter().zip(marked);
            lines.filter_map(|(input, lines)| Some((input, lines.as_ref()?)))
        };
        let lines_of = |input: MergeInput| {
            let Some(own) = self.inputs.text(input) else {
                return 0..0;
            };
            if let Some(lines) = &marked[input as usize] {
                return lines.clone();
            }
            let beside = marks().map(|(marked, lines)| {
                let beside = self.lines_beside(marked, lines, input);
                let is_same = self.inputs.text(marked).is_some_and(|marked| {
                    marked.slice(lines).lines().eq(own.slice(&beside).lines())
                });
                (is_same, !beside.is_empty(), beside)
            });
            // The first of the best ones.
            beside
                .reduce(|best, next| {
                    let is_better = (next.0, next.1) > (best.0, best.1);
                    if is_better { next } else { best }
                })
                .map_or(0..0, |(.., beside)| beside)
        };
        ManualAlignment::new(
            lines_of(MergeInput::Base),
            lines_of(MergeInput::Local),
            lines_of(MergeInput::Remote),
        )
    }

    /// This merge as it starts when the lines of `alignments` are beside each
    /// other, and its text. `None` for inputs that are too large to compare.
    pub fn compared_with(&self, alignments: ManualAlignmentList) -> Option<(Self, String)> {
        let text = |input| Some(self.inputs.text(input)?.text().as_ref());
        let plan = try_build_interactive_merge_plan_with_alignments(
            text(MergeInput::Base),
            text(MergeInput::Local)?,
            text(MergeInput::Remote)?,
            &MergeOptions::default(),
            InteractiveMergePlanBudget::default(),
            &alignments,
        )?;
        let line_ending = self.inputs.line_ending();
        Some(Self::from_aligned_plan(&plan, &alignments, line_ending))
    }
}
