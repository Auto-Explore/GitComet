//! Other changes of the same lines: a part of a conflict on its own, or
//! several changes as one.

use super::align::ChangeRows;
use super::build::{InputLines, Part};
use super::decide::DecidedText;
use super::{
    ChangeDecision, ChangeRecord, MergeDocument, MergeEdit, MergeInput, MergeInputs, SideState,
};
use gitcomet_text::rope::Rope;
use std::ops::Range;

impl Part<'_> {
    /// The change that some lines are, the way a merge starts with it.
    fn undecided(lines: &InputLines, whitespace_only: bool, inputs: &MergeInputs) -> Self {
        let change = lines.change(lines.origin(inputs), whitespace_only);
        if change.is_conflict() {
            Self::open_conflict(change)
        } else {
            Self::automatic(change)
        }
    }

    /// Keep what was decided about the conflict that this is a part of.
    fn inheriting(mut self, decision: ChangeDecision) -> Self {
        if self.change.is_conflict() {
            self.decision = decision;
        } else if decision.is_resolved() {
            let applied = |side| decision.side(side) == SideState::Applied;
            self.decision = ChangeDecision::for_sides(self.change.origin, applied, decision.rule);
        }
        self
    }
}

impl MergeDocument {
    /// The lines of an input that some lines of the result are. Only those in
    /// one change count. `None` when they come from more than one input, or
    /// when the text of the change was typed or merged.
    pub fn input_of_result_lines(
        &self,
        index: usize,
        lines: &Range<usize>,
        result: &Rope,
    ) -> Option<(MergeInput, Range<usize>)> {
        let (change, decision) = (self.change(index)?, self.decision(index)?);
        let all = self.result_lines(index, result)?;
        let lines = lines.start.max(all.start)..lines.end.min(all.end);
        if lines.is_empty() || decision.edited {
            return None;
        }
        let mut inputs: Vec<_> = decision.applied().map(MergeInput::from).collect();
        if inputs.is_empty() {
            inputs.push(MergeInput::Base);
        }
        let mut start = all.start;
        inputs.into_iter().find_map(|input| {
            let own = change.lines(input);
            let there = start..start + own.len();
            start = there.end;
            let line = |line: usize| own.start + (line - there.start);
            (there.start <= lines.start && lines.end <= there.end)
                .then(|| (input, line(lines.start)..line(lines.end)))
        })
    }

    /// Which of these lines of an input [`Self::split`] would separate from the
    /// other lines of a conflict. `None` when they are all of them, or none,
    /// and when its text was typed or merged: nobody can say which part of the
    /// conflict has which part of that text.
    pub fn lines_to_split(
        &self,
        index: usize,
        input: MergeInput,
        lines: &Range<usize>,
    ) -> Option<Range<usize>> {
        let (change, decision) = (self.change(index)?, self.decision(index)?);
        let all = change.lines(input);
        let own = lines.start.max(all.start)..lines.end.min(all.end);
        let is_part = !own.is_empty() && own != *all;
        (is_part && change.is_conflict() && !decision.edited).then_some(own)
    }

    /// Give some lines of a conflict a change of their own, with the lines
    /// beside them in the other inputs. What is above and below them in the
    /// conflict becomes a change too.
    ///
    /// Each part keeps what was decided. One that only a single side changed is
    /// applied, like everywhere else. Returns the change that has the lines,
    /// and the edit.
    pub fn split(
        &mut self,
        index: usize,
        input: MergeInput,
        lines: &Range<usize>,
        result: &Rope,
    ) -> Option<(usize, MergeEdit)> {
        let lines = self.lines_to_split(index, input, lines)?;
        let (change, decision) = (self.change(index)?, self.decision(index)?);
        let rows = ChangeRows::new(change, &self.inputs);
        let own = rows.with_lines(input, &lines);
        let with_lines = index + usize::from(own.start > 0);
        let parts = [0..own.start, own.clone(), own.end..rows.len()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .map(|part| {
                let whitespace_only = rows.differ_only_in_whitespace(&part);
                Part::undecided(&rows.lines(&part), whitespace_only, &self.inputs)
                    .inheriting(decision)
            })
            .collect();
        let edit = self.replace_changes(index..index + 1, parts, result)?;
        Some((with_lines, edit))
    }

    /// Make one change of several in a row and of everything between them.
    /// Nothing is decided about it if it is a conflict.
    pub fn join(&mut self, changes: Range<usize>, result: &Rope) -> Option<MergeEdit> {
        let joined = self.state.changes.get(changes.clone())?;
        let [first, .., last] = joined else {
            return None;
        };
        let lines = InputLines {
            base: first.base.start..last.base.end,
            local: first.local.start..last.local.end,
            remote: first.remote.start..last.remote.end,
        };
        let whitespace_only = joined.iter().all(|change| change.whitespace_only);
        let part = Part::undecided(&lines, whitespace_only, &self.inputs);
        self.replace_changes(changes, vec![part], result)
    }

    /// Put `parts`, which cover the same lines, in place of some changes.
    fn replace_changes(
        &mut self,
        replaced: Range<usize>,
        parts: Vec<Part<'_>>,
        result: &Rope,
    ) -> Option<MergeEdit> {
        let records = self.state.records_in(replaced.clone());
        let gap = records.first()?.gap;
        let bytes: usize = records.iter().map(|record| record.gap + record.len).sum();
        // The first part stands for the whole text until every part has its own.
        let (mut gap, mut len) = (gap, bytes - gap);
        let placed: Vec<_> = parts
            .iter()
            .map(|part| ChangeRecord {
                gap: std::mem::take(&mut gap),
                len: std::mem::take(&mut len),
                decision: part.decision,
                is_conflict: part.change.is_conflict(),
            })
            .collect();
        self.state.splice(replaced.clone(), placed);
        let decided = parts
            .iter()
            .zip(replaced.start..)
            .map(|(part, index)| (index, part.decision, DecidedText::Sides))
            .collect();
        let mut changes = self.state.changes.to_vec();
        changes.splice(replaced, parts.into_iter().map(|part| part.change));
        self.state.changes = changes.into();
        self.apply(decided, result)
    }
}
