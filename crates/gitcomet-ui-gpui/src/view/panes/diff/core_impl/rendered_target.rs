use super::*;

impl DiffRenderer {
    pub(in crate::view) fn inline_diff_read_only_reason(&self) -> Option<&'static str> {
        use gitcomet_state::model::ForeignDiffOrigin;
        Some(match &self.active_inline_submodule_diff()?.origin {
            ForeignDiffOrigin::Worktree { .. } => {
                crate::view::pane_store::LINKED_WORKTREE_READ_ONLY
            }
            ForeignDiffOrigin::Submodule => {
                "This preview is read-only. Open the submodule to make changes."
            }
        })
    }

    pub(super) fn rendered_file_target_path(target: &DiffTarget) -> Option<&std::path::Path> {
        match target {
            DiffTarget::WorkingTree { path, .. } => Some(path.as_path()),
            DiffTarget::Commit { path, .. }
            | DiffTarget::CommitRange {
                path: Some(path), ..
            } => Some(path.as_path()),
            DiffTarget::CommitRange { path: None, .. } => None,
        }
    }

    pub(in crate::view) fn rendered_file_diff_loadable(
        &self,
    ) -> Option<&gitcomet_state::model::Loadable<Option<gitcomet_state::model::Shared<FileDiffText>>>>
    {
        if self.pending_target.is_some() {
            static LOADING: Loadable<Option<Arc<FileDiffText>>> = Loadable::Loading;
            return Some(&LOADING);
        }
        if let Some(inline) = self.active_inline_submodule_diff() {
            Some(&inline.diff_file)
        } else {
            self.input.diff().map(|diff| &diff.diff_file)
        }
    }

    pub(in crate::view) fn rendered_file_image_diff_loadable(
        &self,
    ) -> Option<
        &gitcomet_state::model::Loadable<Option<gitcomet_state::model::Shared<FileDiffImage>>>,
    > {
        if self.pending_target.is_some() {
            static LOADING: Loadable<Option<Arc<FileDiffImage>>> = Loadable::Loading;
            return Some(&LOADING);
        }
        if let Some(inline) = self.active_inline_submodule_diff() {
            Some(&inline.diff_file_image)
        } else {
            self.input.diff().map(|diff| &diff.diff_file_image)
        }
    }

    /// The rows on screen are not the lines Git stores: a Git LFS or
    /// git-annex payload, or text read through a textconv. Hunk actions and
    /// blame address stored lines, so neither applies.
    pub(in crate::view) fn displays_converted_payload(&self) -> bool {
        if let Some(Loadable::Ready(Some(file))) = self.rendered_file_diff_loadable() {
            return file.displays_converted_payload();
        }
        if self.pending_target.is_some() || self.is_inline_submodule_diff_active() {
            return false;
        }
        let Some(state) = self.input.diff() else {
            return false;
        };
        if let Loadable::Ready(Some(preview)) = &state.diff_preview_text_file {
            return preview.displays_converted_payload();
        }
        // Undecided until the text arrives: only the load compares the
        // converted bytes with the stored ones.
        state
            .diff_target
            .as_ref()
            .and_then(DiffTarget::file_path)
            .is_some()
            && matches!(&state.text_attributes, Loadable::Ready(attrs) if attrs.textconv.is_some())
    }

    pub(in crate::view) fn rendered_file_diff_rev(&self) -> u64 {
        self.active_inline_submodule_diff()
            .map(|inline| inline.diff_file_rev)
            .or_else(|| self.input.diff().map(|diff| diff.diff_file_rev))
            .unwrap_or(0)
    }

    pub(in crate::view) fn rendered_diff_workdir(&self) -> Option<&std::path::Path> {
        self.active_inline_submodule_diff()
            .map(|inline| inline.submodule_repo_path.as_path())
            .or_else(|| self.input.workdir())
    }

    pub(in crate::view) fn rendered_file_diff_identity(
        &self,
    ) -> Option<(
        DiffSourceId,
        u64,
        DiffTarget,
        std::path::PathBuf,
        std::path::PathBuf,
    )> {
        let repo_id = self.diff_source_id()?;
        let diff_file_rev = self.rendered_file_diff_rev();
        let diff_target = self.rendered_diff_target()?.clone();
        let workdir = self.rendered_diff_workdir()?.to_path_buf();
        let rel_path = Self::rendered_file_target_path(&diff_target)?;
        let abs_path = workdir.join(rel_path);
        Some((repo_id, diff_file_rev, diff_target, workdir, abs_path))
    }

    pub(in crate::view) fn supports_diff_content_mode_toggle(&self, is_file_preview: bool) -> bool {
        !is_file_preview
            && !self.input.is_patch_only_snapshot()
            && !self.is_worktree_target_directory()
            && Self::is_file_diff_target(self.rendered_diff_target())
    }

    /// The diff mode actually in effect. Collapsed hides the unchanged parts of
    /// a patch, so a target the state layer loads as whole-file content — an
    /// added, deleted, or untracked file, which has no patch — has nothing to
    /// collapse and stays on Full however the setting is set.
    pub(in crate::view) fn effective_diff_content_mode(&self) -> DiffContentMode {
        if self.one_sided_layout() {
            return DiffContentMode::Full;
        }
        if self.diff_content_mode == DiffContentMode::Collapsed
            && matches!(
                self.rendered_patch_diff_loadable(),
                Some(Loadable::NotLoaded)
            )
        {
            return DiffContentMode::Full;
        }
        self.diff_content_mode
    }

    pub(in crate::view) fn wants_file_diff_view(&self, is_file_preview: bool) -> bool {
        self.effective_diff_content_mode() == DiffContentMode::Full
            && self.supports_diff_content_mode_toggle(is_file_preview)
    }

    pub(in crate::view) fn wants_collapsed_diff_view(&self, is_file_preview: bool) -> bool {
        self.effective_diff_content_mode() == DiffContentMode::Collapsed
            && self.supports_diff_content_mode_toggle(is_file_preview)
    }

    pub(in crate::view) fn needs_file_diff_rows(&self) -> bool {
        let surface = self.diff_surface();
        surface.wants_file_diff || surface.wants_collapsed_diff
    }

    pub(super) fn current_main_diff_wants_file_diff(&self) -> bool {
        self.diff_surface().wants_file_diff
    }

    pub(in crate::view) fn rendered_patch_diff_cache_is_current(&self) -> bool {
        self.diff_source_id().is_some_and(|repo_id| {
            self.diff_cache_repo_id == Some(repo_id)
                && self.diff_cache_rev == self.rendered_patch_diff_rev()
                && self.diff_cache_target.as_ref() == self.rendered_diff_target()
        })
    }

    pub(super) fn matches_rendered_file(
        &self,
        source: Option<DiffSourceId>,
        revision: u64,
        target: Option<&DiffTarget>,
        path: Option<&std::path::Path>,
    ) -> bool {
        let (Some(source), Some(target), Some(path)) = (source, target, path) else {
            return false;
        };
        if self.diff_source_id() != Some(source)
            || self.rendered_file_diff_rev() != revision
            || self.rendered_diff_target() != Some(target)
        {
            return false;
        }
        let (Some(workdir), Some(file)) = (
            self.rendered_diff_workdir(),
            Self::rendered_file_target_path(target),
        ) else {
            return false;
        };
        if file.is_absolute() {
            return path == file;
        }
        path.strip_prefix(workdir)
            .is_ok_and(|suffix| suffix == file)
            || path == workdir.join(file)
    }

    pub(in crate::view::panes::diff) fn rendered_file_diff_cache_is_current(&self) -> bool {
        self.file_diff_cache_comparison == self.diff_comparison
            && self.file_diff_cache_engine == self.effective_diff_engine()
            && self.matches_rendered_file(
                self.file_diff_cache_repo_id,
                self.file_diff_cache_rev,
                self.file_diff_cache_target.as_ref(),
                self.file_diff_cache_path.as_deref(),
            )
    }

    pub(in crate::view) fn is_collapsed_diff_projection_active(&self) -> bool {
        self.effective_diff_content_mode() == DiffContentMode::Collapsed
            && self.diff_surface().wants_collapsed_diff
            && self.rendered_patch_diff_cache_is_current()
            && self.rendered_file_diff_cache_is_current()
    }

    /// Batches a pass over the visible rows' source-backed text.
    pub(in crate::view) fn batch_visible_row_reads(
        &self,
    ) -> gitcomet_core::file_diff::FileSliceBatch {
        super::super::diff_search::row_pass_batch(self.is_collapsed_diff_projection_active())
    }

    pub(in crate::view) fn collapsed_visible_row(
        &self,
        visible_ix: usize,
    ) -> Option<CollapsedDiffVisibleRow> {
        self.collapsed_diff_visible_rows.get(visible_ix).copied()
    }

    pub(in crate::view) fn current_collapsed_diff_projection_identity(
        &self,
    ) -> Option<CollapsedDiffProjectionIdentity> {
        let (repo_id, _diff_file_rev, diff_target, _workdir, abs_path) =
            self.rendered_file_diff_identity()?;
        Some(CollapsedDiffProjectionIdentity {
            repo_id,
            diff_target,
            file_path: abs_path,
            comparison: self.diff_comparison,
            patch_content_signature: self.diff_cache_content_signature,
            file_content_signature: self.file_diff_cache_content_signature,
        })
    }

    pub(in crate::view) fn reset_collapsed_diff_projection(&mut self, clear_reveals: bool) {
        self.collapsed_diff_hunks.clear();
        self.collapsed_diff_hunk_ix_by_src_ix.clear();
        if clear_reveals {
            self.collapsed_diff_reveals.clear();
            self.collapsed_diff_projection_identity = None;
        }
        self.collapsed_diff_visible_rows = Arc::from([]);
        self.collapsed_diff_hunk_visible_indices.clear();
        self.collapsed_diff_header_display_cache.clear();
        self.diff_visible_projection_rev = self.diff_visible_projection_rev.wrapping_add(1);
        self.clear_diff_text_projected_highlights();
        if clear_reveals {
            self.diff_visible_cache_projection_rev = u64::MAX;
        }
    }

    pub(in crate::view) fn invalidate_collapsed_diff_visible_projection(&mut self) {
        self.collapsed_diff_visible_rows = Arc::from([]);
        self.collapsed_diff_hunk_visible_indices.clear();
        self.collapsed_diff_header_display_cache.clear();
        self.diff_visible_projection_rev = self.diff_visible_projection_rev.wrapping_add(1);
        // Revealing a hunk renumbers every row below it. The click highlights are
        // stored against the row indices they were projected onto, so leaving
        // them would paint the pair and the name's uses over unrelated rows --
        // and, since the spans are per-row display columns, over unrelated
        // characters.
        self.clear_diff_text_projected_highlights();
    }

    // Apply the mode inside the pane first, then sync the root preference
    // without re-entering `diff_renderer.update(...)`.
    pub(in crate::view) fn set_diff_content_mode_and_persist(
        &mut self,
        next: DiffContentMode,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(stream) = self.stream_body() {
            stream.update(cx, |stream, cx| stream.reset_content_overrides(next, cx));
            cx.notify();
        }
        self.set_diff_content_mode(next, cx);
        if self.hosted_decor.is_none() {
            self.commands
                .send(DiffCommand::Preference(DiffPreference::Content(next)), cx);
        }
    }

    pub(in crate::view) fn set_diff_whitespace_mode_and_persist(
        &mut self,
        next: DiffWhitespaceMode,
        cx: &mut gpui::Context<Self>,
    ) {
        self.choose_diff_whitespace_mode(next, cx);
        self.commands.send(
            DiffCommand::Preference(DiffPreference::Whitespace(next)),
            cx,
        );
    }

    pub(in crate::view) fn set_diff_case_mode_and_persist(
        &mut self,
        next: DiffCaseMode,
        cx: &mut gpui::Context<Self>,
    ) {
        self.set_diff_case_mode(next, cx);
        self.commands
            .send(DiffCommand::Preference(DiffPreference::Case(next)), cx);
    }

    pub(in crate::view) fn set_diff_layout_mode_and_persist(
        &mut self,
        next: DiffLayoutMode,
        cx: &mut gpui::Context<Self>,
    ) {
        self.set_diff_layout_mode(next, cx);
        self.commands.send(
            DiffCommand::Preference(DiffPreference::LayoutMode(next)),
            cx,
        );
    }

    pub(in crate::view) fn set_diff_reveal_whitespace_chars_and_persist(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.reveal_whitespace_chars != next {
            self.set_diff_reveal_whitespace_chars(next, cx);
        }
        self.commands.send(
            DiffCommand::Preference(DiffPreference::RevealWhitespace(next)),
            cx,
        );
    }

    pub(in crate::view) fn set_diff_word_wrap_and_persist(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.diff_word_wrap != next {
            self.set_diff_word_wrap(next, cx);
        }
        self.commands
            .send(DiffCommand::Preference(DiffPreference::Wrap(next)), cx);
    }

    pub(in crate::view) fn set_diff_lens_and_persist(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.set_diff_lens(next, cx);
        self.commands
            .send(DiffCommand::Preference(DiffPreference::Lens(next)), cx);
    }

    pub(in crate::view) fn set_diff_show_line_numbers_and_persist(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.diff_show_line_numbers != next {
            self.set_diff_show_line_numbers(next, cx);
        }
        self.commands.send(
            DiffCommand::Preference(DiffPreference::LineNumbers(next)),
            cx,
        );
    }
}
