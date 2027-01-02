//! Making a document from a merge plan or from conflict markers.

use super::marked::{KeptText, Mark, begun_in};
use super::{
    ChangeDecision, ChangeKind, ChangeOrigin, ChangeRecord, MarkedConflicts, MarkerStyle,
    MergeChange, MergeDocument, MergeInput, MergeInputs, MergeSide, MergeState, resize_last_piece,
    trailing_newline,
};
use gitcomet_core::conflict_session::{
    AutosolveRule, ConflictSession, MarkerSize, ParsedConflictBlockRanges,
    ParsedConflictSegmentRanges, parse_conflict_marker_ranges,
};
use gitcomet_core::merge::{AlignedRow, ManualAlignmentList, MergeBlock, MergePlan};
use gitcomet_core::text_format::{LineEnding, LineEndingStats};
use gitcomet_core::text_utils::{LineEndingDetectionMode, detect_line_ending_from_texts};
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
    pub(super) fn new(lines: impl Fn(MergeInput) -> Range<usize>) -> Self {
        let [base, local, remote] = MergeInput::ALL.map(lines);
        Self {
            base,
            local,
            remote,
        }
    }

    pub(super) fn of(&self, input: MergeInput) -> &Range<usize> {
        match input {
            MergeInput::Base => &self.base,
            MergeInput::Local => &self.local,
            MergeInput::Remote => &self.remote,
        }
    }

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
pub(super) struct Part<'text> {
    pub(super) change: MergeChange,
    pub(super) decision: ChangeDecision,
    /// The text of a part that is not what its decision says.
    text: Option<&'text str>,
    /// Whether nothing tells its lines from those of the part above.
    is_tied: bool,
}

impl<'text> Part<'text> {
    pub(super) fn new(
        change: MergeChange,
        decision: ChangeDecision,
        text: Option<&'text str>,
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
        let lines = lines.of(input);
        self.inputs.push_lines(input, lines, &mut self.text);
    }

    /// Bytes in the text so far.
    pub(super) fn len(&self) -> usize {
        self.text.len()
    }

    pub(super) fn change_count(&self) -> usize {
        self.changes.len()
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
        match part.text {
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

    /// End the text the way its last line does in the inputs, with a newline or
    /// without one.
    pub(super) fn end_like_inputs(&mut self) {
        let last_line = self.text.lines().next_back().unwrap_or_default();
        if self.inputs.ends_with_newline(last_line) {
            return self.end_line();
        }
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
}

impl MergeDocument {
    /// The document of a planned session with `text` as its result, that text as
    /// the result shows it, and which changes the conflicts are that it marks.
    /// `text` is what the file says now, or what an earlier document of it said.
    /// Without one the merge starts anew. `None` when the session has no plan.
    ///
    /// The result has the line endings of `text`, or else of the file on disk:
    /// Git stores LF in the stages of a file that it checks out with CRLF. While
    /// nothing is in the file, it gets those of the local side.
    pub fn from_session(
        session: &ConflictSession,
        text: Option<&str>,
    ) -> Option<(Self, String, MarkedConflicts)> {
        Self::of_session(None, session, text)
    }

    /// This merge with the versions of `session`, or still without them. `text`
    /// is what it says, with its open conflicts marked. What was decided about
    /// one side of them goes along, too.
    pub fn reopened(
        &self,
        session: Option<&ConflictSession>,
        text: &str,
    ) -> (Self, String, MarkedConflicts) {
        session
            .and_then(|session| Self::of_session(Some(self), session, Some(text)))
            .unwrap_or_else(|| {
                let marker_size = session.map_or(self.marker_size, |session| session.marker_size);
                Self::of_markers(Some(self), text, marker_size)
            })
    }

    fn of_session(
        before: Option<&Self>,
        session: &ConflictSession,
        text: Option<&str>,
    ) -> Option<(Self, String, MarkedConflicts)> {
        let own = text.or_else(|| session.current_text());
        let line_ending = [own, session.ours.as_text()]
            .into_iter()
            .flatten()
            .filter_map(|text| LineEndingStats::from_bytes(text.as_bytes()).uniform())
            .find(|ending| *ending != LineEnding::Cr)
            .map(LineEnding::as_str);
        let plan = session.merge_plan.as_ref()?;
        let line_ending = line_ending.unwrap_or(plan.line_ending);
        let (mut document, fresh) = Self::from_plan(plan, line_ending);
        document.marker_size = session.marker_size;
        Some(match text {
            Some(text) => document.adopt_from(before, &fresh, text),
            None => (document, fresh, MarkedConflicts::default()),
        })
    }

    /// The merge as `session` starts it, without what was decided and typed
    /// here, and its text.
    pub fn restarted(&self, session: &ConflictSession) -> Option<(Self, String)> {
        let plan = session.merge_plan.as_ref()?;
        let (mut document, text) = Self::from_plan(plan, self.inputs.line_ending());
        document.marker_size = self.marker_size;
        Some((document, text))
    }

    /// The document of a plan as it was made, and the text its result starts
    /// with.
    pub fn from_plan(plan: &MergePlan, line_ending: &'static str) -> (Self, String) {
        Self::from_aligned_plan(plan, &ManualAlignmentList::new(), line_ending)
    }

    /// The changes in some lines, going by nothing else.
    pub(super) fn changes_in(&self, lines: &InputLines) -> Vec<MergeChange> {
        let plan = lines.plan(&self.inputs);
        let (document, _) = Self::from_plan(&plan, self.inputs.line_ending());
        let changes = document.state.changes.iter().map(|change| {
            let own = InputLines::new(|input| {
                let first = lines.of(input).start;
                let own = change.lines(input);
                first + own.start..first + own.end
            });
            own.change(change.origin, change.whitespace_only)
        });
        changes.collect()
    }

    /// The document of a plan that was made with some lines aligned by hand.
    pub(super) fn from_aligned_plan(
        plan: &MergePlan,
        alignments: &ManualAlignmentList,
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
        for run in plan.blocks.chunk_by(|a, b| a.is_delta == b.is_delta) {
            if run.iter().any(|block| block.is_delta) {
                let mut parts = parts_of(plan, run, &mut lines);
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
        builder.end_like_inputs();
        let (state, text) = builder.finish();
        let mut document = Self {
            inputs: Arc::new(inputs),
            state,
            marker_size: MarkerSize::default(),
        };
        document.state.alignments = Arc::new(alignments.clone());
        (document, text)
    }

    /// The document of a file with conflict markers whose inputs are not loaded
    /// yet. It only knows the conflicts that are marked by markers of this size,
    /// and what those say of the inputs.
    pub fn from_markers(text: &str, marker_size: MarkerSize) -> (Self, String, MarkedConflicts) {
        Self::of_markers(None, text, marker_size)
    }

    fn of_markers(
        before: Option<&Self>,
        text: &str,
        marker_size: MarkerSize,
    ) -> (Self, String, MarkedConflicts) {
        use ParsedConflictSegmentRanges as Segment;

        let segments = parse_conflict_marker_ranges(text, marker_size);
        let mut begun = begun_in(before, &segments).into_iter();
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
        let (mut marks, mut kept, mut style) = (Vec::new(), Vec::new(), None);
        for segment in &segments {
            match segment {
                Segment::Text(range) => {
                    let count = count(range);
                    lines = lines.following(count, count, count);
                    kept.push(KeptText {
                        bytes: range.clone(),
                        start: builder.len(),
                    });
                    builder.push_unchanged(&lines);
                }
                Segment::Conflict(block) => {
                    let base = block.base.as_ref().filter(|_| has_base).map_or(0, count);
                    lines = lines.following(base, count(&block.ours), count(&block.theirs));
                    let change = lines.change(ChangeOrigin::Conflict, false);
                    marks.push(Mark {
                        bytes: block.marker_start..block.marker_end,
                        changes: marks.len()..marks.len() + 1,
                    });
                    let begun = begun.next().unwrap_or_default();
                    builder.push_change(&Part::new(change, begun, None));
                    style.get_or_insert_with(|| MarkerStyle::of(text, block));
                }
            }
        }
        builder.end_like_inputs();
        let (state, text) = builder.finish();
        let document = Self {
            inputs: Arc::new(inputs),
            state,
            marker_size,
        };
        (document, text, MarkedConflicts::new(marks, kept, style))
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
fn parts_of<'text>(
    plan: &MergePlan,
    blocks: &[MergeBlock],
    lines: &mut InputLines,
) -> Vec<Part<'text>> {
    let start = blocks.first().map_or(0, |block| block.rows.start);
    let end = blocks.last().map_or(start, |block| block.rows.end);
    let tied = tied_rows(&plan.rows[start..end], plan.has_base());
    let mut parts = Vec::new();
    for block in blocks {
        let rows = &plan.rows[block.rows.clone()];
        let mut row = block.rows.start - start;
        if block.original_conflict {
            *lines = lines.following_rows(rows, plan.has_base());
            let change = lines.change(ChangeOrigin::Conflict, block.whitespace_conflict);
            parts.push(Part {
                is_tied: tied[row],
                ..Part::open_conflict(change)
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
