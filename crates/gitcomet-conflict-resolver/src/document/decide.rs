//! Decisions about changes, and the edits that put them into the result.

use super::{
    ChangeDecision, ChangeOrigin, ChangeRecord, MergeChange, MergeDocument, MergeInputs, MergeSide,
    MergeState, SideState, resize_last_piece, trailing_newline,
};
use gitcomet_core::conflict_session::AutosolveRule;
use gitcomet_core::text_utils::common_affix_len;
use gitcomet_text::rope::{Point, Rope};
use std::ops::Range;

/// Something to do with a change.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MergeAction {
    /// Put a side into the result. The other side of a conflict stays as it is,
    /// and this one goes below a text that is there already.
    Take(MergeSide),
    /// Use one side and leave out the other.
    TakeOnly(MergeSide),
    /// The same, because of a rule that says it is as good as the other.
    TakeByRule(MergeSide, AutosolveRule),
    /// Use both sides, `first` above the other.
    TakeBoth { first: MergeSide },
    /// Use neither side.
    TakeBase,
    /// Mark a side as handled without using it.
    Ignore(MergeSide),
    /// Take back what was decided about a side. A typed text goes back to the
    /// base text as a whole, since no side says which part of it is its own.
    Undo(MergeSide),
    /// Take back everything that was decided.
    Reopen,
    /// Use a text that is not made of the sides: one that `rule` merged from
    /// both, or a typed one.
    Write {
        text: String,
        rule: Option<AutosolveRule>,
    },
}

/// Text that replaces a range of the result.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MergeEdit {
    pub range: Range<usize>,
    pub text: String,
}

impl MergeEdit {
    /// What makes the whole of `result` read `text`.
    pub fn between(result: &Rope, text: String) -> Self {
        let range = 0..result.len();
        Self { range, text }.trimmed(result)
    }

    /// The same edit without the text at both ends that is there already.
    fn trimmed(mut self, result: &Rope) -> Self {
        let replaced = result.text_for_range(self.range.clone());
        let (mut prefix, mut suffix) = common_affix_len(replaced.as_bytes(), self.text.as_bytes());
        while !self.text.is_char_boundary(prefix) {
            prefix -= 1;
        }
        while !self.text.is_char_boundary(self.text.len() - suffix) {
            suffix -= 1;
        }
        self.text.truncate(self.text.len() - suffix);
        self.text.drain(..prefix);
        self.range = self.range.start + prefix..self.range.end - suffix;
        self
    }

    /// Nothing to replace: the decision is about a text that stays as it is.
    pub fn is_empty(&self) -> bool {
        self.range.is_empty() && self.text.is_empty()
    }
}

/// Where the text of a decided change comes from.
pub(super) enum DecidedText {
    /// The sides the decision applies.
    Sides,
    /// What is there, followed by a side.
    Appended(MergeSide),
    Kept,
    Given(String),
}

impl ChangeDecision {
    /// The decision that applies the `chosen` sides of a change.
    pub(super) fn for_sides(
        origin: ChangeOrigin,
        chosen: impl Fn(MergeSide) -> bool,
        rule: Option<AutosolveRule>,
    ) -> Self {
        let mut decision = Self {
            rule,
            ..Self::default()
        };
        for side in MergeSide::ALL {
            let applied = origin.includes(side) && chosen(side);
            let state = if applied {
                SideState::Applied
            } else {
                SideState::Ignored
            };
            decision.set_side(side, state);
        }
        decision
    }

    /// The decision of a text that the sides do not say, which `rule` merged
    /// or somebody typed.
    pub(super) fn for_text(origin: ChangeOrigin, rule: Option<AutosolveRule>) -> Self {
        Self {
            edited: true,
            ..Self::for_sides(origin, |_| true, rule)
        }
    }

    pub(super) fn open(origin: ChangeOrigin) -> Self {
        let mut decision = Self::for_sides(origin, |_| false, None);
        for side in MergeSide::ALL {
            if origin.includes(side) {
                decision.set_side(side, SideState::Open);
            }
        }
        decision
    }

    /// What `action` makes of this decision, or `None` when it changes nothing.
    pub(super) fn after(
        self,
        action: &MergeAction,
        origin: ChangeOrigin,
    ) -> Option<(Self, DecidedText)> {
        let is_conflict = origin == ChangeOrigin::Conflict;
        let mut text = DecidedText::Sides;
        let next = match action {
            MergeAction::Take(side) if is_conflict => {
                if self.side(*side) == SideState::Applied {
                    return None;
                }
                let mut next = Self { rule: None, ..self };
                if self.edited {
                    text = DecidedText::Appended(*side);
                } else {
                    let is_first = self.side(side.other()) != SideState::Applied;
                    next.remote_first = is_first == (*side == MergeSide::Remote);
                }
                next.set_side(*side, SideState::Applied);
                next
            }
            MergeAction::Take(side) | MergeAction::TakeOnly(side) => {
                let chosen = |own| own == *side || origin == ChangeOrigin::Both;
                Self {
                    remote_first: *side == MergeSide::Remote,
                    ..Self::for_sides(origin, chosen, None)
                }
            }
            MergeAction::TakeByRule(side, rule) => {
                Self::for_sides(origin, |own| own == *side, Some(*rule))
            }
            MergeAction::TakeBoth { first } => Self {
                remote_first: *first == MergeSide::Remote,
                ..Self::for_sides(origin, |_| true, None)
            },
            MergeAction::TakeBase => Self::for_sides(origin, |_| false, None),
            MergeAction::Ignore(side) | MergeAction::Undo(side) if !origin.includes(*side) => {
                return None;
            }
            MergeAction::Ignore(side) if is_conflict => {
                if self.edited {
                    text = DecidedText::Kept;
                }
                let mut next = Self { rule: None, ..self };
                next.set_side(*side, SideState::Ignored);
                next
            }
            MergeAction::Ignore(_) => Self::for_sides(origin, |_| false, None),
            MergeAction::Undo(side) if is_conflict && !self.edited => {
                let mut next = Self { rule: None, ..self };
                next.set_side(*side, SideState::Open);
                next
            }
            MergeAction::Reopen | MergeAction::Undo(_) => Self::open(origin),
            MergeAction::Write {
                text: written,
                rule,
            } => {
                text = DecidedText::Given(written.clone());
                Self::for_text(origin, *rule)
            }
        };
        let same_text = matches!(text, DecidedText::Sides | DecidedText::Kept);
        (next != self || !same_text).then_some((next, text))
    }
}

impl MergeChange {
    /// The decision that gives this change exactly these lines, or `None` when
    /// no choice of sides does.
    pub(super) fn decision_with_lines(
        &self,
        lines: &[&str],
        inputs: &MergeInputs,
    ) -> Option<ChangeDecision> {
        let decisions = [
            MergeAction::TakeOnly(MergeSide::Local),
            MergeAction::TakeOnly(MergeSide::Remote),
            MergeAction::TakeBoth {
                first: MergeSide::Local,
            },
            MergeAction::TakeBoth {
                first: MergeSide::Remote,
            },
            MergeAction::TakeBase,
        ];
        decisions.into_iter().find_map(|action| {
            let open = ChangeDecision::open(self.origin);
            let (decision, _) = open.after(&action, self.origin)?;
            let mut text = String::new();
            self.push_text(&decision, inputs, &mut text);
            lines.iter().copied().eq(text.lines()).then_some(decision)
        })
    }
}

impl MergeDocument {
    /// Do something with one change. Returns the edit that brings the result
    /// up to date, or `None` when there was nothing to do.
    pub fn decide(
        &mut self,
        index: usize,
        action: MergeAction,
        result: &Rope,
    ) -> Option<MergeEdit> {
        self.decide_all([(index, action)], result)
    }

    /// Do something with several changes, given in order, as one edit.
    pub fn decide_all(
        &mut self,
        actions: impl IntoIterator<Item = (usize, MergeAction)>,
        result: &Rope,
    ) -> Option<MergeEdit> {
        let decided = actions
            .into_iter()
            .filter_map(|(index, action)| {
                let origin = self.change(index)?.origin;
                let (decision, text) = self.decision(index)?.after(&action, origin)?;
                Some((index, decision, text))
            })
            .collect();
        self.apply(decided, result)
    }

    /// Give changes, in order, other decisions and the texts that follow.
    pub(super) fn apply(
        &mut self,
        decided: Vec<(usize, ChangeDecision, DecidedText)>,
        result: &Rope,
    ) -> Option<MergeEdit> {
        debug_assert_eq!(result.len(), self.state.len);
        let (first, last) = (decided.first()?.0, decided.last()?.0);

        let (mut position, _) = self.state.record(first)?;
        let mut patch = Patch::default();
        let mut decided = decided.into_iter().peekable();
        for (mut record, index) in self
            .state
            .records_in(first..last + 1)
            .into_iter()
            .zip(first..)
        {
            let own = position + record.gap..position + record.gap + record.len;
            if index == first {
                patch.range = own.start..own.start;
            } else {
                patch
                    .text
                    .push_str(&result.text_for_range(position..own.start));
            }
            position = own.end;
            // Whether the text above has to end before this change starts.
            let mut starts_line = false;
            let text = match decided.next_if(|(decided, ..)| *decided == index) {
                Some((_, decision, text)) => {
                    record.decision = decision;
                    let is_new = matches!(text, DecidedText::Sides | DecidedText::Given(_));
                    let text = self.decided_text(index, &decision, text, own.clone(), result);
                    let is_followed = !own.is_empty() && own.end < self.state.len;
                    starts_line = (is_new || own.is_empty()) && (!text.is_empty() || is_followed);
                    text
                }
                None => result.text_for_range(own.clone()),
            };
            record.len = 0;
            patch.records.push(record);
            if starts_line {
                patch.end_last_line(self.inputs.line_ending(), result);
            }
            if let Some(record) = patch.records.last_mut() {
                record.len = text.len();
            }
            patch.text.push_str(&text);
        }
        patch.range.end = position;
        if position == self.state.len {
            patch.fit_final_newline(&self.inputs, result);
        }

        let Patch {
            range,
            text,
            records,
            grow_before,
            shrink_before,
        } = patch;
        self.state.len = self.state.len - range.len() + text.len();
        self.state.splice(first..last + 1, records);
        self.state
            .resize_text_before(first, grow_before, shrink_before);
        Some(MergeEdit { range, text }.trimmed(result))
    }

    fn decided_text(
        &self,
        index: usize,
        decision: &ChangeDecision,
        text: DecidedText,
        own: Range<usize>,
        result: &Rope,
    ) -> String {
        let change = &self.state.changes[index];
        let line_ending = self.inputs.line_ending();
        let mut out = String::new();
        match text {
            DecidedText::Sides => change.push_text(decision, &self.inputs, &mut out),
            DecidedText::Kept => out = result.text_for_range(own),
            DecidedText::Appended(side) => {
                out = result.text_for_range(own);
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push_str(line_ending);
                }
                self.inputs
                    .push_lines(side.into(), change.lines(side.into()), &mut out);
            }
            DecidedText::Given(text) => {
                out = text;
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push_str(line_ending);
                }
            }
        }
        out
    }
}

/// New text for a run of changes.
#[derive(Default)]
struct Patch {
    range: Range<usize>,
    text: String,
    records: Vec<ChangeRecord>,
    /// Bytes the patch adds to, or takes from, the text right before the first
    /// change.
    grow_before: usize,
    shrink_before: usize,
}

impl Patch {
    /// End the line above. The file may end there without a newline, or
    /// somebody joined that line with the change.
    fn end_last_line(&mut self, line_ending: &str, result: &Rope) {
        if self.text.is_empty() {
            let above = last_line_before(result, self.range.start);
            if !above.is_empty() && !above.ends_with('\n') {
                self.grow_before = line_ending.len();
                self.text.push_str(line_ending);
            }
        } else if !self.text.ends_with('\n') {
            resize_last_piece(&mut self.records, line_ending.len(), 0);
            self.text.push_str(line_ending);
        }
    }

    /// End the result the way its last line ends in the inputs.
    fn fit_final_newline(&mut self, inputs: &MergeInputs, result: &Rope) {
        if self.text.is_empty() {
            let above = last_line_before(result, self.range.start);
            let newline = trailing_newline(&above).len();
            let last_line = above.lines().next_back().unwrap_or_default();
            if newline > 0 && !inputs.ends_with_newline(last_line) {
                self.shrink_before = newline;
                self.range.start -= newline;
            }
            return;
        }
        let last_line = self.text.lines().next_back().unwrap_or_default();
        let is_merged = self.records.last().is_some_and(|last| {
            last.len > 0 && last.decision.edited && last.decision.rule.is_some()
        });
        let keeps_newline = if is_merged {
            inputs.a_side_ends_with_newline()
        } else {
            inputs.ends_with_newline(last_line)
        };
        if !keeps_newline {
            let newline = trailing_newline(&self.text).len();
            resize_last_piece(&mut self.records, 0, newline);
            self.text.truncate(self.text.len() - newline);
        }
    }
}

impl MergeState {
    /// Resize the text right before a change: the unchanged text there, or the
    /// nearest piece above it when there is none.
    fn resize_text_before(&mut self, index: usize, grow: usize, shrink: usize) {
        if grow == shrink {
            return;
        }
        let mut below = self.records_in(index..index + 1);
        let Some(own_len) = below
            .first_mut()
            .map(|record| std::mem::take(&mut record.len))
        else {
            return;
        };
        let mut start = index;
        while !resize_last_piece(&mut below, grow, shrink) && start > 0 {
            start -= 1;
            below.splice(0..0, self.records_in(start..start + 1));
        }
        if let Some(record) = below.last_mut() {
            record.len = own_len;
        }
        self.splice(start..index + 1, below);
    }
}

/// The last line that starts before `end`, up to there.
fn last_line_before(result: &Rope, end: usize) -> String {
    let point = result.offset_to_point(end);
    let row = if point.column == 0 {
        point.row.saturating_sub(1)
    } else {
        point.row
    };
    let start = result.point_to_offset(Point::new(row, 0));
    result.text_for_range(start.min(end)..end)
}
