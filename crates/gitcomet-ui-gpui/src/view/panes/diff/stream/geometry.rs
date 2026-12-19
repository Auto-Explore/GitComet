//! Row counts for a stream file that has not loaded, so the stream's length
//! and its scrollbar hold still while files load.

use super::{DiffPreferences, DiffStreamView, DiffViewMode, MeasuredBody, StreamSection};
use crate::bundled_fonts::FontGeneration;
use crate::ui_scale::UiScale;
use crate::view::DiffContentMode;
use gitcomet_core::domain::LineStats;
use gpui::{App, Pixels, px};
use std::path::PathBuf;

#[derive(PartialEq)]
pub(super) struct MeasurementSettings {
    diff: DiffPreferences,
    width: Pixels,
    split_ratio: f32,
    scale: UiScale,
    fonts: FontGeneration,
}

impl DiffStreamView {
    pub(super) fn follow_layout(&mut self, diff: &DiffPreferences, scale: UiScale) {
        let current = MeasurementSettings {
            diff: diff.clone(),
            width: self.scroll.handle().bounds().size.width,
            split_ratio: self.split_ratio,
            scale,
            fonts: FontGeneration::current(),
        };
        let Some(old) = &self.measured_under else {
            self.measured_under = Some(current);
            return;
        };
        if *old == current {
            return;
        }
        let previous = &old.diff;
        if previous.content_mode != diff.content_mode {
            self.dimensions = None;
        }
        let text_changed = previous.engine != diff.engine
            || previous.whitespace_mode != diff.whitespace_mode
            || previous.case_mode != diff.case_mode;
        let reflow = current.width != old.width
            || current.scale != old.scale
            || current.fonts != old.fonts
            || previous.show_line_numbers != diff.show_line_numbers
            || previous.reveal_whitespace_chars != diff.reveal_whitespace_chars
            || previous.tab_size != diff.tab_size;
        for section in &mut self.sections {
            let layout = section.display.layout;
            let comparison_changed = text_changed
                || (layout.is_none() && previous.view_mode != diff.view_mode)
                || (section.display.content.is_none()
                    && previous.content_mode != diff.content_mode);
            let split_resized = layout.unwrap_or(diff.view_mode) == DiffViewMode::Split
                && current.split_ratio != old.split_ratio;
            let flows =
                diff.word_wrap || matches!(section.measured, Some(MeasuredBody::Document(_)));
            if previous.word_wrap != diff.word_wrap
                || (comparison_changed && !section.one_sided())
                || (flows && (reflow || split_resized))
            {
                section.forget_measurement();
                self.dimensions = None;
            }
        }
        self.measured_under = Some(current);
    }
}

pub(super) struct Anchor {
    pub(super) key: PathBuf,
    offset: Pixels,
    line: Option<LineAnchor>,
}

struct LineAnchor {
    source: usize,
    segment: usize,
    within: Pixels,
}

impl Anchor {
    pub(super) fn heading(key: PathBuf) -> Self {
        Self {
            key,
            offset: px(0.0),
            line: None,
        }
    }

    pub(super) fn at(
        previous: Option<Self>,
        section: &StreamSection,
        offset: Pixels,
        pitch: Pixels,
        cx: &App,
    ) -> Self {
        let line = (|| {
            let Some(MeasuredBody::Rows(rows)) = section.measured else {
                return None;
            };
            if offset <= px(0.0) || pitch <= px(0.0) {
                return None;
            }
            let pane = section.renderer()?.read(cx);
            let visual = (offset / pitch).floor() as usize;
            if visual >= rows || pane.is_markdown_preview_active() {
                return None;
            }
            let source = pane.diff_source_visible_ix_for_visible_ix(visual)?;
            let first = pane.diff_visual_ix_for_source_visible_ix(source);
            Some(LineAnchor {
                source,
                segment: visual.saturating_sub(first),
                within: offset - pitch * visual as f32,
            })
        })();
        let mut key = previous.map(|anchor| anchor.key).unwrap_or_default();
        if key != section.entry.key {
            key.clone_from(&section.entry.key);
        }
        Self { key, offset, line }
    }

    pub(super) fn offset(&self, section: &StreamSection, pitch: Pixels, cx: &App) -> Pixels {
        let (Some(line), Some(renderer), Some(MeasuredBody::Rows(rows))) =
            (&self.line, section.renderer(), section.measured)
        else {
            return self.offset;
        };
        let pane = renderer.read(cx);
        let source_len = if pane.diff_wrap_projection_active() {
            pane.diff_wrap_visible_rows
                .last()
                .map_or(0, |row| row.source_visible_ix + 1)
        } else {
            rows
        };
        if line.source >= source_len || pane.is_markdown_preview_active() {
            return self.offset;
        }
        let first = pane.diff_visual_ix_for_source_visible_ix(line.source);
        let visual = if line.segment > 0 && pane.diff_wrap_projection_active() {
            let next = if line.source + 1 == source_len {
                rows
            } else {
                pane.diff_visual_ix_for_source_visible_ix(line.source + 1)
            };
            (first + line.segment).min(next.saturating_sub(1))
        } else {
            first
        };
        pitch * visual as f32 + line.within.min(pitch)
    }
}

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
const DEFAULT_UNCHANGED_ROWS: usize = 120;

pub(super) fn estimated_rows(
    stats: Option<&LineStats>,
    mode: DiffContentMode,
    split: bool,
    one_sided: bool,
) -> usize {
    if one_sided && let Some(stats) = stats {
        let rows = stats.additions.max(stats.deletions).unwrap_or_default();
        return if rows == 0 {
            UNKNOWN_FILE_ROWS
        } else {
            rows as usize
        };
    }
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
        DiffContentMode::Full => changed + DEFAULT_UNCHANGED_ROWS,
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
            estimated_rows(Some(&stats(3, 3)), DiffContentMode::Collapsed, false, false),
            6 + 7 + 1
        );
        // 20 changed lines make three hunks.
        assert_eq!(
            estimated_rows(
                Some(&stats(12, 8)),
                DiffContentMode::Collapsed,
                false,
                false
            ),
            20 + 3 * 7 + 1
        );
    }

    #[test]
    fn split_pairs_removed_and_added_lines() {
        assert_eq!(
            estimated_rows(Some(&stats(12, 8)), DiffContentMode::Collapsed, true, false),
            12 + 3 * 7 + 1
        );
    }

    #[test]
    fn a_full_file_includes_an_allowance_for_unchanged_rows() {
        assert_eq!(
            estimated_rows(Some(&stats(3, 3)), DiffContentMode::Full, false, false),
            6 + DEFAULT_UNCHANGED_ROWS
        );
    }

    #[test]
    fn one_sided_changes_have_no_context_to_add() {
        for mode in [DiffContentMode::Full, DiffContentMode::Collapsed] {
            assert_eq!(
                estimated_rows(Some(&stats(1500, 0)), mode, true, true),
                1500
            );
            assert_eq!(estimated_rows(Some(&stats(0, 700)), mode, false, true), 700);
        }
    }

    #[test]
    fn unknown_counts_get_a_short_fixed_height() {
        assert_eq!(
            estimated_rows(None, DiffContentMode::Collapsed, false, false),
            UNKNOWN_FILE_ROWS
        );
        let unknown = LineStats {
            additions: None,
            deletions: None,
            edit: None,
        };
        assert_eq!(
            estimated_rows(Some(&unknown), DiffContentMode::Full, true, true),
            UNKNOWN_FILE_ROWS
        );
    }
}
