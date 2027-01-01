//! Change navigation shared by every diff surface: one stop per change block,
//! landing on the block's first row.

use std::ops::Range;

/// `current` is the focused row; with nothing focused there is no previous stop.
pub(crate) fn diff_nav_prev_target(entries: &[usize], current: Option<usize>) -> Option<usize> {
    let current = current?;
    entries
        .partition_point(|&ix| ix < current)
        .checked_sub(1)
        .map(|pos| entries[pos])
}

/// With nothing focused the first stop is reachable, even one at row 0.
pub(crate) fn diff_nav_next_target(entries: &[usize], current: Option<usize>) -> Option<usize> {
    match current {
        Some(current) => entries
            .get(entries.partition_point(|&ix| ix <= current))
            .copied(),
        None => entries.first().copied(),
    }
}

/// First row of each contiguous run of changed rows.
pub(crate) fn change_block_entries(len: usize, is_change: impl FnMut(usize) -> bool) -> Vec<usize> {
    change_block_ranges(len, is_change)
        .into_iter()
        .map(|block| block.start)
        .collect()
}

/// Each contiguous run of changed rows.
pub(crate) fn change_block_ranges(
    len: usize,
    is_change: impl FnMut(usize) -> bool,
) -> Vec<Range<usize>> {
    change_block_ranges_with_transparent_rows(len, is_change, |_| false)
}

/// Like [`change_block_ranges`], but a transparent row keeps an open block
/// open, e.g. a `\ No newline` marker between the `-` and `+` sides of one
/// edit; one trailing a block belongs to it. `is_transparent` is only asked
/// inside a block, for unchanged rows.
pub(crate) fn change_block_ranges_with_transparent_rows(
    len: usize,
    mut is_change: impl FnMut(usize) -> bool,
    mut is_transparent: impl FnMut(usize) -> bool,
) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut open: Option<Range<usize>> = None;
    for ix in 0..len {
        if is_change(ix) {
            open.get_or_insert(ix..ix).end = ix + 1;
        } else if let Some(block) = open.as_mut() {
            if is_transparent(ix) {
                block.end = ix + 1;
            } else {
                out.extend(open.take());
            }
        }
    }
    out.extend(open);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_neighbours_match_a_scan_even_with_duplicate_display_rows() {
        for mask in 0..(1 << 12) {
            let stops = change_block_entries(12, |ix| mask & (1 << ix) != 0);
            let projected: Vec<_> = stops.iter().map(|row| row / 4).collect();
            for entries in [&stops, &projected] {
                for cursor in (0..=12).map(Some).chain([None]) {
                    let before = cursor
                        .and_then(|anchor| entries.iter().rev().copied().find(|&row| row < anchor));
                    let after = entries
                        .iter()
                        .copied()
                        .find(|&row| cursor.is_none_or(|anchor| row > anchor));
                    assert_eq!(diff_nav_prev_target(entries, cursor), before);
                    assert_eq!(diff_nav_next_target(entries, cursor), after);
                }
            }
        }
    }

    #[test]
    fn diff_nav_prev_next_targets_do_not_wrap() {
        let entries = vec![10, 20, 30];

        assert_eq!(diff_nav_prev_target(&entries, Some(10)), None);
        assert_eq!(diff_nav_next_target(&entries, Some(30)), None);

        assert_eq!(diff_nav_prev_target(&entries, Some(25)), Some(20));
        assert_eq!(diff_nav_next_target(&entries, Some(25)), Some(30));

        assert_eq!(diff_nav_next_target(&entries, Some(0)), Some(10));
        assert_eq!(diff_nav_prev_target(&entries, Some(100)), Some(30));
    }

    #[test]
    fn diff_nav_targets_without_focus_reach_the_first_stop_only_forwards() {
        let entries = vec![0, 20];

        assert_eq!(diff_nav_next_target(&entries, None), Some(0));
        assert_eq!(diff_nav_prev_target(&entries, None), None);
        assert_eq!(diff_nav_next_target(&[], None), None);
    }

    #[test]
    fn change_block_entries_mark_the_first_row_of_each_run() {
        let changed = [true, true, false, false, true, false, true, true];
        assert_eq!(
            change_block_entries(changed.len(), |ix| changed[ix]),
            vec![0, 4, 6]
        );
        assert!(change_block_entries(3, |_| false).is_empty());
    }

    #[test]
    fn change_block_ranges_span_each_run() {
        let changed = [false, true, true, false, true];
        assert_eq!(
            change_block_ranges(changed.len(), |ix| changed[ix]),
            vec![1..3, 4..5]
        );
    }

    #[test]
    fn transparent_rows_neither_start_nor_split_a_block() {
        // `-`, marker, `+`, marker, context, marker, `+`
        let changed = [true, false, true, false, false, false, true];
        let transparent = [false, true, false, true, false, true, false];
        let mut asked = Vec::new();
        let blocks = change_block_ranges_with_transparent_rows(
            changed.len(),
            |ix| changed[ix],
            |ix| {
                asked.push(ix);
                transparent[ix]
            },
        );

        // The trailing marker (row 3) belongs to the first block.
        assert_eq!(blocks, vec![0..4, 6..7]);
        // Row 5 is a marker outside any block, so it is never looked up.
        assert_eq!(asked, vec![1, 3, 4]);
    }
}
