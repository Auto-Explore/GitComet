use super::{ThreeWayAlignedMap, ThreeWayVisibleProjection, ThreeWayVisibleSpan};
use crate::{
    ConflictNavTarget, ConflictSegment, TwoWaySplitProjection, conflict_nav_target_is_conflict,
};
use gitcomet_core::merge::AlignedRunKind;
use std::ops::Range;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MergeMarkerKind {
    Local,
    Remote,
    Both,
    Resolved,
    Unresolved,
}

impl MergeMarkerKind {
    pub fn combine(self, other: Self) -> Self {
        use MergeMarkerKind::*;
        match (self, other) {
            (Unresolved, _) | (_, Unresolved) => Unresolved,
            (Resolved, _) | (_, Resolved) => Resolved,
            (Local, Local) => Local,
            (Remote, Remote) => Remote,
            _ => Both,
        }
    }

    fn from_run(kind: AlignedRunKind) -> Option<Self> {
        match kind {
            AlignedRunKind::Unchanged => None,
            AlignedRunKind::OursChanged => Some(Self::Local),
            AlignedRunKind::TheirsChanged => Some(Self::Remote),
            AlignedRunKind::BothSame | AlignedRunKind::Conflict => Some(Self::Both),
        }
    }

    fn conflict(unresolved: bool) -> Self {
        if unresolved {
            Self::Unresolved
        } else {
            Self::Resolved
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MergeMarkerTarget {
    Navigation(usize),
    Display(usize),
    Change,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MergeMarker {
    pub visible: Range<usize>,
    pub kind: MergeMarkerKind,
    pub target: MergeMarkerTarget,
}

fn displayed_markers<'a>(
    segments: &'a [ConflictSegment],
    targets: &'a [ConflictNavTarget],
) -> impl Iterator<Item = (MergeMarkerKind, MergeMarkerTarget)> + 'a {
    let mut nav = targets
        .iter()
        .enumerate()
        .filter_map(|(i, target)| Some((target.display_conflict_index?, i)))
        .peekable();
    segments
        .iter()
        .filter_map(|segment| match segment {
            ConflictSegment::Block(block) => Some(MergeMarkerKind::conflict(!block.resolved)),
            ConflictSegment::Text(_) => None,
        })
        .enumerate()
        .map(move |(display, kind)| {
            let target = nav
                .next_if(|(ix, _)| *ix == display)
                .map_or(MergeMarkerTarget::Display(display), |(_, i)| {
                    MergeMarkerTarget::Navigation(i)
                });
            (kind, target)
        })
}

pub fn visit_split_markers(
    projection: &TwoWaySplitProjection,
    segments: &[ConflictSegment],
    targets: &[ConflictNavTarget],
    mut emit: impl FnMut(MergeMarker),
) {
    let mut displayed = displayed_markers(segments, targets).enumerate().peekable();
    projection.for_each_chunk_in_visible_range(
        0..projection.visible_len(),
        |start, rows, conflict| {
            let Some(ix) = conflict else { return };
            while displayed.peek().is_some_and(|(display, _)| *display < ix) {
                displayed.next();
            }
            if let Some(&(_, (kind, target))) =
                displayed.peek().filter(|(display, _)| *display == ix)
            {
                emit(MergeMarker {
                    visible: start..start + rows.len(),
                    kind,
                    target,
                });
            }
        },
    );
}

pub fn visit_aligned_markers(
    aligned: &ThreeWayAlignedMap,
    projection: &ThreeWayVisibleProjection,
    display_ranges: &[Range<usize>],
    segments: &[ConflictSegment],
    targets: &[ConflictNavTarget],
    mut emit: impl FnMut(MergeMarker),
) {
    let mut spans = projection.spans();
    let mut visible = |row: usize| {
        while let Some((span, rest)) = spans.split_first() {
            let source = match *span {
                ThreeWayVisibleSpan::Lines {
                    source_line_start,
                    len,
                    ..
                }
                | ThreeWayVisibleSpan::CollapsedContext {
                    source_line_start,
                    len,
                    ..
                } => source_line_start..source_line_start + len,
                ThreeWayVisibleSpan::CollapsedResolvedBlock { conflict_ix, .. } => {
                    display_ranges.get(conflict_ix)?.clone()
                }
            };
            if row < source.start {
                return None;
            }
            if row < source.end {
                return Some(match *span {
                    ThreeWayVisibleSpan::Lines { visible_start, .. } => {
                        visible_start + (row - source.start)
                    }
                    _ => span.visible_start(),
                });
            }
            spans = rest;
        }
        None
    };

    visit_aligned_changes(
        aligned,
        display_ranges,
        segments,
        targets,
        |rows, kind, target| {
            if let Some(start) = visible(rows.start) {
                let end = visible(rows.end - 1).map_or(projection.len(), |last| last + 1);
                emit(MergeMarker {
                    visible: start..end,
                    kind,
                    target,
                });
            }
        },
    );
}

fn visit_aligned_changes(
    aligned: &ThreeWayAlignedMap,
    display_ranges: &[Range<usize>],
    segments: &[ConflictSegment],
    targets: &[ConflictNavTarget],
    mut emit: impl FnMut(Range<usize>, MergeMarkerKind, MergeMarkerTarget),
) {
    let mut runs = aligned.runs.as_slice();
    let mut cursor = 0;
    let mut visit = |rows: &Range<usize>, mut kind: Option<MergeMarkerKind>, target| {
        let start = rows.start.max(cursor);
        let end = rows.end.max(start);
        while let Some((run, rest)) = runs.split_first() {
            if run.aligned_start >= end {
                break;
            }
            let run_end = run.aligned_start + run.rows;
            if let Some(side) = MergeMarkerKind::from_run(run.kind) {
                let left = run.aligned_start.max(cursor);
                if left < run_end.min(start) {
                    emit(left..run_end.min(start), side, MergeMarkerTarget::Change);
                }
                if left.max(start) < run_end.min(end) {
                    kind = Some(kind.map_or(side, |old| old.combine(side)));
                }
            }
            if run_end > end {
                break;
            }
            runs = rest;
        }
        if let Some(kind) = kind {
            if start < end {
                emit(start..end, kind, target);
            } else if rows.is_empty() && start == rows.start {
                emit(start..start.saturating_add(1), kind, target);
            }
        }
        cursor = end;
    };
    visit_ordered_targets(display_ranges, segments, targets, &mut visit);
    let end = aligned.aligned_len();
    visit(&(end..end), None, MergeMarkerTarget::Change);
}

fn visit_ordered_targets(
    display_ranges: &[Range<usize>],
    segments: &[ConflictSegment],
    targets: &[ConflictNavTarget],
    mut visit: impl FnMut(&Range<usize>, Option<MergeMarkerKind>, MergeMarkerTarget),
) {
    let mut displayed = display_ranges
        .iter()
        .zip(displayed_markers(segments, targets))
        .peekable();
    for (index, target) in targets.iter().enumerate() {
        if target
            .display_conflict_index
            .is_some_and(|ix| ix < display_ranges.len())
        {
            continue;
        }
        let Some(range) = &target.aligned_rows else {
            continue;
        };
        while let Some((rows, (kind, target))) =
            displayed.next_if(|(rows, _)| rows.start <= range.start)
        {
            visit(rows, Some(kind), target);
        }
        let kind = conflict_nav_target_is_conflict(target)
            .then(|| MergeMarkerKind::conflict(target.unresolved));
        visit(range, kind, MergeMarkerTarget::Navigation(index));
    }
    for (rows, (kind, target)) in displayed {
        visit(rows, Some(kind), target);
    }
}

#[cfg(test)]
mod tests;
