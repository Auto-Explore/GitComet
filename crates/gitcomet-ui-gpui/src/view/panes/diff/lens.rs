//! The row the Diff Lens shows and its old and new line (#872).

use super::*;
use gitcomet_core::file_diff::{FileDiffLineText, FileDiffRowKind};

/// Where a lens line's styled text lives, so the strip colours it as its row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum DiffLensSource {
    FileSplit {
        row_ix: usize,
        region: DiffTextRegion,
    },
    Patch {
        src_ix: usize,
    },
}

/// The row the lens's horizontal scroll was last placed for.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::view) enum DiffLensScrollPlacement {
    #[default]
    Unplaced,
    /// The strip had no width to place against yet; it waits one frame.
    AwaitingWidth(Option<DiffLensSource>),
    Placed(Option<DiffLensSource>),
}

/// One side of the active row.
#[derive(Clone, Debug)]
pub(in crate::view) struct DiffLensLine {
    /// One-based, as the row's gutter shows it.
    pub(in crate::view) line: Option<u32>,
    pub(in crate::view) text: FileDiffLineText,
    /// Exactly the spans the row marks.
    pub(in crate::view) changed: Arc<[Range<usize>]>,
    /// Exactly the text the row marks as moved by a line break (#883).
    pub(in crate::view) moved: Arc<[Range<usize>]>,
    pub(in crate::view) source: DiffLensSource,
}

/// The active row's sides; a pure insertion or deletion has one.
#[derive(Clone, Debug)]
pub(in crate::view) enum DiffLensLines {
    Old(DiffLensLine),
    New(DiffLensLine),
    Both {
        old: DiffLensLine,
        new: DiffLensLine,
    },
}

impl DiffRenderer {
    pub(in crate::view) fn diff_lens_visible(&self) -> bool {
        self.diff_lens && self.diff_view == DiffViewMode::Split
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

    fn file_diff_lens(&mut self, row_ix: usize) -> Option<DiffLensLines> {
        let row = self.file_diff_split_render_data(row_ix)?;
        let kind = self.file_diff_split_visual_kind(row_ix);
        let side = |this: &mut Self, region: DiffTextRegion| {
            let (text, line) = match region {
                DiffTextRegion::SplitLeft => (row.old.clone()?, row.old_line),
                DiffTextRegion::SplitRight => (row.new.clone()?, row.new_line),
                DiffTextRegion::Inline => return None,
            };
            Some(DiffLensLine {
                line,
                text,
                changed: this.file_diff_split_word_ranges(row_ix, region),
                moved: this.file_diff_split_moved_ranges(row_ix, region),
                source: DiffLensSource::FileSplit { row_ix, region },
            })
        };
        let lines = match kind {
            FileDiffRowKind::Context => return None,
            FileDiffRowKind::Remove => DiffLensLines::Old(side(self, DiffTextRegion::SplitLeft)?),
            FileDiffRowKind::Add => DiffLensLines::New(side(self, DiffTextRegion::SplitRight)?),
            FileDiffRowKind::Modify => DiffLensLines::Both {
                old: side(self, DiffTextRegion::SplitLeft)?,
                new: side(self, DiffTextRegion::SplitRight)?,
            },
        };
        Some(lines)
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
                changed,
                moved: rows::no_word_ranges(),
                source: DiffLensSource::Patch { src_ix },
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
