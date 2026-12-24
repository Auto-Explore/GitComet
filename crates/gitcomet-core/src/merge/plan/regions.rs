//! Alignment of large files, one changed region at a time.
//!
//! The KDiff3 alignment keeps every row of its inputs in memory several times
//! and searches for matching lines among all of them. Most lines of a large
//! file are the same in every input, so a fast line diff finds the changed
//! regions first, and the alignment only sees those.

use super::{
    AlignedRow, EqualEnds, LineMatching, ManualAlignment, MergeOptions, MergeSource, SourceLines,
};
use gix_imara_diff::{Algorithm, Diff, Hunk, InternedInput};
use std::ops::Range;

/// Inputs with fewer lines than this in total are aligned whole, exactly as
/// KDiff3 aligns them.
const MIN_TOTAL_LINES: usize = 10_000;

/// Unchanged lines a region keeps on each side of its changes.
///
/// A change between repeated lines, such as closing braces, can be matched at
/// more than one place. With some context, the alignment inside the region
/// picks the place it would pick in the whole file.
const CONTEXT_LINES: usize = 4;

/// Search steps all regions may take together before their edit scripts are
/// limited; see [`edit_limit`].
const MAX_SEARCH_STEPS: usize = 200_000_000;

/// The same stretch of every input. Outside the regions of a plan, all inputs
/// hold the same lines.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Region {
    a: Range<usize>,
    b: Range<usize>,
    c: Range<usize>,
}

impl Region {
    fn len(&self) -> usize {
        self.a.len() + self.b.len() + self.c.len()
    }
}

impl SourceLines<'_, '_> {
    fn whole(self) -> Region {
        Region {
            a: 0..self.a.len(),
            b: 0..self.b.len(),
            c: 0..self.c.len(),
        }
    }

    fn region(self, region: &Region) -> Self {
        Self {
            a: &self.a[region.a.clone()],
            b: &self.b[region.b.clone()],
            c: &self.c[region.c.clone()],
            three_way: self.three_way,
        }
    }
}

/// Whether inputs of this size are aligned one region at a time.
pub(super) fn is_large(lines: SourceLines<'_, '_>) -> bool {
    lines.whole().len() >= MIN_TOTAL_LINES
        // The line diff counts lines in 31 bits.
        && [lines.a, lines.b, lines.c]
            .iter()
            .all(|lines| lines.len() < i32::MAX as usize)
}

/// Align large inputs.
///
/// Manual alignments cut the inputs into sections, and nothing is matched
/// across a cut.
pub(super) fn align_rows(
    lines: SourceLines<'_, '_>,
    options: &MergeOptions,
    entries: &[ManualAlignment],
) -> Vec<AlignedRow> {
    let mut rows = Vec::with_capacity(lines.a.len().max(lines.b.len()).max(lines.c.len()));
    for section in sections(lines, entries) {
        align_section(lines.region(&section), &section, options, &mut rows);
    }
    rows
}

/// The pinned ranges and the text between them, in order.
///
/// An entry recorded against text that has since changed is left out.
fn sections(lines: SourceLines<'_, '_>, entries: &[ManualAlignment]) -> Vec<Region> {
    let whole = lines.whole();
    let mut sections = Vec::with_capacity(entries.len() * 2 + 1);
    let mut next = Region::default();
    for entry in entries {
        let pinned = Region {
            a: entry.source_range(MergeSource::A, lines.three_way),
            b: entry.source_range(MergeSource::B, lines.three_way),
            c: entry.source_range(MergeSource::C, lines.three_way),
        };
        let fits = |pinned: &Range<usize>, next: usize, end: usize| {
            pinned.start >= next && pinned.end <= end
        };
        if !fits(&pinned.a, next.a.end, whole.a.end)
            || !fits(&pinned.b, next.b.end, whole.b.end)
            || (lines.three_way && !fits(&pinned.c, next.c.end, whole.c.end))
        {
            continue;
        }
        sections.push(Region {
            a: next.a.end..pinned.a.start,
            b: next.b.end..pinned.b.start,
            c: next.c.end..pinned.c.start,
        });
        sections.push(pinned.clone());
        next = pinned;
    }
    sections.push(Region {
        a: next.a.end..whole.a.end,
        b: next.b.end..whole.b.end,
        c: next.c.end..whole.c.end,
    });
    sections.retain(|section| section.len() > 0);
    sections
}

fn align_section(
    lines: SourceLines<'_, '_>,
    section: &Region,
    options: &MergeOptions,
    rows: &mut Vec<AlignedRow>,
) {
    let regions = changed_regions(lines);
    let max_edits = edit_limit(&regions);
    // Which of the pairs A↔B, A↔C and B↔C differ in every region.
    let differences: Vec<[bool; 3]> = regions
        .iter()
        .map(|region| {
            let changed = lines.region(region);
            [
                changed.a != changed.b,
                changed.a != changed.c,
                changed.b != changed.c,
            ]
        })
        .collect();
    let first = [0, 1, 2].map(|pair| differences.iter().position(|differs| differs[pair]));
    let last = [0, 1, 2].map(|pair| differences.iter().rposition(|differs| differs[pair]));
    // One past the last line of every input that has a row.
    let mut done = Region::default();
    for (index, region) in regions.iter().enumerate() {
        push_unchanged_rows(lines, section, &done, region.a.start - done.a.end, rows);
        let matching = LineMatching {
            algorithm: options.diff_algorithm,
            max_edits,
            ends: [0, 1, 2].map(|pair| EqualEnds {
                start: first[pair].is_none_or(|first| index <= first),
                end: last[pair].is_none_or(|last| index >= last),
            }),
        };
        let changed = lines.region(region);
        let align_contributors = options.align_contributors && differences[index] == [true; 3];
        rows.extend(
            super::align_rows(changed, matching, &[], align_contributors)
                .into_iter()
                .map(|row| AlignedRow {
                    a: row.a.map(|line| section.a.start + region.a.start + line),
                    b: row.b.map(|line| section.b.start + region.b.start + line),
                    c: row.c.map(|line| section.c.start + region.c.start + line),
                    ..row
                }),
        );
        done = region.clone();
    }
    push_unchanged_rows(lines, section, &done, lines.a.len() - done.a.end, rows);
}

/// Rows for `count` lines that are the same in every input.
fn push_unchanged_rows(
    lines: SourceLines<'_, '_>,
    section: &Region,
    done: &Region,
    count: usize,
    rows: &mut Vec<AlignedRow>,
) {
    let three_way = lines.three_way;
    rows.extend((0..count).map(|offset| {
        let line = done.a.end + offset;
        let blank = lines.a[line].trim().is_empty();
        AlignedRow {
            a: Some(section.a.start + line),
            b: Some(section.b.start + done.b.end + offset),
            c: three_way.then_some(section.c.start + done.c.end + offset),
            equal_ab: true,
            equal_ac: three_way,
            equal_bc: three_way,
            whitespace_equal_ab: true,
            whitespace_equal_ac: three_way,
            whitespace_equal_bc: three_way,
            whitespace_a: blank,
            whitespace_b: blank,
            whitespace_c: blank || !three_way,
        }
    }));
}

/// Longest edit script to search for in one region.
///
/// The search takes the square of that length, so the more lines changed in
/// the whole file, the less each region may spend.
fn edit_limit(regions: &[Region]) -> usize {
    let changed: usize = regions.iter().map(Region::len).sum();
    (MAX_SEARCH_STEPS / changed.max(1)).clamp(200, LineMatching::MAX_EDITS)
}

/// The stretches where the inputs differ, with their context, in order.
fn changed_regions(lines: SourceLines<'_, '_>) -> Vec<Region> {
    let mut input = InternedInput::default();
    input.reserve(lines.a.len() as u32, lines.b.len() as u32);
    input.update_before(lines.a.iter().copied());
    input.update_after(lines.b.iter().copied());
    let b_hunks = line_hunks(&input);
    if !lines.three_way {
        return join_hunks(&b_hunks, None, lines.a.len());
    }
    input.update_after(lines.c.iter().copied());
    join_hunks(&b_hunks, Some(&line_hunks(&input)), lines.a.len())
}

/// The line ranges in which two texts differ, in order. The lines between two
/// of them are the same in both.
///
/// Fast enough for texts of millions of lines, however much of them differs.
pub fn differing_line_ranges<'a>(
    left: impl IntoIterator<Item = &'a str>,
    right: impl IntoIterator<Item = &'a str>,
) -> Vec<(Range<usize>, Range<usize>)> {
    let mut input = InternedInput::default();
    input.update_before(left.into_iter());
    input.update_after(right.into_iter());
    line_hunks(&input)
        .into_iter()
        .map(|hunk| {
            let lines = |range: Range<u32>| range.start as usize..range.end as usize;
            (lines(hunk.before), lines(hunk.after))
        })
        .collect()
}

/// The histogram algorithm would take time proportional to the lines times the
/// hunks, since it looks at all remaining lines again after each one.
fn line_hunks(input: &InternedInput<&str>) -> Vec<Hunk> {
    let mut diff = Diff::compute(Algorithm::Myers, input);
    diff.postprocess_no_heuristic(input);
    diff.hunks().collect()
}

/// Group the hunks A has against B and C into regions.
///
/// Hunks whose context would touch share a region, whichever input they come
/// from. Between two regions all inputs are equal, so a line of A is found in
/// B and C by the distance the hunks before it have moved it.
fn join_hunks(b_hunks: &[Hunk], c_hunks: Option<&[Hunk]>, a_len: usize) -> Vec<Region> {
    let three_way = c_hunks.is_some();
    let mut sides = [b_hunks, c_hunks.unwrap_or_default()].map(|hunks| hunks.iter().peekable());
    let mut moved = [0isize; 2];
    let mut regions = Vec::new();
    while let Some(first) = sides
        .iter_mut()
        .filter_map(|hunks| hunks.peek().map(|hunk| hunk.before.start as usize))
        .min()
    {
        let start = first.saturating_sub(CONTEXT_LINES);
        let other_start = moved.map(|moved| start.saturating_add_signed(moved));
        let mut end = first;
        let mut grew = true;
        while grew {
            grew = false;
            for (hunks, moved) in sides.iter_mut().zip(&mut moved) {
                while let Some(hunk) =
                    hunks.next_if(|hunk| hunk.before.start as usize <= end + 2 * CONTEXT_LINES)
                {
                    end = end.max(hunk.before.end as usize);
                    *moved = hunk.after.end as isize - hunk.before.end as isize;
                    grew = true;
                }
            }
        }
        let end = (end + CONTEXT_LINES).min(a_len);
        let [b_end, c_end] = moved.map(|moved| end.saturating_add_signed(moved));
        let [b_start, c_start] = other_start;
        regions.push(Region {
            a: start..end,
            b: b_start..b_end,
            c: if three_way { c_start..c_end } else { 0..0 },
        });
    }
    regions
}

#[cfg(test)]
mod tests;
