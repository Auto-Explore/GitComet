//! Making a document from a merge plan or from conflict markers.

use super::{
    ChangeDecision, ChangeKind, ChangeOrigin, ChangeRecord, MergeChange, MergeDocument, MergeInput,
    MergeInputs, MergeSide, MergeState, resize_last_piece, trailing_newline,
};
use gitcomet_core::conflict_session::{
    AutosolveRule, ConflictRegionResolution, ConflictSession, ParsedConflictBlockRanges,
    ParsedConflictSegmentRanges, parse_conflict_marker_ranges,
};
use gitcomet_core::merge::{AlignedRow, ManualAlignmentList, MergePlan, MergeSource};
use gitcomet_core::text_format::{LineEnding, LineEndingStats};
use gitcomet_core::text_utils::{LineEndingDetectionMode, detect_line_ending_from_texts};
use rustc_hash::FxHashMap;
use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

/// The lines a stretch of the merge covers in every input.
#[derive(Clone, Debug, Default)]
pub(super) struct InputLines {
    pub(super) base: Range<usize>,
    pub(super) local: Range<usize>,
    pub(super) remote: Range<usize>,
}

impl InputLines {
    /// The stretch right after this one, with so many lines of every input.
    fn following(&self, base: usize, local: usize, remote: usize) -> Self {
        let after = |previous: &Range<usize>, count: usize| previous.end..previous.end + count;
        Self {
            base: after(&self.base, base),
            local: after(&self.local, local),
            remote: after(&self.remote, remote),
        }
    }

    fn following_rows(&self, rows: &[AlignedRow], has_base: bool) -> Self {
        let mut counts = [0usize; 3];
        for row in rows {
            for (count, line) in counts.iter_mut().zip([row.a, row.b, row.c]) {
                *count += usize::from(line.is_some());
            }
        }
        let [a, b, c] = counts;
        if has_base {
            self.following(a, b, c)
        } else {
            self.following(0, a, b)
        }
    }

    pub(super) fn change(&self, origin: ChangeOrigin, whitespace_only: bool) -> MergeChange {
        MergeChange {
            origin,
            base: self.base.clone(),
            local: self.local.clone(),
            remote: self.remote.clone(),
            whitespace_only,
        }
    }

    /// Who changed these lines, going by what they say.
    pub(super) fn origin(&self, inputs: &MergeInputs) -> ChangeOrigin {
        let local = inputs.side(MergeSide::Local).slice(&self.local);
        let remote = inputs.side(MergeSide::Remote).slice(&self.remote);
        if local.lines().eq(remote.lines()) {
            return ChangeOrigin::Both;
        }
        let Some(base) = inputs.text(MergeInput::Base) else {
            return ChangeOrigin::Conflict;
        };
        let base = base.slice(&self.base);
        if base.lines().eq(local.lines()) {
            ChangeOrigin::Remote
        } else if base.lines().eq(remote.lines()) {
            ChangeOrigin::Local
        } else {
            ChangeOrigin::Conflict
        }
    }
}

/// A block of the plan, or the part of one with a single origin.
pub(super) struct Part<'plan> {
    pub(super) change: MergeChange,
    pub(super) decision: ChangeDecision,
    /// The text of an edited part.
    text: Option<Cow<'plan, str>>,
    /// Whether nothing tells its lines from those of the part above.
    is_tied: bool,
}

impl<'plan> Part<'plan> {
    pub(super) fn new(
        change: MergeChange,
        decision: ChangeDecision,
        text: Option<Cow<'plan, str>>,
    ) -> Self {
        Self {
            change,
            decision,
            text,
            is_tied: false,
        }
    }

    pub(super) fn open_conflict(change: MergeChange) -> Self {
        Self::new(change, ChangeDecision::default(), None)
    }

    /// Lines the merge took without asking.
    pub(super) fn automatic(change: MergeChange) -> Self {
        let rule = match change.origin {
            ChangeOrigin::Local => AutosolveRule::OnlyOursChanged,
            ChangeOrigin::Remote => AutosolveRule::OnlyTheirsChanged,
            ChangeOrigin::Both | ChangeOrigin::Conflict => AutosolveRule::IdenticalSides,
        };
        let decision = ChangeDecision::for_sides(change.origin, |_| true, Some(rule));
        Self::new(change, decision, None)
    }

    fn is_open_conflict(&self) -> bool {
        !self.decision.is_resolved()
    }

    /// Whether this part joins the part above when one of them is an undecided
    /// conflict, so that taking a side never leaves some of the other's lines
    /// behind.
    fn joins(&self, above: &Self) -> bool {
        self.is_tied && self.can_join() && above.can_join()
    }

    /// Lines both sides agree on, and a conflict that is decided already, stay
    /// apart from others.
    fn can_join(&self) -> bool {
        match self.change.origin {
            ChangeOrigin::Conflict => self.is_open_conflict(),
            ChangeOrigin::Both => self.change.kind() == ChangeKind::Removed,
            ChangeOrigin::Local | ChangeOrigin::Remote => true,
        }
    }
}

/// Collects the result text and the changes in it, from top to bottom.
pub(super) struct Builder<'a> {
    inputs: &'a MergeInputs,
    text: String,
    /// Where the unchanged text after the last change starts.
    gap_start: usize,
    changes: Vec<MergeChange>,
    records: Vec<ChangeRecord>,
}

impl<'a> Builder<'a> {
    pub(super) fn new(inputs: &'a MergeInputs, capacity: usize) -> Self {
        Self {
            inputs,
            text: String::with_capacity(capacity),
            gap_start: 0,
            changes: Vec::new(),
            records: Vec::new(),
        }
    }

    fn push_unchanged(&mut self, lines: &InputLines) {
        let input = self.inputs.unchanged();
        let lines = match input {
            MergeInput::Base => &lines.base,
            _ => &lines.local,
        };
        self.inputs.push_lines(input, lines, &mut self.text);
    }

    /// Add text that belongs to no change.
    pub(super) fn push_text(&mut self, text: &str) {
        self.text.push_str(text);
    }

    /// Let what comes next start on a line of its own.
    pub(super) fn end_line(&mut self) {
        if self.text.is_empty() || self.text.ends_with('\n') {
            return;
        }
        let newline = self.inputs.line_ending();
        if self.gap_start == self.text.len() {
            resize_last_piece(&mut self.records, newline.len(), 0);
            self.gap_start += newline.len();
        }
        self.text.push_str(newline);
    }

    /// Add parts with no unchanged line between them.
    fn push_adjacent(&mut self, parts: &[Part<'_>]) {
        for run in parts.chunk_by(|above, part| part.joins(above)) {
            let (Some(first), Some(last)) = (run.first(), run.last()) else {
                continue;
            };
            if run.len() > 1 && run.iter().any(Part::is_open_conflict) {
                let (first, last) = (&first.change, &last.change);
                self.push_change(&Part::open_conflict(MergeChange {
                    origin: ChangeOrigin::Conflict,
                    base: first.base.start..last.base.end,
                    local: first.local.start..last.local.end,
                    remote: first.remote.start..last.remote.end,
                    whitespace_only: run.iter().all(|part| part.change.whitespace_only),
                }));
            } else {
                run.iter().for_each(|part| self.push_change(part));
            }
        }
    }

    pub(super) fn push_change(&mut self, part: &Part<'_>) {
        let change = &part.change;
        let start = self.text.len();
        match &part.text {
            Some(text) => self.text.push_str(text),
            None => change.push_text(&part.decision, self.inputs, &mut self.text),
        }
        self.records.push(ChangeRecord {
            gap: start - self.gap_start,
            len: self.text.len() - start,
            decision: part.decision,
            is_conflict: change.is_conflict(),
        });
        self.changes.push(change.clone());
        self.gap_start = self.text.len();
    }

    /// End the text the way `other` ends, with a newline or without one.
    pub(super) fn end_like(&mut self, other: &str) {
        if other.ends_with('\n') {
            self.end_line();
        } else {
            self.cut_newline();
        }
    }

    fn cut_newline(&mut self) {
        let newline = trailing_newline(&self.text).len();
        if self.gap_start == self.text.len() {
            resize_last_piece(&mut self.records, 0, newline);
            self.gap_start -= newline;
        }
        self.text.truncate(self.text.len() - newline);
    }

    pub(super) fn finish(self) -> (MergeState, String) {
        let state = MergeState::new(self.changes, self.records, self.text.len());
        (state, self.text)
    }

    /// The state and the text, which ends the way its last line does in the
    /// inputs.
    fn finish_from_inputs(mut self) -> (MergeState, String) {
        let last_line = self.text.lines().next_back().unwrap_or_default();
        if !self.inputs.ends_with_newline(last_line) {
            self.cut_newline();
        }
        self.finish()
    }
}

impl MergeDocument {
    /// The document of a planned session with `text` as its result, and that
    /// text as the result shows it. `text` is what the file says now, or what
    /// an earlier document of it said. `None` when the session has no plan.
    ///
    /// The result has the line endings of `text`: Git stores LF in the stages
    /// of a file that it checks out with CRLF.
    pub fn from_session(session: &ConflictSession, text: Option<&str>) -> Option<(Self, String)> {
        let line_ending = text
            .and_then(|text| LineEndingStats::from_bytes(text.as_bytes()).uniform())
            .filter(|ending| *ending != LineEnding::Cr)
            .map(LineEnding::as_str);
        let (document, fresh) = Self::from_planned(session, line_ending)?;
        Some(match text {
            Some(text) => document.adopt(&fresh, text),
            None => (document, fresh),
        })
    }

    /// The merge as `session` starts it, without what was decided and typed
    /// here, and its text.
    pub fn restarted(&self, session: &ConflictSession) -> Option<(Self, String)> {
        Self::from_planned(session, Some(self.inputs.line_ending()))
    }

    fn from_planned(
        session: &ConflictSession,
        line_ending: Option<&'static str>,
    ) -> Option<(Self, String)> {
        let plan = session.merge_plan.as_ref()?;
        let rules = session
            .region_plan_blocks
            .iter()
            .zip(&session.regions)
            .filter_map(|(&block, region)| match &region.resolution {
                ConflictRegionResolution::AutoResolved { rule, .. } => Some((block, *rule)),
                _ => None,
            })
            .collect();
        let line_ending = line_ending.unwrap_or(plan.line_ending);
        let alignments = &session.manual_alignments;
        Some(Self::from_aligned_plan(
            plan,
            alignments,
            &rules,
            line_ending,
        ))
    }

    /// The document of a plan without any decision by a person, and the text
    /// its result starts with. `rules` names the rule that decided a conflict,
    /// by the index of its block.
    pub fn from_plan(
        plan: &MergePlan,
        rules: &FxHashMap<usize, AutosolveRule>,
        line_ending: &'static str,
    ) -> (Self, String) {
        Self::from_aligned_plan(plan, &ManualAlignmentList::new(), rules, line_ending)
    }

    fn from_aligned_plan(
        plan: &MergePlan,
        alignments: &ManualAlignmentList,
        rules: &FxHashMap<usize, AutosolveRule>,
        line_ending: &'static str,
    ) -> (Self, String) {
        let inputs = MergeInputs::new(
            plan.base.clone(),
            plan.local.clone(),
            plan.remote.clone(),
            line_ending,
        );
        let mut builder = Builder::new(&inputs, plan.local.len().max(plan.remote.len()));
        let mut lines = InputLines::default();
        let mut index = 0;
        for run in plan.blocks.chunk_by(|a, b| a.is_delta == b.is_delta) {
            let blocks = index..index + run.len();
            index = blocks.end;
            if run.iter().any(|block| block.is_delta) {
                let mut parts = parts_of(plan, blocks, &inputs, &mut lines, rules);
                for part in &mut parts {
                    part.is_tied &= !starts_at_alignment(&part.change, alignments);
                }
                builder.push_adjacent(&parts);
            } else {
                for block in run {
                    let rows = &plan.rows[block.rows.clone()];
                    lines = lines.following_rows(rows, plan.has_base());
                    builder.push_unchanged(&lines);
                }
            }
        }
        let last_is_given = plan
            .blocks
            .last()
            .is_some_and(|block| block.manual_content.is_some());
        let (state, text) = if last_is_given {
            builder.finish()
        } else {
            builder.finish_from_inputs()
        };
        let mut document = Self {
            inputs: Arc::new(inputs),
            state,
        };
        document.state.alignments = Arc::new(alignments.clone());
        (document, text)
    }

    /// The document of a file with conflict markers whose inputs are not loaded
    /// yet. It only knows the marked conflicts, and what the markers say of the
    /// inputs.
    pub fn from_markers(text: &str) -> (Self, String) {
        use ParsedConflictSegmentRanges as Segment;

        let segments = parse_conflict_marker_ranges(text);
        let has_base = segments.iter().all(|segment| match segment {
            Segment::Text(_) => true,
            Segment::Conflict(block) => block.base.is_some(),
        });
        let input = |own: fn(&ParsedConflictBlockRanges) -> Range<usize>| -> Arc<str> {
            segments
                .iter()
                .map(|segment| match segment {
                    Segment::Text(range) => &text[range.clone()],
                    Segment::Conflict(block) => &text[own(block)],
                })
                .collect::<String>()
                .into()
        };
        let inputs = MergeInputs::new(
            has_base.then(|| input(|block| block.base.clone().unwrap_or_default())),
            input(|block| block.ours.clone()),
            input(|block| block.theirs.clone()),
            detect_line_ending_from_texts([text], LineEndingDetectionMode::DominantCrlfVsLf),
        );

        let count = |range: &Range<usize>| text[range.clone()].lines().count();
        let mut builder = Builder::new(&inputs, text.len());
        let mut lines = InputLines::default();
        for segment in &segments {
            match segment {
                Segment::Text(range) => {
                    let count = count(range);
                    lines = lines.following(count, count, count);
                    builder.push_unchanged(&lines);
                }
                Segment::Conflict(block) => {
                    let base = block.base.as_ref().filter(|_| has_base).map_or(0, count);
                    lines = lines.following(base, count(&block.ours), count(&block.theirs));
                    let change = lines.change(ChangeOrigin::Conflict, false);
                    builder.push_change(&Part::open_conflict(change));
                }
            }
        }
        let (state, text) = builder.finish_from_inputs();
        let inputs = Arc::new(inputs);
        (Self { inputs, state }, text)
    }
}

/// Whether lines that were aligned by hand start or end where a change starts.
/// They say themselves which of the lines around them stand for which.
fn starts_at_alignment(change: &MergeChange, alignments: &ManualAlignmentList) -> bool {
    let start = [&change.base, &change.local, &change.remote].map(|lines| lines.start);
    alignments.iter().any(|entry| {
        let lines = [&entry.base, &entry.local, &entry.remote];
        lines.map(|lines| lines.start) == start || lines.map(|lines| lines.end) == start
    })
}

/// The parts of `blocks`, which have no unchanged line between them. `lines`
/// are those above.
fn parts_of<'plan>(
    plan: &'plan MergePlan,
    blocks: Range<usize>,
    inputs: &MergeInputs,
    lines: &mut InputLines,
    rules: &FxHashMap<usize, AutosolveRule>,
) -> Vec<Part<'plan>> {
    let run = &plan.blocks[blocks.clone()];
    let start = run.first().map_or(0, |block| block.rows.start);
    let end = run.last().map_or(start, |block| block.rows.end);
    let tied = tied_rows(&plan.rows[start..end], plan.has_base());
    let mut parts = Vec::new();
    for (block, index) in run.iter().zip(blocks) {
        let rows = &plan.rows[block.rows.clone()];
        let mut row = block.rows.start - start;
        let is_automatic = !block.original_conflict
            && block.manual_content.is_none()
            && block.selection == block.automatic_selection;
        if !is_automatic {
            *lines = lines.following_rows(rows, plan.has_base());
            let rule = rules.get(&index).copied();
            parts.push(Part {
                is_tied: tied[row],
                ..decided_part(plan, index, inputs, lines, rule)
            });
            continue;
        }
        // Lines only remote changed and lines both changed alike share a
        // block, because both come from the remote file. They are two changes
        // to somebody who wants to undo one.
        for rows in rows.chunk_by(|a, b| row_origin(a) == row_origin(b)) {
            *lines = lines.following_rows(rows, plan.has_base());
            parts.push(Part {
                is_tied: tied[row],
                ..Part::automatic(lines.change(row_origin(&rows[0]), false))
            });
            row += rows.len();
        }
    }
    parts
}

/// For every one of some changed rows, whether its lines belong with those
/// above: a side replaced lines there and here by more or by fewer, and nothing
/// tells which of them stand for which.
fn tied_rows(rows: &[AlignedRow], has_base: bool) -> Vec<bool> {
    if !has_base {
        return vec![true; rows.len()];
    }
    let mut tied = vec![false; rows.len()];
    for side in MergeSide::ALL {
        let own = |row: &AlignedRow| match side {
            MergeSide::Local => (row.b, row.equal_ab),
            MergeSide::Remote => (row.c, row.equal_ac),
        };
        let is_unchanged = |row: &AlignedRow| {
            let (line, is_equal) = own(row);
            row.a.is_some() && line.is_some() && is_equal
        };
        let mut start = 0;
        for hunk in rows.split_inclusive(is_unchanged) {
            let end = start + hunk.len();
            // Rows with a line of the other side only are not part of it.
            let changed = |row: &AlignedRow| {
                let (line, _) = own(row);
                (row.a.is_some() || line.is_some()) && !is_unchanged(row)
            };
            let first = hunk.iter().position(changed);
            let last = hunk.iter().rposition(changed);
            if let (Some(first), Some(last)) = (first, last) {
                let hunk = &hunk[first..=last];
                let is_paired = |row: &AlignedRow| row.a.is_some() == own(row).0.is_some();
                if !hunk.iter().all(is_paired) {
                    tied[start + first + 1..=start + last].fill(true);
                }
            }
            start = end;
        }
    }
    tied
}

/// Who changed a row of the plan that is not a conflict.
fn row_origin(row: &AlignedRow) -> ChangeOrigin {
    match (row.a, row.b, row.c) {
        (Some(_), None, None) => ChangeOrigin::Both,
        (_, Some(_), Some(_)) if row.equal_bc => ChangeOrigin::Both,
        (Some(_), Some(_), _) if row.equal_ab => ChangeOrigin::Remote,
        (None, None, Some(_)) => ChangeOrigin::Remote,
        _ => ChangeOrigin::Local,
    }
}

/// A conflict block, or one whose automatic decision was replaced.
fn decided_part<'plan>(
    plan: &'plan MergePlan,
    index: usize,
    inputs: &MergeInputs,
    lines: &InputLines,
    rule: Option<AutosolveRule>,
) -> Part<'plan> {
    let block = &plan.blocks[index];
    if !block.is_resolved() {
        let origin = ChangeOrigin::Conflict;
        return Part::open_conflict(lines.change(origin, block.whitespace_conflict));
    }
    let origin = lines.origin(inputs);
    let change = lines.change(origin, block.whitespace_conflict);
    if let Some(text) = &block.manual_content {
        // The rules write the text of a side.
        let lines: Vec<_> = text.lines().collect();
        return match change.decision_with_lines(&lines, inputs) {
            Some(decision) => Part::new(change, ChangeDecision { rule, ..decision }, None),
            None => {
                let decision = ChangeDecision::for_text(origin, rule);
                Part::new(change, decision, Some(Cow::Borrowed(text)))
            }
        };
    }

    let source_of = |side| match side {
        MergeSide::Local => plan.local_source(),
        MergeSide::Remote => plan.remote_source(),
    };
    let selects = |side| block.selection.contains(source_of(side));
    let sides = MergeSide::ALL
        .into_iter()
        .filter(|&side| selects(side))
        .count();
    let uses_base = plan.has_base() && block.selection.contains(MergeSource::A);
    if (uses_base && sides > 0) || (sides > 1 && origin != ChangeOrigin::Conflict) {
        // More texts than the applied sides can stand for.
        let mut text = String::new();
        for source in block.selection.iter() {
            let input = if source == plan.local_source() {
                MergeInput::Local
            } else if source == plan.remote_source() {
                MergeInput::Remote
            } else {
                MergeInput::Base
            };
            inputs.push_lines(input, change.lines(input), &mut text);
        }
        let decision = ChangeDecision::for_text(origin, rule);
        return Part::new(change, decision, Some(Cow::Owned(text)));
    }
    let chosen = |side| selects(side) || (origin == ChangeOrigin::Both && selects(side.other()));
    let first = block.selection.as_slice().first();
    let decision = ChangeDecision {
        remote_first: first == Some(&source_of(MergeSide::Remote)),
        ..ChangeDecision::for_sides(origin, chosen, rule)
    };
    Part::new(change, decision, None)
}
