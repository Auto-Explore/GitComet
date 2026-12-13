use super::*;
use std::sync::Arc;

impl DiffRenderer {
    fn file_diff_word_ranges(
        &self,
        row_ix: usize,
        old: &gitcomet_core::file_diff::FileDiffLineText,
        new: &gitcomet_core::file_diff::FileDiffLineText,
    ) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
        if self.diff_comparison.case == DiffCaseMode::Ignore
            && !self.case_changes_revealed_at(row_ix)
        {
            capped_word_diff_ranges_for_file_diff_texts_ignoring_case(old, new)
        } else {
            capped_word_diff_ranges_for_file_diff_texts(old, new)
        }
    }

    pub(in crate::view) fn file_diff_inline_word_ranges(
        &mut self,
        inline_ix: usize,
    ) -> Arc<[Range<usize>]> {
        if let Some(ranges) = self
            .file_diff_inline_row_provider
            .as_ref()
            .and_then(|provider| {
                provider
                    .structural_ranges(inline_ix)
                    .or_else(|| provider.layout_changed_ranges(inline_ix))
            })
        {
            return ranges;
        }
        if let Some(ranges) = self.file_diff_inline_word_highlights.get(&inline_ix) {
            return Arc::clone(ranges);
        }

        if !matches!(
            self.file_diff_inline_visual_kind(inline_ix),
            gitcomet_core::domain::DiffLineKind::Add | gitcomet_core::domain::DiffLineKind::Remove
        ) {
            let empty: Arc<[Range<usize>]> = Arc::from(Vec::new());
            self.file_diff_inline_word_highlights
                .put(inline_ix, Arc::clone(&empty));
            return empty;
        }

        let ranges = self
            .file_diff_inline_modify_pair_texts(inline_ix)
            .map(|(old, new, kind)| {
                let (old_ranges, new_ranges) = self.file_diff_word_ranges(inline_ix, &old, &new);
                match kind {
                    gitcomet_core::domain::DiffLineKind::Remove => old_ranges,
                    gitcomet_core::domain::DiffLineKind::Add => new_ranges,
                    gitcomet_core::domain::DiffLineKind::Context
                    | gitcomet_core::domain::DiffLineKind::Header
                    | gitcomet_core::domain::DiffLineKind::Hunk => Vec::new(),
                }
            })
            .unwrap_or_default();
        let ranges: Arc<[Range<usize>]> = ranges.into();
        self.file_diff_inline_word_highlights
            .put(inline_ix, Arc::clone(&ranges));
        ranges
    }

    pub(in crate::view) fn file_diff_split_word_ranges(
        &mut self,
        row_ix: usize,
        region: DiffTextRegion,
    ) -> Arc<[Range<usize>]> {
        let is_left = match region {
            DiffTextRegion::SplitLeft => true,
            DiffTextRegion::SplitRight => false,
            DiffTextRegion::Inline => return Arc::from(Vec::new()),
        };
        if let Some(ranges) = self.file_diff_row_provider.as_ref().and_then(|provider| {
            provider
                .structural_ranges(row_ix, is_left)
                .or_else(|| provider.layout_changed_ranges(row_ix, is_left))
        }) {
            return ranges;
        }

        if let Some(ranges) = self.file_diff_split_word_highlights.get(&row_ix) {
            return if is_left {
                Arc::clone(&ranges.old)
            } else {
                Arc::clone(&ranges.new)
            };
        }

        if !matches!(
            self.file_diff_split_visual_kind(row_ix),
            gitcomet_core::file_diff::FileDiffRowKind::Modify
        ) {
            let ranges = FileDiffSplitWordHighlights {
                old: Arc::from(Vec::new()),
                new: Arc::from(Vec::new()),
            };
            let empty = Arc::clone(&ranges.old);
            self.file_diff_split_word_highlights.put(row_ix, ranges);
            return empty;
        }

        let pair = self.file_diff_split_modify_pair_texts(row_ix).or_else(|| {
            let row = self.file_diff_cache_rows.get(row_ix)?;
            if row.kind != gitcomet_core::file_diff::FileDiffRowKind::Modify {
                return None;
            }
            Some((row.old.clone()?, row.new.clone()?))
        });
        let (old_ranges, new_ranges) = pair
            .map(|(old, new)| self.file_diff_word_ranges(row_ix, &old, &new))
            .unwrap_or_default();

        let ranges = FileDiffSplitWordHighlights {
            old: old_ranges.into(),
            new: new_ranges.into(),
        };
        let selected = if is_left {
            Arc::clone(&ranges.old)
        } else {
            Arc::clone(&ranges.new)
        };
        self.file_diff_split_word_highlights.put(row_ix, ranges);
        selected
    }

    /// The words a line break moved on an inline row (#883), washed apart
    /// from its changed words.
    pub(in crate::view) fn file_diff_inline_moved_ranges(
        &self,
        inline_ix: usize,
    ) -> Arc<[Range<usize>]> {
        self.file_diff_inline_row_provider
            .as_ref()
            .map_or_else(rows::no_word_ranges, |provider| {
                provider.layout_moved_ranges(inline_ix)
            })
    }

    /// The words a line break moved on one side of a split row (#883).
    pub(in crate::view) fn file_diff_split_moved_ranges(
        &self,
        row_ix: usize,
        region: DiffTextRegion,
    ) -> Arc<[Range<usize>]> {
        let is_left = match region {
            DiffTextRegion::SplitLeft => true,
            DiffTextRegion::SplitRight => false,
            DiffTextRegion::Inline => return rows::no_word_ranges(),
        };
        self.file_diff_row_provider
            .as_ref()
            .map_or_else(rows::no_word_ranges, |provider| {
                provider.layout_moved_ranges(row_ix, is_left)
            })
    }

    /// An inline row's marked words: changed and moved.
    pub(in crate::view) fn file_diff_inline_marks(&mut self, inline_ix: usize) -> rows::RowMarks {
        rows::RowMarks {
            changed: self.file_diff_inline_word_ranges(inline_ix),
            moved: self.file_diff_inline_moved_ranges(inline_ix),
        }
    }

    /// One side of a split row's marked words: changed and moved.
    pub(in crate::view) fn file_diff_split_marks(
        &mut self,
        row_ix: usize,
        region: DiffTextRegion,
    ) -> rows::RowMarks {
        rows::RowMarks {
            changed: self.file_diff_split_word_ranges(row_ix, region),
            moved: self.file_diff_split_moved_ranges(row_ix, region),
        }
    }
}
