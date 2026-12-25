//! Opening a file that already has a text: one that was resolved in part
//! before, by hand or by another tool.
//!
//! The text on disk is compared with the one this document starts with, in
//! which every undecided conflict shows its local side. A marker block in the
//! file stands for the same side, so what is left between the two texts is
//! what somebody did.

use super::{
    ChangeDecision, ChangeRecord, MarkedConflicts, MergeChange, MergeDocument, MergeInput,
    MergeSide, MergeState, overlap, resize_last_piece,
};
use gitcomet_core::conflict_session::{
    ParsedConflictBlockRanges, ParsedConflictSegmentRanges, parse_conflict_marker_ranges,
};
use gitcomet_core::merge::differing_line_ranges;
use gpui_sum_tree::SumTree;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

/// Unchanged lines beside a conflict that another tool may put between its
/// markers.
const MARKED_CONTEXT_LINES: usize = 16;

/// Lines that stand for the markers around a conflict in both texts. They name
/// what the sides say, so that a marked conflict is compared with its own.
struct Anchors([String; 2]);

impl Anchors {
    fn new<'a>(
        local: impl Iterator<Item = &'a str>,
        remote: impl Iterator<Item = &'a str>,
    ) -> Self {
        let mut hasher = DefaultHasher::new();
        local.collect::<Vec<_>>().hash(&mut hasher);
        remote.collect::<Vec<_>>().hash(&mut hasher);
        let hash = hasher.finish();
        // No line of a text has a NUL in it.
        Self([format!("\0<{hash:x}"), format!("\0>{hash:x}")])
    }
}

/// A conflict the file marks.
struct MarkedConflict<'a> {
    parsed: ParsedConflictBlockRanges,
    anchors: &'a Anchors,
    /// The local lines between the markers, and the anchors around them.
    lines: Range<usize>,
}

/// The file's lines, with the local side in place of every marked conflict.
struct ExistingText<'a> {
    text: &'a str,
    lines: Vec<&'a str>,
    /// The byte every line starts at. Markers belong to the anchors.
    starts: Vec<usize>,
    marked: Vec<MarkedConflict<'a>>,
}

impl<'a> ExistingText<'a> {
    fn new(
        text: &'a str,
        segments: &[ParsedConflictSegmentRanges],
        anchors: &'a [Anchors],
    ) -> Self {
        let mut existing = Self {
            text,
            lines: Vec::new(),
            starts: Vec::new(),
            marked: Vec::new(),
        };
        let mut anchors = anchors.iter();
        for segment in segments {
            match segment {
                ParsedConflictSegmentRanges::Text(range) => existing.push_lines(range.clone()),
                ParsedConflictSegmentRanges::Conflict(parsed) => {
                    let Some(anchors) = anchors.next() else {
                        continue;
                    };
                    let first = existing.lines.len();
                    existing.push_line(&anchors.0[0], parsed.marker_start);
                    existing.push_lines(parsed.ours.clone());
                    existing.push_line(&anchors.0[1], parsed.ours.end);
                    existing.marked.push(MarkedConflict {
                        parsed: parsed.clone(),
                        anchors,
                        lines: first..existing.lines.len(),
                    });
                }
            }
        }
        existing
    }

    fn push_line(&mut self, line: &'a str, start: usize) {
        self.lines.push(line);
        self.starts.push(start);
    }

    fn push_lines(&mut self, range: Range<usize>) {
        let mut start = range.start;
        for line in self.text[range].split_inclusive('\n') {
            self.push_line(line.lines().next().unwrap_or_default(), start);
            start += line.len();
        }
    }

    fn bytes(&self, lines: &Range<usize>) -> Range<usize> {
        let start = |line| self.starts.get(line).copied().unwrap_or(self.text.len());
        start(lines.start)..start(lines.end)
    }
}

/// Where lines of the fresh text are in the existing one.
pub(super) struct LineMap(pub(super) Vec<(Range<usize>, Range<usize>)>);

impl LineMap {
    /// The difference that covers or touches the boundary above `line`.
    fn at(&self, line: usize) -> Result<&(Range<usize>, Range<usize>), usize> {
        let index = self.0.partition_point(|(fresh, _)| fresh.end < line);
        match self.0.get(index) {
            Some(hunk) if hunk.0.start <= line => Ok(hunk),
            _ => Err(match index.checked_sub(1) {
                Some(above) => line - self.0[above].0.end + self.0[above].1.end,
                None => line,
            }),
        }
    }

    /// Where a change that starts at `line` starts. Lines that somebody put
    /// right above it are part of it when `wide`.
    pub(super) fn start(&self, line: usize, wide: bool) -> usize {
        match self.at(line) {
            Err(line) => line,
            Ok((fresh, existing)) if !wide && line == fresh.end => existing.end,
            Ok((fresh, existing)) => existing.start + (line - fresh.start).min(existing.len()),
        }
    }

    /// Where a change that ends above `line` ends.
    pub(super) fn end(&self, line: usize, wide: bool) -> usize {
        match self.at(line) {
            Err(line) => line,
            Ok((fresh, existing)) if !wide && line == fresh.start => existing.start,
            Ok((fresh, existing)) => existing.end - (fresh.end - line).min(existing.len()),
        }
    }

    /// Where `lines` may be, from the most of what is there now to the least.
    fn spans(&self, lines: &FreshLines) -> impl Iterator<Item = Range<usize>> + use<> {
        let edges = [
            (&lines.all, true),
            (&lines.all, false),
            (&lines.text, false),
        ];
        let starts = edges.map(|(lines, wide)| self.start(lines.start, wide));
        let ends = edges.map(|(lines, wide)| self.end(lines.end, wide));
        starts
            .into_iter()
            .flat_map(move |start| ends.map(|end| start..end.max(start)))
    }
}

/// Changes that some markers in the file are about.
struct MarkedChanges {
    changes: Range<usize>,
    lines: Range<usize>,
    marked: Range<usize>,
    /// The markers are around exactly this conflict.
    is_exact: bool,
}

/// The lines of one change in the fresh text.
struct FreshLines {
    text: Range<usize>,
    /// The same with the anchors around an undecided conflict.
    all: Range<usize>,
}

impl FreshLines {
    fn has_anchors(&self) -> bool {
        self.all != self.text
    }
}

/// The lines of the text a document starts with.
struct FreshText<'a> {
    lines: Vec<&'a str>,
    changes: Vec<FreshLines>,
}

impl MergeDocument {
    /// This document with an existing text of the file as its result.
    ///
    /// `fresh` is the text the document starts with. Conflicts the file still
    /// marks are undecided, and a change whose text is that of a side is
    /// decided for that side. Whatever else is in the file stays as it is.
    pub fn adopt(&self, fresh: &str, text: &str) -> (Self, String, MarkedConflicts) {
        let segments = parse_conflict_marker_ranges(text);
        let marked_anchors: Vec<_> = segments
            .iter()
            .filter_map(|segment| match segment {
                ParsedConflictSegmentRanges::Text(_) => None,
                ParsedConflictSegmentRanges::Conflict(parsed) => Some(Anchors::new(
                    text[parsed.ours.clone()].lines(),
                    text[parsed.theirs.clone()].lines(),
                )),
            })
            .collect();
        let existing = ExistingText::new(text, &segments, &marked_anchors);
        let open_anchors: Vec<_> = self
            .open_conflicts()
            .map(|(_, change)| {
                let lines = |side: MergeSide| {
                    let lines = change.lines(side.into());
                    self.inputs.side(side).slice(lines).lines()
                };
                Anchors::new(lines(MergeSide::Local), lines(MergeSide::Remote))
            })
            .collect();
        let fresh_text = self.fresh_text(fresh, &open_anchors);
        let map = LineMap(differing_line_ranges(
            fresh_text.lines.iter().copied(),
            existing.lines.iter().copied(),
        ));
        let marked = self.marked_changes(&existing, &fresh_text, &map);
        let groups = marked.iter();
        let conflicts =
            MarkedConflicts::new(groups.map(|group| (group.marked.clone(), group.changes.clone())));
        let is_exact =
            marked.len() == existing.marked.len() && marked.iter().all(|group| group.is_exact);
        if !is_exact && self.is_untouched(&existing) {
            return (self.clone(), fresh.to_string(), conflicts);
        }
        let mut marked = marked.into_iter().peekable();

        let records = self.state.records_in(0..self.state.changes.len());
        let mut adopted = Adopted::new(text, self.inputs.line_ending());
        let mut index = 0;
        // The first line that belongs to no change yet.
        let mut free = 0;
        while index < records.len() {
            if let Some(group) = marked.next_if(|group| group.changes.start == index) {
                index = group.changes.end;
                free = group.lines.end;
                let bytes = existing.bytes(&group.lines);
                if group.is_exact || self.is_as_written(&group, &existing) {
                    let start = self.result_start(group.changes.start);
                    adopted.push_fresh(bytes, &fresh[start..], &records[group.changes]);
                } else {
                    adopted.push_typed(bytes, &self.state.changes[group.changes]);
                }
                continue;
            }
            let limit = marked
                .peek()
                .map_or(existing.lines.len(), |group| group.lines.start)
                .max(free);
            let spans = || {
                map.spans(&fresh_text.changes[index])
                    .map(move |span| span.start.clamp(free, limit)..span.end.clamp(free, limit))
            };
            let known = spans().find_map(|span| {
                let lines = &existing.lines[span.clone()];
                Some((span, self.decision_with_lines(index, fresh, lines)?))
            });
            let (span, decision) = known.unwrap_or_else(|| {
                let typed = ChangeDecision::for_text(self.state.changes[index].origin, None);
                (spans().next().unwrap_or(free..free), typed)
            });
            free = span.end;
            adopted.push_change(existing.bytes(&span), decision, records[index].is_conflict);
            index += 1;
        }

        let (records, text) = adopted.finish();
        let state = MergeState {
            records: SumTree::from_iter(records, ()),
            len: text.len(),
            ..self.state.clone()
        };
        let inputs = Arc::clone(&self.inputs);
        (Self { inputs, state }, text, conflicts)
    }

    fn result_start(&self, index: usize) -> usize {
        self.result_range(index)
            .map_or(self.state.len, |range| range.start)
    }

    fn fresh_text<'a>(&'a self, fresh: &'a str, anchors: &'a [Anchors]) -> FreshText<'a> {
        let mut lines = Vec::new();
        let mut changes = Vec::with_capacity(self.state.changes.len());
        let mut anchors = anchors.iter();
        let mut position = 0;
        for (record, change) in self.state.records.iter().zip(self.state.changes.iter()) {
            let own = position + record.gap..position + record.gap + record.len;
            lines.extend(fresh[position..own.start].lines());
            position = own.end;
            let anchors = anchors
                .by_ref()
                .take(usize::from(record.is_open_conflict()));
            let first = lines.len();
            let Some(Anchors([above, below])) = anchors.last() else {
                lines.extend(fresh[own].lines());
                changes.push(FreshLines {
                    text: first..lines.len(),
                    all: first..lines.len(),
                });
                continue;
            };
            lines.push(above);
            let local = self.inputs.side(MergeSide::Local);
            lines.extend(local.slice(&change.local).lines());
            lines.push(below);
            changes.push(FreshLines {
                text: first + 1..lines.len() - 1,
                all: first..lines.len(),
            });
        }
        lines.extend(fresh[position..].lines());
        FreshText { lines, changes }
    }

    /// The changes every marked conflict of the file is about.
    fn marked_changes(
        &self,
        existing: &ExistingText<'_>,
        fresh: &FreshText<'_>,
        map: &LineMap,
    ) -> Vec<MarkedChanges> {
        if existing.marked.is_empty() {
            return Vec::new();
        }
        let spans: Vec<_> = fresh
            .changes
            .iter()
            .map(|lines| map.spans(lines).next().unwrap_or_default())
            .collect();
        let mut groups: Vec<MarkedChanges> = Vec::new();
        for (position, marked) in existing.marked.iter().enumerate() {
            let candidates = spans.partition_point(|span| span.end < marked.lines.start);
            let near = spans[candidates..]
                .iter()
                .take_while(|span| span.start <= marked.lines.end);
            let mut covered = near
                .zip(candidates..)
                .filter(|(span, _)| span.is_empty() || overlap(span, &marked.lines) > 0)
                .map(|(_, index)| index)
                .collect::<Vec<_>>()
                .into_iter();
            let free = groups.last().map_or(0, |group| group.changes.end);
            let exact = covered.clone().find(|&index| {
                let lines = &fresh.changes[index];
                let first_line = fresh.lines.get(lines.all.start);
                index >= free
                    // A change without lines can be right above an undecided one.
                    && lines.has_anchors()
                    && first_line.is_some_and(|line| *line == marked.anchors.0[0])
            });
            if let Some(index) = exact {
                groups.push(MarkedChanges {
                    changes: index..index + 1,
                    lines: marked.lines.clone(),
                    marked: position..position + 1,
                    is_exact: true,
                });
                continue;
            }
            let Some(first) = covered.next() else {
                continue;
            };
            let last = covered.next_back().unwrap_or(first);
            let lines =
                spans[first].start.min(marked.lines.start)..spans[last].end.max(marked.lines.end);
            match groups.last_mut() {
                Some(above) if first < above.changes.end || lines.start < above.lines.end => {
                    above.changes.end = above.changes.end.max(last + 1);
                    above.lines.end = above.lines.end.max(lines.end);
                    above.marked.end = position + 1;
                    above.is_exact = false;
                }
                _ => groups.push(MarkedChanges {
                    changes: first..last + 1,
                    lines,
                    marked: position..position + 1,
                    is_exact: false,
                }),
            }
        }
        groups
    }

    /// Whether the file is as the tool that merged it left it, although its
    /// conflicts are not where this document has them. Tools do not agree on
    /// which lines belong together, but none adds a line of its own, and none
    /// leaves out a line of a side unless the other side changed it.
    fn is_untouched(&self, existing: &ExistingText<'_>) -> bool {
        // Per line, how often it is missing from the file for each side. A
        // seeded hash: the keys come from files anybody may have written.
        let mut missing: HashMap<&str, [isize; 2]> = HashMap::new();
        let base = self.inputs.text(MergeInput::Base);
        for line in base.iter().flat_map(|base| base.text().lines()) {
            missing.entry(line).or_default();
        }
        for (index, side) in MergeSide::ALL.into_iter().enumerate() {
            for line in self.inputs.side(side).text().lines() {
                missing.entry(line).or_default()[index] += 1;
            }
            for change in self.state.changes.iter() {
                if change.origin.includes(side.other()) {
                    let replaced = base.map_or("", |base| base.slice(&change.base));
                    for line in replaced.lines() {
                        missing.entry(line).or_default()[index] -= 1;
                    }
                }
            }
        }

        let mut is_known = true;
        let mut found = |text: Range<usize>, sides: [isize; 2]| {
            for line in existing.text[text].lines() {
                match missing.get_mut(line) {
                    Some(missing) => (0..2).for_each(|side| missing[side] -= sides[side]),
                    None => is_known = false,
                }
            }
        };
        let mut position = 0;
        for MarkedConflict { parsed, .. } in &existing.marked {
            found(position..parsed.marker_start, [1, 1]);
            found(parsed.ours.clone(), [1, 0]);
            found(parsed.theirs.clone(), [0, 1]);
            position = parsed.marker_end;
        }
        found(position..existing.text.len(), [1, 1]);
        is_known && missing.values().flatten().all(|&missing| missing <= 0)
    }

    /// Whether every line in and around some marked conflicts comes from the
    /// inputs. The conflicts are undecided then, wherever they start and end.
    fn is_as_written(&self, group: &MarkedChanges, existing: &ExistingText<'_>) -> bool {
        let marked = &existing.marked[group.marked.clone()];
        let mut written = Vec::new();
        let mut line = group.lines.start;
        for marked in marked {
            written.extend(&existing.lines[line..marked.lines.start]);
            line = marked.lines.end;
            let parsed = &marked.parsed;
            for range in [
                Some(&parsed.ours),
                parsed.base.as_ref(),
                Some(&parsed.theirs),
            ] {
                written.extend(
                    range
                        .into_iter()
                        .flat_map(|range| existing.text[range.clone()].lines()),
                );
            }
        }
        written.extend(&existing.lines[line..group.lines.end]);

        let context = MARKED_CONTEXT_LINES + written.len();
        let changes = &self.state.changes[group.changes.clone()];
        let (Some(first), Some(last)) = (changes.first(), changes.last()) else {
            return false;
        };
        // A seeded hash: the keys come from files anybody may have written.
        let known: HashSet<&str> = MergeInput::ALL
            .into_iter()
            .filter_map(|input| Some((input, self.inputs.text(input)?)))
            .flat_map(|(input, text)| {
                let start = first.lines(input).start.saturating_sub(context);
                text.slice(&(start..last.lines(input).end + context))
                    .lines()
            })
            .collect();
        written.iter().all(|line| known.contains(line))
    }

    /// The decision that gives a change these lines, or `None` when they were
    /// typed. `fresh` is the text the document starts with.
    fn decision_with_lines(
        &self,
        index: usize,
        fresh: &str,
        lines: &[&str],
    ) -> Option<ChangeDecision> {
        let (_, record) = self.state.record(index)?;
        let own = &fresh[self.result_range(index)?];
        if !record.is_open_conflict() && lines.iter().copied().eq(own.lines()) {
            return Some(record.decision);
        }
        self.state.changes[index].decision_with_lines(lines, &self.inputs)
    }
}

/// The adopted text, put together from top to bottom.
struct Adopted<'a> {
    existing: &'a str,
    line_ending: &'static str,
    /// How much of the existing text is in, or was replaced.
    position: usize,
    text: String,
    records: Vec<ChangeRecord>,
}

impl<'a> Adopted<'a> {
    fn new(existing: &'a str, line_ending: &'static str) -> Self {
        Self {
            existing,
            line_ending,
            position: 0,
            text: String::with_capacity(existing.len()),
            records: Vec::new(),
        }
    }

    /// Add text below what is there, which may have been the end of a file
    /// without a final newline.
    fn push(&mut self, text: &str) {
        if !text.is_empty() && !self.text.is_empty() && !self.text.ends_with('\n') {
            self.text.push_str(self.line_ending);
            resize_last_piece(&mut self.records, self.line_ending.len(), 0);
        }
        self.text.push_str(text);
    }

    /// Copy the text above `start`, which no change has. Returns its length.
    fn push_gap(&mut self, start: usize) -> usize {
        let start = start.max(self.position);
        let gap = &self.existing[self.position..start];
        self.position = start;
        self.push(gap);
        gap.len()
    }

    fn push_change(&mut self, bytes: Range<usize>, decision: ChangeDecision, is_conflict: bool) {
        let gap = self.push_gap(bytes.start);
        let end = bytes.end.max(self.position);
        let own = &self.existing[self.position..end];
        self.position = end;
        self.push_record(gap, own, decision, is_conflict);
    }

    fn push_record(&mut self, gap: usize, own: &str, decision: ChangeDecision, is_conflict: bool) {
        if gap == 0 {
            self.push(own);
        } else {
            // Right below its own gap, which is not in `records` yet.
            self.text.push_str(own);
        }
        self.records.push(ChangeRecord {
            gap,
            len: own.len(),
            decision,
            is_conflict,
        });
    }

    /// Replace `bytes` with changes as the document starts with them. `fresh`
    /// starts at the first one.
    fn push_fresh(&mut self, bytes: Range<usize>, fresh: &str, records: &[ChangeRecord]) {
        let mut gap = self.push_gap(bytes.start);
        self.position = bytes.end.max(self.position);
        let mut start = 0;
        for (index, record) in records.iter().enumerate() {
            if index > 0 {
                gap = record.gap;
                self.push(&fresh[start..start + gap]);
                start += gap;
            }
            let own = &fresh[start..start + record.len];
            start += record.len;
            self.push_record(gap, own, record.decision, record.is_conflict);
        }
    }

    /// Keep `bytes`, markers included, as the typed text of these changes.
    fn push_typed(&mut self, mut bytes: Range<usize>, changes: &[MergeChange]) {
        for change in changes {
            let decision = ChangeDecision::for_text(change.origin, None);
            self.push_change(bytes.clone(), decision, change.is_conflict());
            bytes.start = bytes.end;
        }
    }

    fn finish(mut self) -> (Vec<ChangeRecord>, String) {
        self.push_gap(self.existing.len());
        (self.records, self.text)
    }
}
