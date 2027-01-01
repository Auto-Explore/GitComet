use super::*;

impl DiffRenderer {
    pub(super) fn ensure_diff_split_cache(&mut self) {
        if self.diff_split_row_provider.is_some() {
            return;
        }
        if self.diff_split_cache_len == self.diff_cache.len() && !self.diff_split_cache.is_empty() {
            return;
        }
        self.diff_split_cache_len = self.diff_cache.len();
        self.diff_split_cache = build_patch_split_rows(&self.diff_cache).into();
    }

    pub(super) fn refresh_file_diff_projection(&mut self) {
        if let Some(decor) = &mut self.hosted_decor {
            decor.key = None;
        }
        // A toolbar render while the worker was running could have cached
        // the previous provider's stops and wraps under the incoming revision.
        // Even when the row count is identical, the changed rows can move.
        if self.lists_file_diff_rows() {
            self.patch_line_kinds.changes.clear();
            self.invalidate_diff_wrap_visible_cache();
            self.diff_focused_change_block = None;
        }
        if self.diff_comparison.case == DiffCaseMode::Ignore
            || self.is_collapsed_diff_projection_active()
        {
            self.reset_collapsed_diff_projection(false);
            self.ensure_diff_visible_indices_for_search();
        }
    }

    pub(in crate::view) fn ensure_diff_visible_indices(&mut self) {
        self.ensure_diff_visible_indices_inner(true);
    }

    pub(in crate::view::panes::diff) fn ensure_diff_visible_indices_for_search(&mut self) {
        self.ensure_diff_visible_indices_inner(false);
    }

    fn ensure_diff_visible_indices_inner(&mut self, recompute_search: bool) {
        let is_file_view = self.is_file_diff_view_active();
        let collapsed_projection_active = self.is_collapsed_diff_projection_active();
        let projection_rev = if collapsed_projection_active
            || (is_file_view && self.diff_comparison.case == DiffCaseMode::Ignore)
        {
            self.diff_visible_projection_rev
        } else {
            0
        };
        let needs_collapsed_rebuild = collapsed_projection_active
            && (self.diff_visible_cache_projection_rev != projection_rev
                || self.diff_visible_view != self.diff_view
                || self.diff_visible_is_file_view != is_file_view);
        if needs_collapsed_rebuild {
            self.rebuild_collapsed_diff_projection();
        }

        let current_len = if collapsed_projection_active {
            self.collapsed_diff_visible_rows.len()
        } else if is_file_view {
            self.file_diff_row_len()
        } else {
            match self.diff_view {
                DiffViewMode::Inline => self.patch_diff_row_len(),
                DiffViewMode::Split => self.patch_diff_split_row_len(),
            }
        };

        if self.diff_visible_cache_len == current_len
            && self.diff_visible_view == self.diff_view
            && self.diff_visible_is_file_view == is_file_view
            && self.diff_visible_cache_projection_rev == projection_rev
        {
            return;
        }

        let preserve_horizontal_width = collapsed_projection_active
            && self.diff_visible_cache_projection_rev != u64::MAX
            && self.diff_visible_view == self.diff_view
            && self.diff_visible_is_file_view == is_file_view;

        self.patch_line_kinds.changes.clear();
        self.diff_visible_cache_len = current_len;
        self.diff_visible_view = self.diff_view;
        self.diff_visible_is_file_view = is_file_view;
        self.diff_visible_cache_projection_rev = projection_rev;
        self.diff_wrap_visible_rows = Arc::from([]);
        self.diff_wrap_visible_cache_key = None;
        if !preserve_horizontal_width {
            self.reset_diff_horizontal_scroll_state();
        }
        self.diff_visible_inline_map = None;
        self.diff_search_inline_patch_trigram_index = None;

        if collapsed_projection_active {
            self.diff_visible_indices = Arc::from([]);
            if recompute_search && self.diff_search_has_query() {
                self.diff_search_recompute_matches_for_current_view_preserving_current();
            }
            return;
        }

        if is_file_view {
            if !self.diff_visible_indices.is_empty() {
                self.diff_visible_indices = Arc::from([]);
            }
            self.diff_visible_inline_map = Some(
                match (&self.file_diff_inline_row_provider, self.diff_view) {
                    (Some(provider), DiffViewMode::Inline) => provider.full_visible_map.clone(),
                    _ => PatchInlineVisibleMap::identity(current_len),
                },
            );
            if recompute_search && self.diff_search_has_query() {
                self.diff_search_recompute_matches_for_current_view_preserving_current();
            }
            return;
        }

        match self.diff_view {
            DiffViewMode::Inline => {
                if self.diff_hide_unified_header_for_src_ix.len() == current_len {
                    self.diff_visible_inline_map = Some(PatchInlineVisibleMap::from_hidden_flags(
                        self.diff_hide_unified_header_for_src_ix.as_slice(),
                    ));
                    self.diff_visible_indices = Arc::from([]);
                } else {
                    self.diff_visible_indices = self
                        .patch_diff_rows_slice(0, current_len)
                        .into_iter()
                        .enumerate()
                        .filter_map(|(ix, line)| {
                            (!should_hide_unified_diff_header_line(&line)).then_some(ix)
                        })
                        .collect();
                }
            }
            DiffViewMode::Split => {
                if self.diff_split_row_provider.is_some() {
                    let meta = self.patch_split_visible_meta_from_source();
                    debug_assert_eq!(meta.total_rows, current_len);
                    self.patch_line_kinds.changes.patch = Some(meta.change_blocks().into());
                    self.diff_visible_indices = meta.visible_indices.into();
                    self.patch_line_kinds.changes.split_visible_flags = meta.visible_flags;
                } else {
                    self.ensure_diff_split_cache();

                    self.diff_visible_indices = self
                        .diff_split_cache
                        .iter()
                        .enumerate()
                        .filter_map(|(ix, row)| match row {
                            PatchSplitRow::Raw { src_ix, .. } => self
                                .diff_cache
                                .get(*src_ix)
                                .is_some_and(|line| !should_hide_unified_diff_header_line(line))
                                .then_some(ix),
                            PatchSplitRow::Aligned { .. } => Some(ix),
                        })
                        .collect();
                }
            }
        }

        if recompute_search && self.diff_search_has_query() {
            self.diff_search_recompute_matches_for_current_view_preserving_current();
        }
    }
}
