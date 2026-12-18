//! Align two complete source documents using Git's single-file patch.

use super::plan::{push_paired_replacement_runs_by_position_to_plan, push_plan_run_with_counts};
use super::{FileDiffEofNewline, FileDiffPlan, FileDiffPlanRun};
use crate::diff::two_way_hunk_ranges;
use crate::domain::{Diff, DiffLineKind};
use std::ops::Range;

impl FileDiffPlan {
    fn push_context(&mut self, old_start: usize, new_start: usize, len: usize) {
        push_plan_run_with_counts(
            &mut self.runs,
            &mut self.row_count,
            &mut self.inline_row_count,
            FileDiffPlanRun::Context {
                old_start,
                new_start,
                len,
            },
        );
    }

    fn push_replacement(&mut self, old: Range<usize>, new: Range<usize>) {
        push_paired_replacement_runs_by_position_to_plan(
            old.start,
            old.len(),
            new.start,
            new.len(),
            &mut self.runs,
            &mut self.row_count,
            &mut self.inline_row_count,
        );
    }
}

/// A missing or inconsistent hunk cannot establish unchanged context.
/// Return `None` so the source adapter can compare the actual documents.
pub fn build_file_diff_plan_from_patch(
    diff: &Diff,
    old_line_count: usize,
    new_line_count: usize,
) -> Option<FileDiffPlan> {
    use DiffLineKind::{Add, Context, Header, Hunk, Remove};

    let mut plan = FileDiffPlan {
        runs: Vec::new(),
        row_count: 0,
        inline_row_count: 0,
        eof_newline: None,
    };
    let (mut old_ix, mut new_ix) = (0, 0);
    let (mut old_missing, mut new_missing) = (old_line_count == 0, new_line_count == 0);
    let mut lines = diff.lines.iter().peekable();
    let mut saw_file = false;

    while let Some(line) = lines.next() {
        if line.kind != Hunk {
            // Allow Git's file header, but never join separate file sections.
            if !plan.runs.is_empty() || line.kind != Header {
                return None;
            }
            if line.text.raw_bytes().starts_with(b"diff ") {
                if saw_file {
                    return None;
                }
                saw_file = true;
            }
            continue;
        }
        let [old, new] = two_way_hunk_ranges(line.text.raw_bytes())?;
        let gap = old.start.checked_sub(old_ix)?;
        if new.start.checked_sub(new_ix)? != gap
            || old.end > old_line_count
            || new.end > new_line_count
        {
            return None;
        }
        plan.push_context(old_ix, new_ix, gap);
        (old_ix, new_ix) = (old.start, new.start);
        let mut block = (old_ix, new_ix);
        let mut changed = false;
        let mut previous = None;

        while let Some(line) = lines.next_if(|line| !matches!(line.kind, Header | Hunk)) {
            // Git localizes the text after the backslash. The preceding
            // line identifies the side, and the marker consumes no line.
            if line.text.raw_bytes().starts_with(b"\\ ") {
                match previous.take()? {
                    Remove if old_ix == old_line_count => old_missing = true,
                    Add if new_ix == new_line_count => new_missing = true,
                    Context if old_ix == old_line_count && new_ix == new_line_count => {
                        old_missing = true;
                        new_missing = true;
                    }
                    _ => return None,
                }
                continue;
            }
            previous = Some(line.kind);
            match line.kind {
                Context if old_ix < old.end && new_ix < new.end => {
                    plan.push_replacement(block.0..old_ix, block.1..new_ix);
                    plan.push_context(old_ix, new_ix, 1);
                    old_ix += 1;
                    new_ix += 1;
                    block = (old_ix, new_ix);
                }
                Remove if old_ix < old.end => {
                    changed = true;
                    old_ix += 1;
                }
                Add if new_ix < new.end => {
                    changed = true;
                    new_ix += 1;
                }
                _ => return None,
            }
        }

        if !changed || old_ix != old.end || new_ix != new.end {
            return None;
        }
        plan.push_replacement(block.0..old_ix, block.1..new_ix);
    }

    let tail = old_line_count.checked_sub(old_ix)?;
    if new_line_count.checked_sub(new_ix)? != tail || plan.runs.is_empty() {
        return None;
    }
    plan.push_context(old_ix, new_ix, tail);
    plan.eof_newline = match (old_missing, new_missing) {
        (true, false) => Some(FileDiffEofNewline::MissingInOld),
        (false, true) => Some(FileDiffEofNewline::MissingInNew),
        _ => None,
    };
    Some(plan)
}

#[cfg(test)]
mod tests;
