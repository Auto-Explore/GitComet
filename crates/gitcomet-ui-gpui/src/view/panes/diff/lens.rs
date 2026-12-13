//! The row the Diff Lens shows and its old and new line (#872).

use std::sync::Arc;

use crate::view::rows::{self, DiffLensLine, DiffLensLines, DiffLensSource};
use crate::view::{DiffRenderer, DiffTextRegion, DiffViewMode, PatchSplitRow};
use gitcomet_core::file_diff::{FileDiffLineText, FileDiffRowKind};

impl DiffRenderer {
    pub(in crate::view) fn diff_lens_visible(&self) -> bool {
        self.diff_lens.enabled && self.diff_view == DiffViewMode::Split
    }

    /// The row the lens follows: the selection anchor, or before anything set
    /// one, the change block the diff opened on (hosted panes set no anchor).
    fn diff_lens_anchor(&self) -> Option<usize> {
        self.diff_selection_anchor.or_else(|| {
            self.diff_focused_change_block
                .as_ref()
                .filter(|focus| focus.layout == self.diff_visible_layout_key())
                .map(|focus| focus.anchor)
        })
    }

    /// The active row's lines, or `None` when it is unchanged or there is none.
    pub(in crate::view) fn diff_lens(&mut self) -> Option<DiffLensLines> {
        let row_ix = self.diff_mapped_ix_for_visible_ix(self.diff_lens_anchor()?)?;
        if self.is_collapsed_diff_projection_active() || self.is_file_diff_view_active() {
            self.file_diff_lens(row_ix)
        } else {
            self.patch_diff_lens(row_ix)
        }
    }

    /// Every side the row shows text on. A removal or an addition can still
    /// show its other side, unmarked: under Ignore layout changes a side that
    /// only moved by layout (#883), under Difftastic a side with no changed
    /// tokens.
    fn file_diff_lens(&mut self, row_ix: usize) -> Option<DiffLensLines> {
        let row = self.file_diff_split_render_data(row_ix)?;
        let kind = self.file_diff_split_visual_kind(row_ix);
        let side = |this: &mut Self, region: DiffTextRegion, unmarked: bool| {
            let (text, line) = match region {
                DiffTextRegion::SplitLeft => (row.old.clone()?, row.old_line),
                DiffTextRegion::SplitRight => (row.new.clone()?, row.new_line),
                DiffTextRegion::Inline => return None,
            };
            Some(DiffLensLine {
                line,
                text,
                marks: this.file_diff_split_marks(row_ix, region),
                source: DiffLensSource::FileSplit { row_ix, region },
                unmarked,
            })
        };
        let (old_unmarked, new_unmarked) = match kind {
            FileDiffRowKind::Context => return None,
            FileDiffRowKind::Remove => (false, true),
            FileDiffRowKind::Add => (true, false),
            FileDiffRowKind::Modify => (false, false),
        };
        let old = side(self, DiffTextRegion::SplitLeft, old_unmarked);
        let new = side(self, DiffTextRegion::SplitRight, new_unmarked);
        DiffLensLines::from_sides(old, new)
    }

    fn patch_diff_lens(&mut self, row_ix: usize) -> Option<DiffLensLines> {
        let split_row = self.patch_diff_split_row(row_ix)?;
        let kind = self.patch_split_visual_row_kind(&split_row);
        let PatchSplitRow::Aligned {
            row,
            old_src_ix,
            new_src_ix,
        } = split_row
        else {
            return None;
        };
        let side = |this: &mut Self,
                    text: Option<FileDiffLineText>,
                    line: Option<u32>,
                    src_ix: Option<usize>| {
            let (text, src_ix) = (text?, src_ix?);
            this.ensure_patch_diff_word_highlight_for_src_ix(src_ix);
            let changed = this
                .diff_word_highlights
                .get(src_ix)
                .and_then(Option::as_ref)
                .map(|ranges| Arc::from(ranges.as_slice()))
                .unwrap_or_else(|| Arc::from([]));
            Some(DiffLensLine {
                line,
                text,
                marks: rows::RowMarks::changed(changed),
                source: DiffLensSource::Patch { src_ix },
                unmarked: false,
            })
        };
        let lines = match kind {
            FileDiffRowKind::Context => return None,
            FileDiffRowKind::Remove => {
                DiffLensLines::Old(side(self, row.old, row.old_line, old_src_ix)?)
            }
            FileDiffRowKind::Add => {
                DiffLensLines::New(side(self, row.new, row.new_line, new_src_ix)?)
            }
            FileDiffRowKind::Modify => DiffLensLines::Both {
                old: side(self, row.old, row.old_line, old_src_ix)?,
                new: side(self, row.new, row.new_line, new_src_ix)?,
            },
        };
        Some(lines)
    }
}
