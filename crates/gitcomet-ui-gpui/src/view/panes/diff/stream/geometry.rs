//! Row counts for a stream file that has not loaded, so the stream's length
//! and its scrollbar hold still while files load.

use crate::view::DiffContentMode;
use gitcomet_core::domain::LineStats;

/// Context lines a collapsed hunk keeps on each side of its changes.
const CONTEXT_LINES: usize = 3;
/// Changed lines a hunk holds. Over this repository's last 400 commits of
/// Rust the zero-context median was 2 and the 75th percentile 8; hunks merge
/// once context joins them, so the upper figure fits better.
const CHANGED_LINES_PER_HUNK: usize = 8;
/// Rows for a file whose line counts are unknown (a binary, or stats still
/// loading): room for a short diff or a notice. A guess, not a measurement;
/// the file's real rows replace it once it loads.
const UNKNOWN_FILE_ROWS: usize = 12;
/// Unchanged rows a Full diff shows, until loaded files give an average.
/// A guess for the first frames only.
pub(super) const DEFAULT_UNCHANGED_ROWS: usize = 120;

/// The rows a file with `stats` is expected to draw: its changes, plus each
/// collapsed hunk's heading and context, or a Full diff's `unchanged_rows`.
pub(super) fn estimated_rows(
    stats: Option<&LineStats>,
    mode: DiffContentMode,
    split: bool,
    unchanged_rows: usize,
) -> usize {
    let Some((added, removed)) =
        stats.and_then(|stats| Some((stats.additions? as usize, stats.deletions? as usize)))
    else {
        return UNKNOWN_FILE_ROWS;
    };
    // Split pairs a removed line with an added one on the same row.
    let changed = if split {
        added.max(removed)
    } else {
        added + removed
    };
    match mode {
        DiffContentMode::Collapsed => {
            let hunks = (added + removed).div_ceil(CHANGED_LINES_PER_HUNK).max(1);
            // A heading and two runs of context per hunk, and the expander
            // under the last one.
            changed + hunks * (1 + 2 * CONTEXT_LINES) + 1
        }
        DiffContentMode::Full => changed + unchanged_rows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(additions: u32, deletions: u32) -> LineStats {
        LineStats {
            additions: Some(additions),
            deletions: Some(deletions),
            edit: None,
        }
    }

    #[test]
    fn a_collapsed_file_is_its_changes_and_each_hunks_heading_and_context() {
        // 6 changed lines: one hunk of 7 extra rows, and the expander.
        assert_eq!(
            estimated_rows(Some(&stats(3, 3)), DiffContentMode::Collapsed, false, 0),
            6 + 7 + 1
        );
        // 20 changed lines make three hunks.
        assert_eq!(
            estimated_rows(Some(&stats(12, 8)), DiffContentMode::Collapsed, false, 0),
            20 + 3 * 7 + 1
        );
    }

    #[test]
    fn split_pairs_removed_and_added_lines() {
        assert_eq!(
            estimated_rows(Some(&stats(12, 8)), DiffContentMode::Collapsed, true, 0),
            12 + 3 * 7 + 1
        );
    }

    #[test]
    fn a_full_file_adds_the_unchanged_rows_seen_so_far() {
        assert_eq!(
            estimated_rows(Some(&stats(3, 3)), DiffContentMode::Full, false, 200),
            206
        );
    }

    #[test]
    fn unknown_counts_get_a_short_fixed_height() {
        assert_eq!(
            estimated_rows(None, DiffContentMode::Collapsed, false, 0),
            UNKNOWN_FILE_ROWS
        );
        let unknown = LineStats {
            additions: None,
            deletions: None,
            edit: None,
        };
        assert_eq!(
            estimated_rows(Some(&unknown), DiffContentMode::Full, true, 50),
            UNKNOWN_FILE_ROWS
        );
    }
}
