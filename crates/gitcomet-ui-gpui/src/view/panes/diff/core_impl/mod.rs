use super::helpers::*;
use super::*;
use crate::kit::text_model::TextModelSnapshot;
use gitcomet_core::domain::{BlameSource, Diff, DiffPreviewTextSide, FileDiffImage, FileDiffText};
use gitcomet_core::mergetool_trace::{
    self, MergetoolTraceEvent, MergetoolTraceSideStats, MergetoolTraceStage,
};
use rustc_hash::{FxHashMap, FxHashSet, FxHasher};
use std::sync::Arc;
use std::time::Instant;

mod engine;
mod init;

pub(in crate::view) use engine::EngineNotice;
pub(in crate::view) use init::DiffRendererInit;
pub(in crate::view) use zero_row_notice::ZeroRowNotice;

pub(super) fn uniform_list_base_handle(handle: &UniformListScrollHandle) -> ScrollHandle {
    handle.0.borrow().base_handle.clone()
}

impl DiffRenderer {
    pub(in crate::view) fn unselected_shown_commit<'a>(
        repo: &RepoState,
        target: Option<&'a DiffTarget>,
    ) -> Option<&'a gitcomet_core::domain::CommitId> {
        let Some(DiffTarget::Commit { commit_id, .. }) = target else {
            return None;
        };
        let history = &repo.history_state;
        (history.selected_commit.as_ref() != Some(commit_id)
            && history.pending_diff_follow.is_none())
        .then_some(commit_id)
    }

    /// The diff bound to this pane, within the original repository snapshot.
    pub(in crate::view) fn bound_diff_state<'a>(
        &'a self,
        repo: &'a RepoState,
    ) -> &'a gitcomet_state::model::DiffState {
        self.input.diff().unwrap_or(&repo.diff_state)
    }

    pub(in crate::view) fn status_entry_for_path(
        &self,
        area: DiffArea,
        path: &std::path::Path,
    ) -> Option<&gitcomet_core::domain::FileStatus> {
        self.input.status_entry_for_path(area, path)
    }

    pub(in crate::view) fn notify_fingerprint_for(input: &DiffPaneInput) -> u64 {
        use std::hash::{Hash, Hasher};

        let mut hasher = FxHasher::default();
        input.source_id().hash(&mut hasher);
        match input {
            DiffPaneInput::Repository { binding, .. } => binding.hash(&mut hasher),
            DiffPaneInput::Snapshot { path, .. } => path.hash(&mut hasher),
        }
        if let Some(diff) = input.diff() {
            if let Some(target) = &diff.diff_target {
                crate::view::fingerprint::hash_diff_target(target, &mut hasher);
            }
            diff.diff_target_rev.hash(&mut hasher);
            diff.diff_state_rev.hash(&mut hasher);
            diff.stream_scope.hash(&mut hasher);
            diff.diff_rev.hash(&mut hasher);
            diff.diff_file_rev.hash(&mut hasher);
        }
        if let (Some(repo), Some(diff), Some(state)) =
            (input.repository(), input.diff(), input.repository_state())
        {
            repo.repository_mode.hash(&mut hasher);
            std::mem::discriminant(&repo.bare_mode_conversion).hash(&mut hasher);
            repo.shared_preferences
                .as_ref()
                .map(|snapshot| snapshot.revision)
                .hash(&mut hasher);
            state.diff_selection_mode.hash(&mut hasher);
            // How the file is read: a new choice or new attributes re-read it.
            diff.text_override_rev.hash(&mut hasher);
            diff.text_attributes_rev.hash(&mut hasher);
            // The historical-browse tint keys off content-preview mode, which can
            // share a diff_target with a plain diff of the same commit+path.
            diff.content_preview.hash(&mut hasher);
            // Entering or leaving the editor swaps the whole content body and
            // the toolbar; without this the pane would not re-render for it.
            diff.edit_mode.hash(&mut hasher);
            Self::unselected_shown_commit(repo, diff.diff_target.as_ref())
                .is_some()
                .hash(&mut hasher);
            repo.conflict_state.conflict_rev.hash(&mut hasher);
            // The large-file card's buttons and "Where is it?" list.
            repo.annex_whereis_rev.hash(&mut hasher);
            state
                .large_file_tools
                .git_lfs
                .is_not_found()
                .hash(&mut hasher);
            state
                .large_file_tools
                .git_annex
                .is_not_found()
                .hash(&mut hasher);

            // Only include status changes when viewing a working tree diff.
            let status_rev = if matches!(diff.diff_target, Some(DiffTarget::WorkingTree { .. })) {
                repo.status_cache_rev()
            } else {
                0
            };
            status_rev.hash(&mut hasher);
            // The open-file disk check keys off these; working-tree targets
            // only, for the same reason as the status rev.
            let disk_revs = if matches!(diff.diff_target, Some(DiffTarget::WorkingTree { .. })) {
                (repo.worktree_change_rev, repo.local_worktree_write_rev)
            } else {
                (0, 0)
            };
            disk_revs.hash(&mut hasher);
            // Edit-size sorting can change file neighbors without a status change.
            let line_stats_rev = match diff.diff_target.as_ref() {
                Some(DiffTarget::WorkingTree { area, .. }) => repo.line_stats_rev(*area),
                _ => 0,
            };
            line_stats_rev.hash(&mut hasher);
            // The file list a commit or comparison diff navigates through.
            let file_list_rev = match diff.diff_target {
                Some(DiffTarget::Commit { .. }) => repo.history_state.commit_details_rev,
                Some(DiffTarget::CommitRange { path: Some(_), .. }) => {
                    repo.history_state.range_files_rev
                }
                _ => 0,
            };
            file_list_rev.hash(&mut hasher);
            // The historical-browse tint keys off the file browser source. Not
            // `file_browser_rev`: that moves on every sidebar search keystroke.
            repo.file_browser.active.hash(&mut hasher);
            repo.file_browser.source.hash(&mut hasher);

            // Blame/annotate data — when blame loads for the first time or changes
            // target, the annotation sidebar needs to repaint.
            diff.blame_path.hash(&mut hasher);
            diff.blame_source.hash(&mut hasher);
            matches!(&diff.blame, gitcomet_state::model::Loadable::Ready(_)).hash(&mut hasher);
        }

        hasher.finish()
    }

    /// Escape and the diff's close button. In the focused mergetool they
    /// cancel the tool through the guards a window close runs, so an
    /// extension or a running operation can still ask first.
    pub(in crate::view) fn close_diff_or_cancel(
        &mut self,
        repo_id: RepoId,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.store.policy.close_button
            || clear_diff_selection_action(self.view_mode)
                != ClearDiffSelectionAction::ExitFocusedMergetool
        {
            self.clear_diff_selection_or_exit(repo_id, cx);
            return;
        }
        self.set_focused_mergetool_exit_code(FOCUSED_MERGETOOL_EXIT_CANCELED);
        let handle = window.window_handle();
        // Deferred: the guards update the root view, which may be updating us.
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                crate::app::close_window_or_warn(window, cx)
            });
        });
    }

    /// A focused stream section passes the pane its review keys.
    pub(in crate::view) fn review_keys_focused(&self, window: &Window, cx: &App) -> bool {
        self.diff_panel_focus_handle.is_focused(window)
            || (self.stream_body().is_some()
                && self.diff_panel_focus_handle.contains_focused(window, cx))
    }

    pub(in crate::view) fn escape_returns_to_files(&self, window: &Window, cx: &App) -> bool {
        self.hosted_decor.is_none()
            && (self.effective_placement() == DiffPlacement::ExternalWindow
                || (self.review_keys_focused(window, cx)
                    && self
                        .commands
                        .navigation
                        .as_ref()
                        .is_some_and(|nav| nav.can_focus_review_files(window, cx))))
    }

    /// Escape's last steps, once the diff's search and inline submodule are
    /// closed: from the focused diff to its files, or else close the diff.
    /// A diff in a window of its own stays open, and Escape anywhere in that
    /// window gives the keyboard back to the main window, at its files.
    pub(in crate::view) fn escape_from_diff(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.escape_returns_to_files(window, cx) {
            let window = window.window_handle();
            self.commands
                .defer(DiffCommand::FocusReviewFiles { window }, cx);
            return true;
        }
        let Some(repo_id) = self
            .active_repo_id()
            .filter(|_| self.store.policy.escape_clears_target)
        else {
            return false;
        };
        self.clear_status_multi_selection(repo_id, cx);
        self.close_diff_or_cancel(repo_id, window, cx);
        true
    }

    pub(in crate::view) fn clear_diff_selection_or_exit(
        &mut self,
        repo_id: RepoId,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.store.policy.close_button {
            return;
        }
        match clear_diff_selection_action(self.view_mode) {
            ClearDiffSelectionAction::ClearSelection => {
                self.end_diff_engine_override_with_target();
                self.store.dispatch(Msg::ClearDiffSelection { repo_id });
            }
            ClearDiffSelectionAction::ExitFocusedMergetool => {
                self.set_focused_mergetool_exit_code(FOCUSED_MERGETOOL_EXIT_CANCELED);
                cx.quit();
            }
        }
    }

    pub(super) fn set_focused_mergetool_exit_code(&self, code: i32) {
        if let Some(exit_code) = &self.focused_mergetool_exit_code {
            exit_code.store(code, Ordering::SeqCst);
        }
    }

    pub(super) fn focused_mergetool_labels_or_default(&self) -> FocusedMergetoolLabels {
        self.focused_mergetool_labels
            .clone()
            .unwrap_or(FocusedMergetoolLabels {
                local: "LOCAL".to_string(),
                remote: "REMOTE".to_string(),
                base: "BASE".to_string(),
            })
    }

    pub(in crate::view) fn focused_mergetool_save_and_exit(
        &mut self,
        repo_id: RepoId,
        path: std::path::PathBuf,
        cx: &mut gpui::Context<Self>,
    ) {
        use gitcomet_core::conflict_output::ConflictMarkerLabels;

        let Some(repo) = self.repositories().iter().find(|repo| repo.id == repo_id) else {
            self.set_focused_mergetool_exit_code(FOCUSED_MERGETOOL_EXIT_ERROR);
            cx.quit();
            return;
        };

        let labels = self.focused_mergetool_labels_or_default();
        let materialized_output = (!self.conflict_resolved_output_is_streamed()).then(|| {
            self.conflict_resolver_input
                .read_with(cx, |input, _| input.text().to_string())
        });
        let save_payload = build_focused_mergetool_save_payload(
            &self.conflict_resolver.marker_segments,
            &self.conflict_resolver.conflict_region_indices,
            &self.conflict_resolved_output_block_map,
            materialized_output.as_deref(),
            ConflictMarkerLabels {
                local: labels.local.as_str(),
                remote: labels.remote.as_str(),
                base: labels.base.as_str(),
            },
        );
        if save_payload.total_conflicts != save_payload.resolved_conflicts
            || conflict_resolver::text_contains_conflict_markers(&save_payload.output)
        {
            cx.notify();
            return;
        }
        let workdir = repo.spec.workdir.clone();
        let exit_code = focused_mergetool_save_exit_code(
            save_payload.total_conflicts,
            save_payload.resolved_conflicts,
        );
        let output = self.conflict_output_text_for_save(repo_id, &path, save_payload.output);
        let Some(output) = self.conflict_output_bytes_for_save(output, cx) else {
            cx.notify();
            return;
        };
        self.finish_focused_mergetool_output(
            &workdir,
            &path,
            FocusedMergetoolOutput::Write(output.as_bytes()),
            exit_code,
            cx,
        );
    }

    pub(in crate::view) fn focused_mergetool_write_side_and_exit(
        &mut self,
        repo_id: RepoId,
        path: &std::path::Path,
        side: ThreeWayColumn,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(workdir) = self
            .repositories()
            .iter()
            .find(|repo| repo.id == repo_id)
            .map(|repo| repo.spec.workdir.clone())
        else {
            self.set_focused_mergetool_exit_code(FOCUSED_MERGETOOL_EXIT_ERROR);
            cx.quit();
            return;
        };
        // The side as Git checks it out, not the stage's blob: the current file
        // may be absent, and its encoding can differ from the side's.
        let bytes = match checked_out_conflict_side(&workdir, path, side) {
            Ok(bytes) => bytes,
            Err(err) => {
                eprintln!(
                    "Failed to read the {side:?} side of {}: {err}",
                    path.display()
                );
                self.set_focused_mergetool_exit_code(FOCUSED_MERGETOOL_EXIT_ERROR);
                cx.quit();
                return;
            }
        };
        self.finish_focused_mergetool_output(
            &workdir,
            path,
            FocusedMergetoolOutput::Write(&bytes),
            FOCUSED_MERGETOOL_EXIT_SUCCESS,
            cx,
        );
    }

    pub(in crate::view) fn focused_mergetool_delete_and_exit(
        &self,
        repo_id: RepoId,
        path: &std::path::Path,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(repo) = self.repositories().iter().find(|repo| repo.id == repo_id) else {
            self.set_focused_mergetool_exit_code(FOCUSED_MERGETOOL_EXIT_ERROR);
            cx.quit();
            return;
        };
        self.finish_focused_mergetool_output(
            &repo.spec.workdir,
            path,
            FocusedMergetoolOutput::Delete,
            FOCUSED_MERGETOOL_EXIT_SUCCESS,
            cx,
        );
    }

    fn finish_focused_mergetool_output(
        &self,
        workdir: &std::path::Path,
        path: &std::path::Path,
        output: FocusedMergetoolOutput<'_>,
        success_exit_code: i32,
        cx: &mut gpui::Context<Self>,
    ) {
        match apply_focused_mergetool_output(workdir, path, output) {
            Ok(()) => self.set_focused_mergetool_exit_code(success_exit_code),
            Err(err) => {
                let operation = match output {
                    FocusedMergetoolOutput::Write(_) => "write merged output to",
                    FocusedMergetoolOutput::Delete => "delete merged output",
                };
                eprintln!("Failed to {operation} {}: {err}", path.display());
                self.set_focused_mergetool_exit_code(FOCUSED_MERGETOOL_EXIT_ERROR);
            }
        }
        cx.quit();
    }
}

impl DiffRenderer {
    fn live_side_panes_width(&self, cx: &App) -> Option<Pixels> {
        if self.hosted_decor.is_some() {
            return None;
        }
        self.commands
            .navigation
            .as_ref()
            .and_then(|nav| nav.side_panes_width(cx))
    }

    pub(in crate::view) fn sync_layout_snapshot(&mut self, cx: &mut gpui::Context<Self>) {
        if let Some(width) = self.live_side_panes_width(cx) {
            self.layout_side_panes_width = width;
        }
    }

    pub(in crate::view) fn set_theme(&mut self, theme: AppTheme, cx: &mut gpui::Context<Self>) {
        self.theme = theme;
        self.conflict_resolved_output_provider_theme_epoch = self
            .conflict_resolved_output_provider_theme_epoch
            .wrapping_add(1)
            .max(1);
        self.file_editor_provider_theme_epoch =
            self.file_editor_provider_theme_epoch.wrapping_add(1).max(1);
        self.clear_diff_text_style_caches();
        self.clear_worktree_preview_segments_cache();
        self.clear_conflict_diff_style_caches();
        self.conflict_three_way_segments_cache.clear();
        self.conflict_three_way_query_segments_cache.clear();
        self.rebind_file_editor_highlight_provider(cx);
        if self.conflict_resolved_output_is_streamed() {
            self.conflict_resolved_preview_syntax_language = self
                .conflict_resolved_preview_path
                .as_ref()
                .and_then(rows::diff_syntax_language_for_path);
            self.conflict_resolved_output_measure_row = self
                .conflict_resolved_output_projection
                .as_ref()
                .map(conflict_resolver::ResolvedOutputProjection::widest_line_ix)
                .unwrap_or(0);
        } else {
            let output_snapshot = self
                .conflict_resolver_input
                .read_with(cx, |input, _| input.text_snapshot());
            self.conflict_resolved_preview_line_count = output_snapshot.line_count().max(1);
            self.conflict_resolved_output_measure_row =
                resolved_output_measure_row(&output_snapshot);
            self.refresh_conflict_resolved_output_syntax(&output_snapshot, None, cx);
        }
        cx.notify();
    }

    pub(in crate::view) fn apply_ui_scale_percent(
        &mut self,
        _previous_percent: u32,
        next_percent: u32,
        cx: &mut gpui::Context<Self>,
    ) {
        self.conflict_resolver_input.update(cx, |input, cx| {
            input.set_line_height(Some(self.theme.editor_row_height(next_percent)), cx);
        });
        // The editor's gutter sizes its rows from the same scale, so leaving
        // the buffer at the old line height would put the numbers out of step
        // with the code they label.
        self.file_editor_input.update(cx, |input, cx| {
            input.set_line_height(Some(self.theme.editor_row_height(next_percent)), cx);
        });
        cx.notify();
    }

    fn fonts_registered(&mut self, cx: &mut gpui::Context<Self>) {
        self.invalidate_diff_wrap_visible_cache();
        self.diff_horizontal_scroll.reset();
        self.forget_hosted_line_end_text();
        if let Some(decor) = &mut self.hosted_decor {
            decor.views.invalidate_text_measurements();
        }
        self.diff_markdown.change_extents_key = None;
        self.diff_markdown.change_extents_requested = None;
        self.conflict_text_hitboxes.clear();
        self.invalidate_font_metrics(cx);
    }

    pub(in crate::view) fn invalidate_font_metrics(&mut self, cx: &mut gpui::Context<Self>) {
        let row_height = self.theme.editor_row_height(ui_scale::current(cx).percent);
        self.file_editor_gutter_row_height = row_height;
        self.conflict_resolved_gutter_row_height = row_height;
        self.file_editor_wrap_row_starts.clear();
        self.diff_raw_input
            .update(cx, |input, cx| input.set_line_height(Some(row_height), cx));
        self.conflict_resolver_input
            .update(cx, |input, cx| input.set_line_height(Some(row_height), cx));
        self.file_editor_input
            .update(cx, |input, cx| input.set_line_height(Some(row_height), cx));
        self.clear_worktree_preview_segments_cache();
        self.diff_text_hitboxes.clear();
        self.diff_text_motion_targets.clear();
        self.diff_stage_gutter_cells.clear();
        self.diff_text_layout_cache_epoch = self.diff_text_layout_cache_epoch.wrapping_add(1);
        self.diff_text_layout_cache.clear();
        cx.notify();
    }

    pub(in crate::view) fn reset_diff_horizontal_scroll_state(&mut self) {
        self.diff_horizontal_scroll.reset();
        self.forget_hosted_line_end_text();
        // A reveal names a row in the view it was armed over. That view is gone,
        // so the request must go with it rather than fire against whatever row
        // now holds that index.
        self.diff_search_horizontal_reveal = None;
        self.markdown_interaction.reveal.clear();
        self.markdown_interaction.hovered_link = None;
        self.markdown_interaction.plain_link = None;
    }

    pub(in crate::view) fn diff_horizontal_content_width(&self) -> Pixels {
        self.diff_horizontal_content_width_for_column(DiffHorizontalScrollColumn::Primary)
    }

    pub(in crate::view) fn diff_horizontal_content_width_for_column(
        &self,
        column: DiffHorizontalScrollColumn,
    ) -> Pixels {
        self.diff_horizontal_scroll.content_widths[column.index()]
            .max(self.hosted_line_end_rows_width(column))
    }

    pub(in crate::view) fn diff_horizontal_layout_min_width(
        &self,
        column: DiffHorizontalScrollColumn,
    ) -> Pixels {
        self.diff_horizontal_content_width_for_column(column)
    }

    pub(in crate::view) fn record_diff_horizontal_content_width_for_column(
        &mut self,
        column: DiffHorizontalScrollColumn,
        width: Pixels,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.diff_word_wrap {
            return;
        }

        if self
            .diff_horizontal_scroll
            .record_content_width(column, width)
        {
            cx.notify();
        }
    }

    /// Notes the list on `diff_scroll` as it is built this frame, with
    /// `rows` rows.
    pub(in crate::view) fn note_diff_list_built(
        &mut self,
        rows: usize,
        window: &Window,
        cx: &mut App,
    ) {
        let built = self.list_built_now(rows, window, cx);
        if self.hosted_decor.is_some()
            && (self.diff_list_built.row_height != built.row_height
                || self.diff_list_built.scale_factor != built.scale_factor)
        {
            window.on_next_frame(|window, _| window.refresh());
        }
        self.diff_list_built = built;
    }

    /// A list of `rows` rows, built this frame at the editor's row height.
    pub(in crate::view) fn list_built_now(
        &self,
        rows: usize,
        window: &Window,
        cx: &mut App,
    ) -> helpers::state::DiffListBuilt {
        helpers::state::DiffListBuilt {
            rows,
            row_height: self
                .theme
                .editor_row_height(crate::ui_scale::UiScale::current(cx).percent()),
            scale_factor: window.scale_factor(),
        }
    }

    pub(in crate::view) fn diff_vertical_scrollbar_gutter_for_column(
        &self,
        _column: DiffHorizontalScrollColumn,
        _handle: UniformListScrollHandle,
    ) -> Pixels {
        components::Scrollbar::gutter(components::ScrollbarAxis::Vertical)
    }

    pub(in crate::view) fn diff_horizontal_scrollbar_gutter(
        &self,
        handles: &[&UniformListScrollHandle],
    ) -> Pixels {
        if self.diff_word_wrap {
            return px(0.0);
        }
        handles
            .iter()
            .map(|handle| {
                components::Scrollbar::visible_gutter(
                    (*handle).clone(),
                    components::ScrollbarAxis::Horizontal,
                )
            })
            .fold(px(0.0), Pixels::max)
    }

    #[cfg(test)]
    pub(in crate::view) fn diff_horizontal_scroll_max_offset_for_viewport(
        &self,
        column: DiffHorizontalScrollColumn,
        viewport_width: Pixels,
    ) -> Pixels {
        let viewport_width = viewport_width.max(px(0.0));
        let content_width = self.diff_horizontal_content_width_for_column(column);
        (content_width - viewport_width).max(px(0.0))
    }

    pub(in crate::view) fn conflict_resolved_output_is_streamed(&self) -> bool {
        self.conflict_resolved_output_projection.is_some()
    }

    pub(in crate::view) fn rebuild_conflict_resolved_output_block_map(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.conflict_resolver.output_is_protected {
            self.conflict_resolved_output_block_map =
                conflict_resolver::ResolvedOutputBlockMap::default();
            return;
        }
        let map = conflict_resolver::ResolvedOutputBlockMap::from_segments(
            &self.conflict_resolver.marker_segments,
        );
        if self.conflict_resolved_output_is_streamed()
            || self.conflict_resolver_input.read_with(cx, |input, _| {
                map.is_valid_for(&self.conflict_resolver.marker_segments, input.text())
            })
        {
            self.conflict_resolved_output_block_map = map;
        } else {
            self.conflict_resolved_output_block_map =
                conflict_resolver::ResolvedOutputBlockMap::default();
        }
    }

    pub(super) fn apply_conflict_resolved_output_edit_deltas(
        &mut self,
        edit_deltas: Vec<(Range<usize>, Range<usize>)>,
        output_text: &(impl conflict_resolver::ResolvedOutputSource + ?Sized),
    ) {
        if edit_deltas.is_empty() {
            return;
        }
        if !self
            .conflict_resolved_output_block_map
            .apply_edit_deltas(edit_deltas)
            || !self
                .conflict_resolved_output_block_map
                .is_valid_for(&self.conflict_resolver.marker_segments, output_text)
        {
            self.conflict_resolved_output_block_map =
                conflict_resolver::ResolvedOutputBlockMap::default();
        }
    }

    /// Follows an edit of the resolved output: folds it into the block map and
    /// the syntax tree, tracks whether the output differs from what was saved,
    /// and schedules the outline for the new text.
    fn on_conflict_resolver_input_changed(
        &mut self,
        input: Entity<components::TextInput>,
        cx: &mut gpui::Context<Self>,
    ) {
        let _perf_scope =
            crate::view::perf::span(crate::view::perf::ViewPerfSpan::ResolvedOutputEditObserve);
        let (output_snapshot, edit_deltas) = input.update(cx, |input, _| {
            (input.text_snapshot(), input.drain_recent_utf8_edit_deltas())
        });
        let outline_edit_delta = (edit_deltas.len() == 1)
            .then(|| edit_deltas.first().cloned())
            .flatten();
        // Fold the tree forward before anything else looks at the
        // buffer, so the very next frame paints from a tree that
        // already describes what was just typed.
        let syntax_edit = coalesce_resolved_output_edit_deltas(&edit_deltas);
        self.apply_conflict_resolved_output_edit_deltas(edit_deltas, &output_snapshot.rope());
        if !self.conflict_resolved_output_is_streamed() {
            self.refresh_conflict_resolved_output_syntax(&output_snapshot, syntax_edit, cx);
        }
        let source_revision = ResolvedOutputSourceRevision::from_snapshot(&output_snapshot);
        let output_modified = resolved_output_snapshot_is_modified(
            self.conflict_resolved_output_saved_snapshot.as_ref(),
            &output_snapshot,
        );
        if self.conflict_resolved_output_modified != output_modified {
            self.conflict_resolved_output_modified = output_modified;
            cx.notify();
        }
        let outline_delta = resolved_outline_delta_for_snapshot_transition(
            &self.conflict_resolved_preview_text,
            &output_snapshot,
            outline_edit_delta,
        );

        let path = self.conflict_resolver.path.clone();
        let needs_update = self.conflict_resolved_preview_path.as_ref() != path.as_ref()
            || self.conflict_resolved_preview_source_revision != Some(source_revision);
        if !needs_update {
            return;
        }

        self.conflict_resolved_preview_path = path.clone();
        self.conflict_resolved_preview_source_revision = Some(source_revision);
        self.schedule_conflict_resolved_outline_recompute(path, source_revision, outline_delta, cx);
        // The Save gates derive effective resolutions from the live
        // editor text, so the containing toolbar must re-render for
        // every edit even while session state remains deferred.
        cx.notify();
    }

    pub(in crate::view) fn conflict_resolved_output_is_modified(&self) -> bool {
        self.conflict_resolved_output_modified
    }

    pub(in crate::view) fn mark_conflict_resolved_output_saved(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.conflict_resolver.output_save_format.is_some() {
            self.conflict_resolver.output_saved_format = self.conflict_output_text_format();
            self.conflict_resolver.output_save_format = None;
        }
        self.conflict_resolved_output_saved_snapshot =
            (!self.conflict_resolved_output_is_streamed()).then(|| {
                self.conflict_resolver_input
                    .read_with(cx, |input, _| input.text_snapshot())
            });
        self.conflict_resolved_output_modified = false;
    }
}

impl DiffRenderer {
    fn sync_conflict_resolved_preview_projection(
        &mut self,
        projection: conflict_resolver::ResolvedOutputProjection,
        path: Option<&std::path::PathBuf>,
    ) {
        self.conflict_resolved_output_block_map =
            conflict_resolver::ResolvedOutputBlockMap::from_segments(
                &self.conflict_resolver.marker_segments,
            );
        self.conflict_resolved_output_projection = Some(projection.clone());
        self.conflict_resolved_preview_path = path.cloned();
        self.conflict_resolved_preview_source_revision = None;
        self.conflict_resolved_preview_text = TextModelSnapshot::default();
        self.conflict_resolved_preview_syntax_language =
            path.and_then(rows::diff_syntax_language_for_path);
        self.conflict_resolved_preview_line_count = projection.len();
        self.conflict_resolved_output_measure_row = projection.widest_line_ix();
        self.conflict_resolved_outline_stash = None;
        self.conflict_resolver.resolved_output_visible_dirty = true;
    }

    pub(in crate::view) fn refresh_streamed_resolved_output_preview_from_projection(
        &mut self,
        projection: conflict_resolver::ResolvedOutputProjection,
        path: Option<&std::path::PathBuf>,
    ) {
        let trace_started = Instant::now();
        let output_line_count = projection.len();
        let view_mode = self.conflict_resolver.view_mode;
        let computed = compute_resolved_outline_computation_from_projection(
            &projection,
            &self.conflict_resolver.marker_segments,
            view_mode,
            (!should_skip_resolved_outline_provenance(view_mode, output_line_count))
                .then(|| self.resolved_outline_source_view()),
        );
        self.sync_conflict_resolved_preview_projection(projection, path);
        self.apply_resolved_outline_computation(path, trace_started, computed);
    }

    pub(in crate::view) fn refresh_streamed_resolved_output_preview_from_markers(
        &mut self,
        path: Option<&std::path::PathBuf>,
    ) {
        let projection = conflict_resolver::ResolvedOutputProjection::from_segments(
            &self.conflict_resolver.marker_segments,
        );
        self.refresh_streamed_resolved_output_preview_from_projection(projection, path);
    }

    pub(in crate::view) fn ensure_conflict_resolved_output_materialized(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.conflict_resolved_output_is_streamed() {
            return;
        }

        // No size ceiling here. The output pane is editable by definition, and a
        // read-only fallback above some line count is a worse answer than a
        // slower one: the user opened a merge to resolve it. The buffer is
        // rope-backed and every hot path (syntax refresh, unresolved-row scan,
        // shaping) reads windows rather than the whole document, so cost scales
        // with the visible region plus the conflict count, not the file.
        let resolved =
            conflict_resolver::generate_resolved_text(&self.conflict_resolver.marker_segments);
        let path = self.conflict_resolver.path.clone();
        self.conflict_resolved_output_projection = None;
        self.conflict_resolved_preview_path = path.clone();
        self.fill_conflict_resolved_output_buffer(resolved, cx);
        self.conflict_resolved_preview_source_revision =
            Some(self.conflict_resolver_input.read_with(cx, |input, _| {
                ResolvedOutputSourceRevision::from_snapshot(&input.text_snapshot())
            }));
        self.rebuild_conflict_resolved_output_block_map(cx);
        self.recompute_conflict_resolved_outline_and_provenance(path.as_ref(), cx);
    }

    /// Load merged text into the resolved-output editor.
    ///
    /// Every path that fills this buffer goes through here, because filling it
    /// has one non-obvious obligation: `set_text` leaves the caret at
    /// end-of-document, and the pane opens scrolled to the top, so a caret
    /// parked at the far end sends the first arrow key (or undo) autoscrolling
    /// to the bottom of a file the user was reading from the top. Park it where
    /// the view actually is; the user has not placed a caret yet.
    pub(in crate::view) fn fill_conflict_resolved_output_buffer(
        &mut self,
        text: impl Into<SharedString>,
        cx: &mut gpui::Context<Self>,
    ) {
        let text = text.into();
        let line_ending = crate::kit::TextInput::detect_line_ending(text.as_ref());
        self.conflict_resolver_input.update(cx, |input, cx| {
            input.set_line_ending(line_ending);
            input.set_text(text, cx);
            input.set_caret(0, cx);
        });
    }

    /// Configure the resolved-output `TextInput` for rendering as the editable
    /// output pane. This is called from the render path, so it must stay cheap
    /// and side-effect free: the merged text is materialized into the buffer at
    /// bootstrap (see [`ensure_conflict_resolved_output_materialized`]), not here.
    /// It only points the editor at its shared scroll handle so the line-number
    /// gutter and the column scroll-sync group stay coupled to it.
    pub(in crate::view) fn prepare_conflict_resolved_output_editor(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        self.sync_conflict_resolved_output_active_conflict_highlight(cx);
        let scroll = self.conflict_resolved_output_editor_scroll.clone();
        self.conflict_resolver_input.update(cx, |input, cx| {
            input.set_read_only(false, cx);
            input.set_vertical_scroll_handle(Some(scroll));
            // Lay the editor out at content width so its `overflow_scroll`
            // container carries a horizontal `max_offset` on the shared handle,
            // letting the resolved output scroll-sync with the source columns
            // on the horizontal axis too.
            input.set_content_width_layout(true);
        });
    }
}

impl DiffRenderer {
    pub(in crate::view) fn clear_diff_text_query_overlay_cache(&mut self) {
        self.query_overlay.segments.clear();
        self.query_overlay.query = SharedString::default();
        self.query_overlay.options = Default::default();
        self.query_overlay.matcher = None;
        self.query_overlay.generation = self.query_overlay.generation.wrapping_add(1);
    }

    pub(in crate::view) fn invalidate_diff_text_query_overlay_cache(
        &mut self,
        query: &str,
        options: super::diff_search::DiffSearchOptions,
    ) {
        if self.query_overlay.query.as_ref() != query || self.query_overlay.options != options {
            self.query_overlay.query = query.to_string().into();
            self.query_overlay.options = options;
            self.query_overlay.matcher =
                super::diff_search::diff_search_query_matcher(query, options).map(Arc::new);
            self.query_overlay.generation = self.query_overlay.generation.wrapping_add(1);
        }
    }

    pub(in crate::view) fn sync_diff_text_query_overlay_cache(
        &mut self,
        query: &str,
        options: super::diff_search::DiffSearchOptions,
    ) {
        self.invalidate_diff_text_query_overlay_cache(query, options);
    }

    pub(in crate::view) fn clear_diff_text_style_caches(&mut self) {
        self.diff_text_segments_cache.clear();
        self.clear_diff_text_query_overlay_cache();
    }

    pub(in crate::view) fn clear_worktree_preview_segments_cache(&mut self) {
        self.worktree_preview_segments_cache.clear();
        self.worktree_preview_cache_write_blocked_until_rev = None;
    }

    pub(in crate::view) fn clear_conflict_diff_query_overlay_caches(&mut self) {
        self.conflict_diff_query_segments_cache_split.clear();
        self.conflict_three_way_query_segments_cache.clear();
        self.conflict_diff_query_cache_query = SharedString::default();
        self.conflict_diff_query_cache_options = Default::default();
    }

    pub(in crate::view) fn clear_conflict_diff_style_caches_preserving_query(&mut self) {
        self.conflict_diff_segments_cache_split.clear();
        self.conflict_diff_query_segments_cache_split.clear();
        self.conflict_three_way_query_segments_cache.clear();
    }

    pub(in crate::view) fn sync_conflict_diff_query_overlay_caches(
        &mut self,
        query: &str,
        options: super::diff_search::DiffSearchOptions,
    ) {
        if self.conflict_diff_query_cache_query.as_ref() != query
            || self.conflict_diff_query_cache_options != options
        {
            self.conflict_diff_query_cache_query = query.to_string().into();
            self.conflict_diff_query_cache_options = options;
            self.conflict_diff_query_segments_cache_split.clear();
            self.conflict_three_way_query_segments_cache.clear();
        }
    }

    pub(in crate::view) fn clear_conflict_diff_style_caches(&mut self) {
        self.clear_conflict_diff_style_caches_preserving_query();
        self.conflict_diff_query_cache_query = SharedString::default();
        self.conflict_diff_query_cache_options = Default::default();
    }

    pub(super) fn conflict_resolver_invalidate_resolved_outline(&mut self) {
        self.conflict_resolver.resolver_pending_recompute_seq = self
            .conflict_resolver
            .resolver_pending_recompute_seq
            .wrapping_add(1);
        self.conflict_resolved_preview_path = None;
        self.conflict_resolved_preview_source_revision = None;
        self.conflict_resolved_output_projection = None;
        self.conflict_resolved_preview_text = TextModelSnapshot::default();
        self.conflict_resolved_preview_syntax_language = None;
        self.conflict_resolved_preview_line_count = 0;
        self.conflict_resolved_output_measure_row = 0;
        self.conflict_resolved_outline_stash = None;
        self.conflict_three_way_prepared_syntax_documents = ThreeWaySides::default();
        self.conflict_three_way_syntax_inflight = ThreeWaySides::default();
        self.viewport_syntax.conflict = Default::default();
        self.conflict_three_way_segments_cache.clear();
        self.conflict_three_way_query_segments_cache.clear();
        self.conflict_resolver.resolved_outline = ResolvedOutlineData::default();
        self.conflict_resolver.resolved_output_visible_dirty = true;
    }
}

impl DiffRenderer {
    pub(in crate::view) fn set_active_context_menu_invoker(
        &mut self,
        next: Option<SharedString>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.active_context_menu_invoker == next {
            return;
        }
        self.active_context_menu_invoker = next.clone();
        cx.notify();
    }

    pub(in crate::view) fn set_date_time_format(
        &mut self,
        next: DateTimeFormat,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.date_time_format == next {
            return;
        }
        self.date_time_format = next;
        cx.notify();
    }

    pub(in crate::view) fn set_diff_scroll_sync(
        &mut self,
        next: DiffScrollSync,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.diff_scroll_sync == next {
            return;
        }

        self.diff_scroll_sync = next;
        self.sync_diff_split_scroll();
        self.sync_conflict_preview_scroll();
        cx.notify();
    }

    pub(in crate::view) fn one_sided_layout(&self) -> bool {
        self.layout_before_one_sided.is_some()
    }

    pub(in crate::view) fn requested_diff_view_mode(&self) -> DiffViewMode {
        self.layout_before_one_sided.unwrap_or(self.diff_view)
    }

    fn sync_diff_layout(&mut self, cx: &mut gpui::Context<Self>) {
        self.set_diff_view_mode(self.requested_diff_view_mode(), cx);
    }

    pub(in crate::view) fn set_diff_view_mode(
        &mut self,
        requested: DiffViewMode,
        cx: &mut gpui::Context<Self>,
    ) {
        let single = self.one_sided_diff_rows();
        if single != self.one_sided_layout() {
            self.invalidate_diff_surface();
            self.diff_visible_cache_len = 0;
        }
        self.layout_before_one_sided = single.then_some(requested);
        let next = if single {
            DiffViewMode::Inline
        } else {
            requested
        };
        if self.diff_view == next {
            return;
        }

        let search_anchor = self.diff_search_layout_anchor();
        self.diff_view = next;
        self.clear_diff_selection_state();
        self.reset_collapsed_diff_projection(false);
        self.viewport_syntax.file = Default::default();
        // Inline keys styled segments by `row_ix` while split keys them by
        // `row_ix * 2` / `row_ix * 2 + 1` (`file_diff_split_cache_key`) against
        // the same `split_left`/`split_right` epochs, so the two key spaces
        // alias. Clear on every mode change, not just the toolbar/hotkey ones.
        self.clear_diff_text_style_caches();
        self.clear_diff_text_projected_highlights();
        self.diff_search_after_layout_change(search_anchor, cx);
        cx.notify();
    }

    /// The chosen placement, whether or not a diff is open.
    pub(in crate::view) fn placement(&self) -> DiffPlacement {
        self.placement
    }

    /// A stream stays open while a card has cleared the file selection.
    pub(in crate::view) fn has_open_diff(&self) -> bool {
        self.stream_body().is_some() || self.rendered_diff_target().is_some()
    }

    /// The placement in effect: full screen unless a diff is open in the
    /// normal view.
    pub(in crate::view) fn effective_placement(&self) -> DiffPlacement {
        if self.view_mode == GitCometViewMode::Normal && self.has_open_diff() {
            self.placement
        } else {
            DiffPlacement::FullScreen
        }
    }

    /// A diff key pressed elsewhere in the main window. In a window of its
    /// own the diff takes its keys there.
    pub(crate) fn handle_diff_shortcut_from_outside(
        &mut self,
        keystroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.effective_placement() != DiffPlacement::ExternalWindow
            && self.handle_diff_shortcut(keystroke, window, cx)
    }

    pub(in crate::view) fn set_placement(
        &mut self,
        placement: DiffPlacement,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.placement != placement {
            self.placement = placement;
            cx.notify();
        }
    }

    pub(in crate::view) fn set_annotate_enabled(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.annotate_enabled == next {
            return;
        }

        self.annotate_enabled = next;
        // The annotation column changes the available text width, so word-wrap
        // column counts and wrapped-row projection must be recomputed.
        self.invalidate_diff_wrap_visible_cache();
        if next {
            // An explicit toggle on: retry a previously failed blame for the same
            // target (force = true). The per-frame Render path never forces.
            self.request_blame_for_current_target(true, cx);
        }
        cx.notify();
    }

    pub(in crate::view) fn annotate_column_limits(&self, ui_scale_percent: u32) -> (f32, f32) {
        let scale = crate::ui_scale::UiScale::from_percent(ui_scale_percent)
            .with_appearance(self.theme.metrics);
        let surface = self.diff_surface();
        let single = surface.file_preview || surface.file_editor;
        let mode = if single {
            DiffViewMode::Inline
        } else {
            self.diff_view
        };
        let available = (self.diff_columns_for(mode).row_widths()[0]
            - self.hosted_gutter_width(scale))
        .max(px(0.0));
        let cells = if single || mode == DiffViewMode::Split {
            LineNumberCells::single(self.diff_show_line_numbers)
        } else {
            self.line_number_cells(DiffTextRegion::Inline)
        };
        let text = cells.text_start(scale) + self.theme.editor_font_size(ui_scale_percent) * 2.0;
        let maximum = (available - text).max(available * 0.5);
        let unit = scale.scale_f32(1.0);
        (
            (f32::from(available * 0.4) / unit).min(rows::DIFF_ANNOTATION_MIN_WIDTH_PX),
            (f32::from(maximum) / unit).min(rows::DIFF_ANNOTATION_MAX_WIDTH_PX),
        )
    }

    pub(in crate::view) fn annotate_column_width_px(&self, ui_scale_percent: u32) -> Pixels {
        let (min, max) = self.annotate_column_limits(ui_scale_percent);
        crate::ui_scale::design_px_from_percent(
            self.annotate_column_width.clamp(min, max),
            ui_scale_percent,
        )
    }

    pub(in crate::view) fn blame_side(&self) -> DiffPreviewTextSide {
        self.one_sided_change_side()
            .unwrap_or(DiffPreviewTextSide::New)
    }

    fn rendered_blame_target(&self) -> Option<(std::path::PathBuf, BlameSource)> {
        self.rendered_diff_target()?.blame_target(self.blame_side())
    }

    pub(in crate::view) fn annotation_active(&self) -> bool {
        self.annotate_enabled
            && self
                .rendered_diff_target()
                .and_then(DiffTarget::file_path)
                .is_some()
            // Blame annotates stored lines, not the rows of a converted view.
            && !self.displays_converted_payload()
    }

    /// Whether the loaded (or retained) blame describes the diff target being
    /// rendered right now. `blame_path`/`blame_source` follow the store snapshot,
    /// which lags the dispatch by at least a frame, so just after a file switch
    /// they still name the previous file — its annotations must not be painted
    /// over the new one's rows.
    pub(in crate::view) fn blame_matches_rendered_target(&self) -> bool {
        let Some((path, source)) = self.rendered_blame_target() else {
            return false;
        };
        self.active_repo().is_some_and(|repo| {
            self.bound_diff_state(repo).blame_path.as_deref() == Some(path.as_path())
                && self.bound_diff_state(repo).blame_source.as_ref() == Some(&source)
        })
    }
}

impl DiffRenderer {
    /// When annotate is on, ensure blame for the currently displayed file/rev is
    /// loaded. Derives the path and revision from the rendered diff target and
    /// dispatches `LoadBlame`, skipping redundant loads.
    pub(in crate::view) fn request_blame_for_current_target(
        &mut self,
        force: bool,
        _cx: &mut gpui::Context<Self>,
    ) {
        // The stream's files load their own blame; the pane shows none.
        if self.stream_body().is_some() {
            return;
        }
        let Some(repo_id) = self.active_repo_id() else {
            return;
        };
        if self.displays_converted_payload() {
            return;
        }
        let Some((path, source)) = self.rendered_blame_target() else {
            return;
        };

        if let Some(repo) = self.active_repo() {
            let history = &self.bound_diff_state(repo);
            let same_target = history.blame_path.as_deref() == Some(path.as_path())
                && history.blame_source.as_ref() == Some(&source);
            if !should_request_blame(same_target, &history.blame, force) {
                return;
            }
        }

        self.store.dispatch(Msg::LoadBlame {
            repo_id,
            path,
            source,
        });
    }

    pub(in crate::view) fn set_diff_content_mode(
        &mut self,
        next: DiffContentMode,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.diff_content_mode == next {
            return;
        }

        let search_anchor = self.diff_search_layout_anchor();
        self.diff_content_mode = next;
        self.viewport_syntax.file = Default::default();
        self.clear_diff_selection_state();
        self.reset_file_diff_word_highlight_caches();
        self.clear_diff_text_style_caches();
        self.clear_diff_text_query_overlay_cache();
        self.clear_conflict_diff_style_caches();
        self.clear_conflict_diff_query_overlay_caches();
        self.clear_worktree_preview_segments_cache();
        self.reset_collapsed_diff_projection(false);
        self.ensure_rendered_patch_diff_cache(cx);
        if self.needs_file_diff_rows() {
            self.ensure_file_diff_cache(cx);
        }
        if self.current_main_diff_wants_file_diff() {
            self.ensure_file_image_diff_cache(cx);
        }
        self.diff_search_after_layout_change(search_anchor, cx);
        cx.notify();
    }

    pub(in crate::view) fn set_diff_whitespace_mode(
        &mut self,
        next: DiffWhitespaceMode,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.diff_whitespace_mode == next {
            return;
        }

        self.diff_whitespace_mode = next;
        self.diff_comparison_changed(cx);
    }

    pub(in crate::view) fn set_diff_case_mode(
        &mut self,
        next: DiffCaseMode,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.diff_case_mode == next {
            return;
        }

        self.diff_case_mode = next;
        self.diff_comparison_changed(cx);
    }

    pub(in crate::view) fn diff_comparison(&self) -> DiffComparison {
        DiffComparison {
            whitespace: self.diff_whitespace_mode,
            case: self.diff_case_mode,
        }
    }

    /// The rows that show as changed, and the words highlighted in them,
    /// follow the comparison: both are rebuilt.
    fn diff_comparison_changed(&mut self, cx: &mut gpui::Context<Self>) {
        self.clear_diff_selection_state();
        self.rebuild_patch_visual_line_kinds_from_current_diff();
        self.diff_word_highlights.clear();
        self.diff_word_highlights_inflight = None;
        self.reset_file_diff_word_highlight_caches();
        self.clear_diff_text_style_caches();
        self.clear_diff_text_query_overlay_cache();
        self.clear_conflict_diff_style_caches();
        self.clear_conflict_diff_query_overlay_caches();
        self.conflict_three_way_segments_cache.clear();
        self.conflict_three_way_query_segments_cache.clear();
        self.clear_worktree_preview_segments_cache();
        self.reset_collapsed_diff_projection(true);
        self.diff_visible_cache_len = 0;
        self.diff_visible_cache_projection_rev = u64::MAX;
        self.diff_scrollbar_markers_cache.clear();
        if self.needs_file_diff_rows() {
            self.reset_file_diff_cache_data();
            self.ensure_file_diff_cache(cx);
        }
        if self.diff_search_active && !self.diff_search_query.is_empty() {
            self.diff_search_recompute_matches_preserving_current();
        }
        cx.notify();
    }

    pub(in crate::view) fn set_diff_reveal_whitespace_chars(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.reveal_whitespace_chars == next {
            return;
        }

        let search_anchor = self.diff_search_layout_anchor();
        self.reveal_whitespace_chars = next;
        self.clear_diff_text_style_caches();
        self.clear_conflict_diff_style_caches();
        self.conflict_three_way_segments_cache.clear();
        self.conflict_three_way_query_segments_cache.clear();
        self.diff_wrap_visible_cache_key = None;
        self.diff_wrap_visible_rows = Arc::from([]);
        if self.diff_word_wrap {
            self.diff_search_after_layout_change(search_anchor, cx);
        }
        cx.notify();
    }

    pub(in crate::view) fn set_diff_word_wrap(&mut self, next: bool, cx: &mut gpui::Context<Self>) {
        if self.diff_word_wrap == next {
            return;
        }

        let search_anchor = self.diff_search_layout_anchor();
        self.diff_word_wrap = next;
        self.diff_wrap_visible_cache_key = None;
        self.diff_wrap_visible_rows = Arc::from([]);
        self.reset_diff_horizontal_scroll_state();
        self.diff_search_after_layout_change(search_anchor, cx);
        cx.notify();
    }

    pub(in crate::view) fn set_diff_show_line_numbers(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.diff_show_line_numbers == next {
            return;
        }

        let search_anchor = self.diff_search_layout_anchor();
        self.diff_show_line_numbers = next;
        self.diff_wrap_visible_cache_key = None;
        self.reset_diff_horizontal_scroll_state();
        if self.diff_word_wrap {
            self.diff_search_after_layout_change(search_anchor, cx);
        }
        cx.notify();
    }

    pub(in crate::view) fn set_remote_markdown_image_policy(
        &mut self,
        next: RemoteMarkdownImagePolicy,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.remote_markdown_images.policy == next {
            return;
        }
        self.remote_markdown_images.policy = next;
        if let Some(stream) = &self.stream.view {
            stream.update(cx, |stream, cx| stream.set_image_policy(next, cx));
        }
        self.remote_markdown_images.approved_urls = Arc::default();
        self.remote_markdown_images.approval_revision = self
            .remote_markdown_images
            .approval_revision
            .wrapping_add(1);
        cx.notify();
    }

    pub(in crate::view) fn markdown_remote_image_access(
        &self,
        approval_view: Option<Entity<DiffRenderer>>,
    ) -> rows::MarkdownRemoteImageAccess {
        rows::MarkdownRemoteImageAccess {
            policy: self.remote_markdown_images.policy,
            approved_urls: Arc::clone(&self.remote_markdown_images.approved_urls),
            approval_view: approval_view.map(Into::into),
        }
    }

    pub(in crate::view) fn approve_remote_markdown_image(
        &mut self,
        url: SharedString,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.remote_markdown_images.policy != RemoteMarkdownImagePolicy::AskBeforeLoading {
            return;
        }
        if Arc::make_mut(&mut self.remote_markdown_images.approved_urls).insert(url) {
            self.remote_markdown_images.approval_revision = self
                .remote_markdown_images
                .approval_revision
                .wrapping_add(1);
            cx.notify();
        }
    }

    pub(in crate::view) fn active_repo_id(&self) -> Option<RepoId> {
        self.active_repo().map(|repo| repo.id)
    }

    pub(in crate::view) fn diff_source_id(&self) -> Option<DiffSourceId> {
        self.input.source_id()
    }

    /// Whether Git can run `git lfs` / `git annex`.
    pub(in crate::view) fn large_file_tools(
        &self,
    ) -> Option<&gitcomet_core::large_file_tools::LargeFileToolsState> {
        self.input
            .repository_state()
            .map(|state| &state.large_file_tools)
    }

    pub(in crate::view) fn active_repo(&self) -> Option<&RepoState> {
        self.input.repository()
    }

    pub(in crate::view) fn repositories(&self) -> &[RepoState] {
        // A hosted presenter owns documents in its bound repository. The
        // primary presenter can resolve documents across all open repositories.
        if self.hosted_decor.is_some() {
            return self.active_repo().map_or(&[], std::slice::from_ref);
        }
        self.input
            .repository_state()
            .map_or(&[], |state| state.repos.as_slice())
    }

    pub(in crate::view) fn shows_linked_worktree(&self) -> bool {
        self.input.shows_linked_worktree()
    }

    pub(in crate::view) fn active_inline_submodule_diff(
        &self,
    ) -> Option<&gitcomet_state::model::InlineSubmoduleDiffState> {
        self.input.diff()?.inline_submodule_diff.as_ref()
    }

    pub(in crate::view) fn selected_inline_submodule_diff_entry(
        &self,
    ) -> Option<&gitcomet_state::model::InlineSubmoduleDiffEntry> {
        let inline = self.active_inline_submodule_diff()?;
        inline.entries.get(inline.selected_ix)
    }

    pub(in crate::view) fn is_inline_submodule_diff_active(&self) -> bool {
        self.active_inline_submodule_diff().is_some()
    }

    pub(in crate::view) fn rendered_diff_target(&self) -> Option<&DiffTarget> {
        self.pending_target.as_ref().or_else(|| {
            self.active_inline_submodule_diff()
                .map(|inline| &inline.target)
                .or_else(|| self.input.diff()?.diff_target.as_ref())
        })
    }

    /// Whether the content pane is showing a file's full content *at the commit
    /// the file browser is pinned to*, i.e. whether it earns the historical
    /// browse tint. See [`historical_browse_content`].
    pub(in crate::view) fn historical_browse_content_active(&self) -> bool {
        let Some(repo) = self.active_repo() else {
            return false;
        };
        historical_browse_content(
            repo,
            self.bound_diff_state(repo).content_preview,
            self.rendered_diff_target(),
        )
    }

    pub(in crate::view) fn rendered_patch_diff_loadable(
        &self,
    ) -> Option<&gitcomet_state::model::Loadable<gitcomet_state::model::Shared<Diff>>> {
        if self.pending_target.is_some() {
            static LOADING: Loadable<Arc<Diff>> = Loadable::Loading;
            return Some(&LOADING);
        }
        if let Some(inline) = self.active_inline_submodule_diff() {
            Some(&inline.diff)
        } else {
            self.input.diff().map(|diff| &diff.diff)
        }
    }

    pub(in crate::view) fn rendered_patch_diff_rev(&self) -> u64 {
        self.active_inline_submodule_diff()
            .map(|inline| inline.diff_rev)
            .or_else(|| self.input.diff().map(|diff| diff.diff_rev))
            .unwrap_or(0)
    }
}

impl DiffRenderer {
    /// Persisted merge tool preferences: (auto-advance, collapse-unchanged
    /// default, output scroll sync, show line numbers). Read by the root view's
    /// UI settings persist.
    pub(in crate::view) fn mergetool_preferences(&self) -> (bool, bool, bool, bool) {
        (
            self.mergetool_auto_advance,
            self.mergetool_collapse_unchanged,
            self.mergetool_output_scroll_sync,
            self.mergetool_show_line_numbers,
        )
    }

    pub(in crate::view) fn schedule_ui_settings_persist(&mut self, cx: &mut gpui::Context<Self>) {
        if self.hosted_decor.is_none() {
            self.commands.send(DiffCommand::PersistSettings, cx);
        }
    }

    pub(in crate::view) fn set_mergetool_auto_advance_and_persist(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.mergetool_auto_advance == next {
            return;
        }
        self.mergetool_auto_advance = next;
        self.schedule_ui_settings_persist(cx);
        cx.notify();
    }

    pub(in crate::view) fn set_mergetool_output_scroll_sync_and_persist(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.mergetool_output_scroll_sync == next {
            return;
        }
        self.mergetool_output_scroll_sync = next;
        self.schedule_ui_settings_persist(cx);
        cx.notify();
    }

    pub(in crate::view) fn set_mergetool_view_three_way_and_persist(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.mergetool_view_three_way == next {
            return;
        }
        self.mergetool_view_three_way = next;
        // Unlike the cog-menu setters this can run while the root view is
        // already being updated (view-mode toggles), so schedule the persist
        // after the current update flush.
        self.commands.defer(DiffCommand::PersistSettings, cx);
        cx.notify();
    }

    pub(in crate::view) fn set_mergetool_show_line_numbers_and_persist(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.mergetool_show_line_numbers == next {
            return;
        }
        self.mergetool_show_line_numbers = next;
        self.schedule_ui_settings_persist(cx);
        cx.notify();
    }
}

impl DiffRenderer {
    pub(in crate::view) fn open_diff_hunk_menu_at(
        &mut self,
        src_ix: usize,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        cx.stop_propagation();
        if self.is_inline_submodule_diff_active() || self.displays_converted_payload() {
            return;
        }
        let Some(repo_id) = self.active_repo_id() else {
            return;
        };
        let invoker: SharedString = format!("diff_hunk_menu_{}_{}", repo_id.0, src_ix).into();
        self.open_popover_at(
            (PopoverKind::DiffHunkMenu { repo_id, src_ix }).invoked_by(invoker),
            anchor,
            window,
            cx,
        );
    }

    pub(in crate::view) fn open_popover_at(
        &mut self,
        kind: impl Into<PopoverRequest>,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let kind = kind.into();
        if self.structural_diff_active()
            && let PopoverKind::DiffHunkMenu { src_ix, .. } = &kind.kind
        {
            self.open_structural_block_menu(*src_ix, anchor, window, cx);
            return;
        }
        self.commands.defer(
            DiffCommand::OpenPopover {
                request: Box::new(kind),
                anchor: DiffPopoverAnchor::Point(anchor),
                pane: self.hosted_decor.as_ref().map(|_| cx.entity()),
                window: window.window_handle(),
            },
            cx,
        );
    }

    pub(in crate::view) fn open_popover_for_bounds(
        &mut self,
        kind: impl Into<PopoverRequest>,
        anchor_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.commands.defer(
            DiffCommand::OpenPopover {
                request: Box::new(kind.into()),
                anchor: DiffPopoverAnchor::Bounds(anchor_bounds),
                pane: self.hosted_decor.as_ref().map(|_| cx.entity()),
                window: window.window_handle(),
            },
            cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::view) fn open_conflict_resolver_input_row_context_menu(
        &mut self,
        invoker: SharedString,
        line_label: SharedString,
        line_target: ResolverPickTarget,
        chunk_label: SharedString,
        chunk_target: ResolverPickTarget,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.open_popover_at(
            (PopoverKind::ConflictResolverInputRowMenu {
                line_label,
                line_target,
                chunk_label,
                chunk_target,
            })
            .invoked_by(invoker),
            anchor,
            window,
            cx,
        );
    }
}

impl DiffRenderer {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::view) fn open_conflict_resolver_chunk_context_menu(
        &mut self,
        invoker: SharedString,
        conflict_ix: usize,
        has_base: bool,
        is_three_way: bool,
        selected_choices: Vec<conflict_resolver::ConflictChoice>,
        output_line_ix: Option<usize>,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // Opening the chunk menu selects that conflict and brings the
        // *other* pane to it — the pane the user right-clicked is already in
        // view and must not jump under the open menu. Reveals are non-strict:
        // nothing scrolls when the target rows are already fully visible.
        self.conflict_resolver_select_conflict(conflict_ix, cx);
        if output_line_ix.is_some() {
            // Invoked from the resolved output: reveal the source columns.
            if let Some(vi) = self.conflict_resolver_visible_ix_for_conflict(conflict_ix) {
                self.conflict_resolver_reveal_all_columns(vi);
            }
        } else {
            // Invoked from a source column: reveal the resolved output chunk.
            let output_text = (!self.conflict_resolved_output_is_streamed()).then(|| {
                self.conflict_resolver_input
                    .read_with(cx, |input, _| input.text().to_string())
            });
            let line_count = output_text
                .as_ref()
                .map(|text| text.split('\n').count().max(1))
                .unwrap_or_else(|| self.conflict_resolved_preview_line_count.max(1));
            if let Some(line) = self.conflict_resolver_output_line_for_conflict(
                conflict_ix,
                output_text.as_deref().unwrap_or(""),
            ) {
                self.conflict_resolver_reveal_resolved_output_line(line, line_count);
            }
        }
        let split_selection_rows = self.conflict_resolver_split_selection_row_count(conflict_ix);
        let (join_previous_region, join_next_region) =
            self.conflict_resolver_join_region_targets(conflict_ix);
        self.open_popover_at(
            (PopoverKind::ConflictResolverChunkMenu {
                conflict_ix,
                has_base,
                is_three_way,
                selected_choices,
                output_line_ix,
                split_selection_rows,
                join_previous_region,
                join_next_region,
                alignment_marked_columns: self.conflict_resolver_alignment_marked_columns(),
                has_manual_alignments: self.conflict_resolver_has_manual_alignments(),
                output_is_protected: self.conflict_resolver.output_is_protected,
            })
            .invoked_by(invoker),
            anchor,
            window,
            cx,
        );
    }

    pub(in crate::view) fn conflict_resolver_selected_choices_for_conflict_ix(
        &self,
        conflict_ix: usize,
    ) -> Vec<conflict_resolver::ConflictChoice> {
        conflict_group_selected_choices_for_ix(
            &self.conflict_resolver.marker_segments,
            &self.conflict_resolver.conflict_region_indices,
            conflict_ix,
        )
    }

    pub(in crate::view) fn conflict_resolver_has_base_for_conflict_ix(
        &self,
        conflict_ix: usize,
    ) -> bool {
        self.conflict_resolver
            .marker_segments
            .iter()
            .filter_map(|seg| match seg {
                conflict_resolver::ConflictSegment::Block(block) => Some(block.base.is_some()),
                _ => None,
            })
            .nth(conflict_ix)
            .unwrap_or(false)
    }

    pub(in crate::view) fn conflict_resolver_split_selection_row_count(
        &self,
        conflict_ix: usize,
    ) -> Option<usize> {
        let selection = self.conflict_resolver.row_selection?;
        if selection.selecting || selection.conflict_ix != conflict_ix {
            return None;
        }
        self.conflict_resolver.split_boundaries_for_selection()?;
        Some(selection.row_range().count())
    }

    fn conflict_resolver_join_region_targets(
        &self,
        conflict_ix: usize,
    ) -> (
        Option<ConflictResolverJoinTarget>,
        Option<ConflictResolverJoinTarget>,
    ) {
        let Some(region_index) = self
            .conflict_resolver
            .conflict_region_indices
            .get(conflict_ix)
            .copied()
        else {
            return (None, None);
        };
        if self
            .conflict_resolver
            .conflict_region_indices
            .iter()
            .filter(|&&index| index == region_index)
            .take(2)
            .count()
            != 1
        {
            return (None, None);
        }
        let Some(repo_id) = self
            .conflict_resolver
            .repo_id
            .or_else(|| self.active_repo_id())
        else {
            return (None, None);
        };
        let Some(path) = self.conflict_resolver.dispatch_path() else {
            return (None, None);
        };
        let Some(repo) = self.repositories().iter().find(|repo| repo.id == repo_id) else {
            return (None, None);
        };
        if repo.conflict_state.conflict_rev != self.conflict_resolver.conflict_rev {
            return (None, None);
        }
        let Some(session) = repo.conflict_state.conflict_session.as_ref() else {
            return (None, None);
        };
        if session.path != path.as_path()
            || session.strategy
                != gitcomet_core::conflict_session::ConflictResolverStrategy::FullTextResolver
            || region_index >= session.regions.len()
        {
            return (None, None);
        }

        let target = |first_region_index| ConflictResolverJoinTarget {
            repo_id,
            path: path.clone(),
            conflict_rev: repo.conflict_state.conflict_rev,
            first_region_index,
        };
        let visible_ix_for_unique_region = |wanted: usize| {
            let mut matches = self
                .conflict_resolver
                .conflict_region_indices
                .iter()
                .enumerate()
                .filter_map(|(ix, &region)| (region == wanted).then_some(ix));
            let first = matches.next()?;
            matches.next().is_none().then_some(first)
        };
        let previous = region_index.checked_sub(1).and_then(|previous_region| {
            let previous_ix = visible_ix_for_unique_region(previous_region)?;
            (previous_ix.checked_add(1) == Some(conflict_ix)
                && self
                    .conflict_resolver
                    .conflict_blocks_have_joinable_context(previous_ix, conflict_ix))
            .then(|| target(previous_region))
        });
        let next = region_index.checked_add(1).and_then(|next_region| {
            if next_region >= session.regions.len() {
                return None;
            }
            let next_ix = visible_ix_for_unique_region(next_region)?;
            (conflict_ix.checked_add(1) == Some(next_ix)
                && self
                    .conflict_resolver
                    .conflict_blocks_have_joinable_context(conflict_ix, next_ix))
            .then(|| target(region_index))
        });
        (previous, next)
    }

    pub(in crate::view) fn open_conflict_resolver_output_context_menu(
        &mut self,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let (selected_text, cursor_offset, clicked_offset, content) =
            self.conflict_resolver_input.read_with(cx, |i, _| {
                (
                    i.selected_text(),
                    i.cursor_offset(),
                    i.offset_for_position(anchor),
                    i.text().to_string(),
                )
            });
        let context_line =
            conflict_resolver_output_context_line(&content, cursor_offset, Some(clicked_offset));

        self.open_conflict_resolver_output_context_menu_at_line(
            context_line,
            selected_text,
            content,
            anchor,
            window,
            cx,
        );
    }

    pub(in crate::view) fn open_conflict_resolver_output_context_menu_for_line(
        &mut self,
        line_ix: usize,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.conflict_resolved_output_is_streamed() {
            let context_line =
                line_ix.min(self.conflict_resolved_preview_line_count.saturating_sub(1));
            self.open_conflict_resolver_output_context_menu_at_line(
                context_line,
                None,
                String::new(),
                anchor,
                window,
                cx,
            );
            return;
        }

        let content = self
            .conflict_resolver_input
            .read_with(cx, |i, _| i.text().to_string());
        let context_line = line_ix.min(self.conflict_resolved_preview_line_count.saturating_sub(1));
        let cursor_offset = self
            .conflict_resolver_input
            .read(cx)
            .text_snapshot()
            .line_range_with_terminator(context_line)
            .start;
        self.conflict_resolver_input.update(cx, |input, cx| {
            input.set_cursor_offset(cursor_offset, cx);
        });

        self.open_conflict_resolver_output_context_menu_at_line(
            context_line,
            None,
            content,
            anchor,
            window,
            cx,
        );
    }

    fn open_conflict_resolver_output_context_menu_at_line(
        &mut self,
        context_line: usize,
        selected_text: Option<String>,
        content: String,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let conflict_marker = if self.conflict_resolved_output_is_streamed() {
            self.conflict_resolver
                .resolved_outline
                .markers
                .get(context_line)
                .copied()
                .flatten()
        } else {
            resolved_output_marker_for_line(
                &self.conflict_resolver.marker_segments,
                &content,
                context_line,
                &self.conflict_resolved_output_block_map,
            )
        };
        if let Some(marker) = conflict_marker {
            let is_three_way = self.conflict_resolver.view_mode
                == conflict_resolver::ConflictResolverViewMode::ThreeWay;
            let selected_choices =
                self.conflict_resolver_selected_choices_for_conflict_ix(marker.conflict_ix);
            let has_base = self.conflict_resolver_has_base_for_conflict_ix(marker.conflict_ix);
            let invoker: SharedString = format!(
                "resolver_output_chunk_menu_{}_{}",
                marker.conflict_ix, context_line
            )
            .into();
            self.open_conflict_resolver_chunk_context_menu(
                invoker,
                marker.conflict_ix,
                has_base,
                is_three_way,
                selected_choices,
                Some(context_line),
                anchor,
                window,
                cx,
            );
            return;
        }

        let is_three_way = self.conflict_resolver.view_mode
            == conflict_resolver::ConflictResolverViewMode::ThreeWay;

        let (has_source_a, has_source_b, has_source_c) = if is_three_way {
            (
                self.conflict_resolver
                    .three_way_has_line(ThreeWayColumn::Base, context_line),
                self.conflict_resolver
                    .three_way_has_line(ThreeWayColumn::Ours, context_line),
                self.conflict_resolver
                    .three_way_has_line(ThreeWayColumn::Theirs, context_line),
            )
        } else {
            {
                let row = self
                    .conflict_resolver
                    .two_way_split_row_by_source(context_line);
                (
                    row.as_ref().and_then(|r| r.old.as_ref()).is_some(),
                    row.as_ref().and_then(|r| r.new.as_ref()).is_some(),
                    false,
                )
            }
        };

        self.open_popover_at(
            PopoverKind::ConflictResolverOutputMenu {
                cursor_line: context_line,
                selected_text,
                has_source_a,
                has_source_b,
                has_source_c,
                is_three_way,
            },
            anchor,
            window,
            cx,
        );
    }
}

impl DiffRenderer {
    /// Paths a stage/unstage shortcut should act on when the file it targets is
    /// part of a multi-file status selection: the whole selection, resolved the
    /// same way the status row button and the context menu resolve it. `None`
    /// means there is no such selection and the caller keeps acting on the one
    /// file it already resolved.
    ///
    /// Reads only. The shortcut may still raise a confirmation the user cancels,
    /// so [`Self::clear_status_selection_for_shortcut`] is a separate step the
    /// caller owes once it commits to the action.
    pub(in crate::view) fn status_selection_for_shortcut(
        &mut self,
        repo_id: RepoId,
        area: DiffArea,
        path: &std::path::Path,
        cx: &mut gpui::Context<Self>,
    ) -> Option<Vec<std::path::PathBuf>> {
        self.commands
            .navigation
            .as_ref()?
            .selected_paths(repo_id, area, path, cx)
    }

    /// Whether acting on this file will consume the singleton row selection.
    /// Empty or unrelated selections must survive a shortcut in the diff pane.
    pub(in crate::view) fn status_single_selection_for_shortcut(
        &self,
        repo_id: RepoId,
        area: DiffArea,
        path: &std::path::Path,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.commands
            .navigation
            .as_ref()
            .is_some_and(|nav| nav.selected_single(repo_id, area, path, cx))
    }

    /// Drop the row selection a shortcut has just acted on.
    pub(in crate::view) fn clear_status_selection_for_shortcut(
        &mut self,
        repo_id: RepoId,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.hosted_decor.is_none() {
            self.commands.send(
                DiffCommand::ClearStatusSelection {
                    repo: repo_id,
                    multi_only: false,
                },
                cx,
            );
        }
    }

    pub(in crate::view) fn clear_status_multi_selection(
        &mut self,
        repo_id: RepoId,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.hosted_decor.is_none() {
            self.commands.send(
                DiffCommand::ClearStatusSelection {
                    repo: repo_id,
                    multi_only: true,
                },
                cx,
            );
        }
    }

    pub(in crate::view) fn open_submodule_inner_diff(
        &mut self,
        submodule_repo_path: std::path::PathBuf,
        target: DiffTarget,
        cx: &mut gpui::Context<Self>,
    ) {
        self.commands.send(
            DiffCommand::OpenSubmodule {
                path: submodule_repo_path,
                target,
            },
            cx,
        );
    }

    pub(in crate::view) fn active_change_tracking_view(
        &self,
        cx: &mut gpui::Context<Self>,
    ) -> ChangeTrackingView {
        self.commands
            .navigation
            .as_ref()
            .map(|nav| nav.change_tracking(cx))
            .unwrap_or(ChangeTrackingView::Combined)
    }

    /// Resolve the path against the pane's current order, including when
    /// navigation fell back to source order while its projection was unavailable.
    pub(in crate::view) fn scroll_status_section_to_path(
        &mut self,
        section: StatusSection,
        path: &std::path::Path,
        cx: &mut gpui::Context<Self>,
    ) {
        self.commands.send(
            DiffCommand::RevealStatus {
                section,
                path: path.to_path_buf(),
            },
            cx,
        );
    }
}

impl DiffRenderer {
    /// `position` is an index into the tree-ordered file list, not a display
    /// row: a tree pads the list with directory rows and may be hiding the
    /// target entirely, so it is revealed and resolved first.
    pub(in crate::view) fn scroll_commit_details_file_to_ix(
        &mut self,
        position: usize,
        cx: &mut gpui::Context<Self>,
    ) {
        self.commands.send(
            DiffCommand::RevealCommitFile {
                position,
                range: false,
            },
            cx,
        );
    }

    /// [`Self::scroll_commit_details_file_to_ix`] for the comparison view.
    pub(in crate::view) fn scroll_range_file_to_ix(
        &mut self,
        position: usize,
        cx: &mut gpui::Context<Self>,
    ) {
        self.commands.send(
            DiffCommand::RevealCommitFile {
                position,
                range: true,
            },
            cx,
        );
    }

    /// Shows `target` loading until the next input: a hosted pane sets it
    /// and feeds input only once its store answered the open.
    pub(in crate::view) fn set_pending_target(
        &mut self,
        target: DiffTarget,
        cx: &mut gpui::Context<Self>,
    ) {
        self.pending_target = Some(target);
        self.invalidate_diff_surface();
        self.clear_diff_selection_state();
        self.diff_stage_advance = None;
        self.diff_autoscroll_pending = true;
        self.ensure_file_diff_cache(cx);
        self.ensure_rendered_patch_diff_cache(cx);
        cx.notify();
    }

    pub(in crate::view) fn apply_input(
        &mut self,
        next: DiffPaneInput,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let fingerprint = Self::notify_fingerprint_for(&next);
        let resolved_pending = self.pending_target.take().is_some();
        if fingerprint == self.notify_fingerprint && !resolved_pending {
            let next_repositories: &[RepoState] = if self.hosted_decor.is_some() {
                next.repository().map_or(&[], std::slice::from_ref)
            } else {
                next.repository_state()
                    .map_or(&[], |state| state.repos.as_slice())
            };
            let repositories_changed = !self
                .repositories()
                .iter()
                .map(|repo| (repo.id, repo.lifetime()))
                .eq(next_repositories
                    .iter()
                    .map(|repo| (repo.id, repo.lifetime())));
            self.input = next;
            self.release_stale_submodule_summary_cache();
            if repositories_changed {
                self.prune_orphaned_file_editor_stash(cx);
            }
            // The status lanes and the action count are not in the fingerprint.
            self.resolve_next_file_advance(cx);
            return false;
        }
        self.notify_fingerprint = fingerprint;
        let leaving_place = self.leaving_place(&next);
        let prev_active_repo_id = self.active_repo_id();
        let prev_diff_target = self.rendered_diff_target().cloned();
        let next_repo_id = next.repository().map(|repo| repo.id);
        let next_diff_target = next.diff().and_then(|diff| {
            diff.inline_submodule_diff
                .as_ref()
                .map(|inline| inline.target.clone())
                .or_else(|| diff.diff_target.clone())
        });

        if prev_active_repo_id != next_repo_id || prev_diff_target != next_diff_target {
            self.remote_markdown_images.approved_urls = Arc::default();
            self.remote_markdown_images.approval_revision = self
                .remote_markdown_images
                .approval_revision
                .wrapping_add(1);
            // Another repository's file at the same path is another file.
            self.rendered_preview_modes.end_markdown_budget_fallback();
            // So is a place kept for a reload: targets compare equal across
            // repositories.
            self.file_scroll.restore_preview_offset = None;
        }
        if prev_diff_target != next_diff_target {
            self.clear_diff_selection_state();
            self.diff_stage_advance = None;
            self.diff_autoscroll_pending = next_diff_target.is_some();
            self.worktree_preview_path = None;
            self.worktree_preview = Loadable::NotLoaded;
            // Never back to 0: the rev keys cached parses, and a repeat would
            // hand a returning file the parse of its old contents.
            self.worktree_preview_content_rev = self.worktree_preview_content_rev.wrapping_add(1);
            self.worktree_markdown.invalidate();
            self.worktree_preview_syntax_language = None;
            self.reset_worktree_preview_source_state();
            self.reset_diff_horizontal_scroll_state();
            self.reset_collapsed_diff_projection(true);
        }

        self.input = next;
        self.hand_over_place(leaving_place);
        if prev_diff_target != next_diff_target {
            self.end_override_of_closed_viewer(cx);
        }
        self.release_stale_submodule_summary_cache();
        // Absolute buffer identities survive tab closure in Documents.
        self.prune_orphaned_file_editor_stash(cx);
        self.sync_file_disk_check(
            prev_active_repo_id != next_repo_id || prev_diff_target != next_diff_target,
            cx,
        );

        self.sync_conflict_resolver(cx);
        self.ensure_rendered_patch_diff_cache(cx);
        self.sync_diff_layout(cx);
        self.ensure_file_image_diff_cache(cx);
        if self.needs_file_diff_rows() {
            self.ensure_file_diff_cache(cx);
        }

        self.resolve_next_file_advance(cx);

        cx.notify();
        true
    }
}

impl DiffRenderer {
    pub(in crate::view) fn cached_path_display(&self, path: &std::path::Path) -> SharedString {
        let mut cache = self.path_display_cache.borrow_mut();
        path_display::cached_path_display(&mut cache, path)
    }

    pub(in crate::view) fn touch_diff_text_layout_cache(
        &mut self,
        key: u64,
        layout: Option<ShapedLine>,
    ) {
        let epoch = self.diff_text_layout_cache_epoch;
        match layout {
            Some(layout) => {
                self.diff_text_layout_cache.insert(
                    key,
                    DiffTextLayoutCacheEntry {
                        layout,
                        last_used_epoch: epoch,
                    },
                );
            }
            None => {
                if let Some(entry) = self.diff_text_layout_cache.get_mut(&key) {
                    entry.last_used_epoch = epoch;
                }
            }
        }
    }

    /// Prune the layout cache if it has grown past the high-water mark.
    /// Call once per render frame (after bumping the epoch), **not** from
    /// the per-row `touch_diff_text_layout_cache` hot path.
    pub(in crate::view) fn prune_diff_text_layout_cache(&mut self) {
        if self.diff_text_layout_cache.len()
            <= DIFF_TEXT_LAYOUT_CACHE_MAX_ENTRIES + DIFF_TEXT_LAYOUT_CACHE_PRUNE_OVERAGE
        {
            return;
        }

        let over_by = self
            .diff_text_layout_cache
            .len()
            .saturating_sub(DIFF_TEXT_LAYOUT_CACHE_MAX_ENTRIES);
        if over_by == 0 {
            return;
        }

        let mut by_age: Vec<(u64, u64)> = self
            .diff_text_layout_cache
            .iter()
            .map(|(k, v)| (*k, v.last_used_epoch))
            .collect();
        by_age.sort_by_key(|(_, last_used)| *last_used);

        for (key, _) in by_age.into_iter().take(over_by) {
            self.diff_text_layout_cache.remove(&key);
        }
    }

    pub(in crate::view) fn diff_text_segments_cache_get(
        &self,
        key: usize,
        syntax_epoch: u64,
    ) -> Option<&CachedDiffStyledText> {
        versioned_cached_diff_styled_text_is_current(
            self.diff_text_segments_cache
                .get(key)
                .and_then(Option::as_ref),
            syntax_epoch,
        )
    }

    pub(in crate::view) fn file_diff_split_cache_key(
        &self,
        row_ix: usize,
        region: DiffTextRegion,
    ) -> Option<usize> {
        let base = row_ix.checked_mul(2)?;
        match region {
            DiffTextRegion::SplitLeft => Some(base),
            DiffTextRegion::SplitRight => base.checked_add(1),
            DiffTextRegion::Inline => None,
        }
    }

    pub(in crate::view) fn diff_text_segments_cache_set(
        &mut self,
        key: usize,
        syntax_epoch: u64,
        value: CachedDiffStyledText,
    ) -> &CachedDiffStyledText {
        if self.diff_text_segments_cache.len() <= key {
            self.diff_text_segments_cache.resize_with(key + 1, || None);
        }
        self.diff_text_segments_cache[key] = Some(VersionedCachedDiffStyledText {
            syntax_epoch,
            query_generation: 0,
            styled: value,
        });
        if self.query_overlay.segments.len() > key {
            self.query_overlay.segments[key] = None;
        }
        self.diff_text_segments_cache[key]
            .as_ref()
            .map(|entry| &entry.styled)
            .expect("just set")
    }
}

impl DiffRenderer {
    /// Returns the current diff search query, or an empty `SharedString` if search is inactive.
    pub(in crate::view) fn diff_search_query_or_empty(&self) -> SharedString {
        if self.diff_search_active {
            self.diff_search_query.clone()
        } else {
            SharedString::default()
        }
    }

    /// Returns the syntax mode for patch diff views (non-full-document).
    /// Uses `Auto` for small diffs and `HeuristicOnly` for large ones.
    pub(in crate::view) fn patch_diff_syntax_mode(&self) -> rows::DiffSyntaxMode {
        if self.patch_diff_row_len() <= rows::MAX_LINES_FOR_SYNTAX_HIGHLIGHTING {
            rows::DiffSyntaxMode::Auto
        } else {
            rows::DiffSyntaxMode::HeuristicOnly
        }
    }

    pub(in crate::view) fn conflict_row_styling_enabled(&self) -> bool {
        !self.conflict_resolver.is_binary_conflict
    }

    pub(in crate::view) fn conflict_row_syntax_language(&self) -> Option<rows::DiffSyntaxLanguage> {
        self.conflict_resolver.conflict_syntax_language
    }

    pub(in crate::view) fn worktree_preview_segments_cache_get(
        &self,
        key: usize,
    ) -> Option<&CachedDiffStyledText> {
        versioned_cached_diff_styled_text_is_current(
            self.worktree_preview_segments_cache.get(&key),
            self.worktree_preview_style_cache_epoch,
        )
    }

    pub(in crate::view) fn worktree_preview_segments_cache_set(
        &mut self,
        key: usize,
        value: CachedDiffStyledText,
    ) {
        self.worktree_preview_segments_cache.insert(
            key,
            VersionedCachedDiffStyledText {
                syntax_epoch: self.worktree_preview_style_cache_epoch,
                query_generation: 0,
                styled: value,
            },
        );
    }

    pub(in crate::view) fn is_file_diff_view_active(&self) -> bool {
        self.effective_diff_content_mode() == DiffContentMode::Full
            && self.rendered_file_diff_cache_is_current()
    }

    /// Whether the rows on screen are file-diff rows: the full file view, or
    /// collapsed hunks listing them.
    pub(in crate::view) fn lists_file_diff_rows(&self) -> bool {
        self.is_file_diff_view_active() || self.is_collapsed_diff_projection_active()
    }

    /// Whether the rasterized image diff on screen belongs to the current
    /// target. Deliberately not gated on [`DiffContentMode`]: an image has no
    /// collapsed form, so its rendered view is the same in either diff mode.
    pub(in crate::view) fn is_file_image_diff_view_active(&self) -> bool {
        let Some((repo_id, diff_file_rev, diff_target, _workdir, abs_path)) =
            self.rendered_file_diff_identity()
        else {
            return false;
        };
        self.file_image_diff_cache_repo_id == Some(repo_id)
            && self.file_image_diff_cache_rev == diff_file_rev
            && self.file_image_diff_cache_target == Some(diff_target)
            && self.file_image_diff_cache_path.as_ref() == Some(&abs_path)
            && self.file_image_diff_cache_complete
    }

    pub(in crate::view) fn consume_suppress_click_after_drag(&mut self) -> bool {
        if self.diff_suppress_clicks_remaining > 0 {
            self.diff_suppress_clicks_remaining =
                self.diff_suppress_clicks_remaining.saturating_sub(1);
            return true;
        }
        false
    }
}

impl DiffRenderer {
    /// Patch source lines behind a full-file diff row. The file-diff and
    /// collapsed views render whole file texts rather than patch rows, so a row
    /// is matched back to the patch by file path plus line number.
    pub(in crate::view) fn patch_src_ixs_for_file_diff_row(&self, row_ix: usize) -> Vec<usize> {
        let Some((old_line, new_line)) = self.file_diff_row_line_numbers(row_ix) else {
            return Vec::new();
        };
        self.patch_src_ixs_for_file_line(old_line, new_line)
    }

    fn patch_src_ixs_for_file_line(
        &self,
        old_line: Option<u32>,
        new_line: Option<u32>,
    ) -> Vec<usize> {
        // A row with no line number on either side cannot identify a patch line.
        if old_line.is_none() && new_line.is_none() {
            return Vec::new();
        }
        let Some(abs) = self.file_diff_cache_path.as_ref() else {
            return Vec::new();
        };
        let Some(workdir) = self.rendered_diff_workdir() else {
            return Vec::new();
        };
        let rel = abs.strip_prefix(workdir).unwrap_or(abs);
        // Git diffs use forward slashes even on Windows.
        let rel_str = rel.to_str().map(|text| text.replace('\\', "/"));

        let mut out = Vec::with_capacity(2);
        for src_ix in 0..self.patch_diff_row_len() {
            if self
                .diff_file_for_src_ix
                .get(src_ix)
                .and_then(|p| p.as_deref())
                != rel_str.as_deref()
            {
                continue;
            }
            let Some(line) = self.patch_diff_row(src_ix) else {
                continue;
            };
            let matched = match line.kind {
                gitcomet_core::domain::DiffLineKind::Add => {
                    new_line.is_some() && line.new_line == new_line
                }
                gitcomet_core::domain::DiffLineKind::Remove
                | gitcomet_core::domain::DiffLineKind::Context => {
                    old_line.is_some() && line.old_line == old_line
                }
                gitcomet_core::domain::DiffLineKind::Header
                | gitcomet_core::domain::DiffLineKind::Hunk => false,
            };
            if matched {
                out.push(src_ix);
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    pub(in crate::view) fn diff_src_ixs_for_visible_ix(&self, visible_ix: usize) -> Vec<usize> {
        if self.is_collapsed_diff_projection_active() {
            let Some(source_visible_ix) = self.diff_source_visible_ix_for_visible_ix(visible_ix)
            else {
                return Vec::new();
            };
            let Some(row) = self.collapsed_visible_row(source_visible_ix) else {
                return Vec::new();
            };
            match row {
                CollapsedDiffVisibleRow::HunkHeader { .. } => {
                    return row.header_action_src_ix().into_iter().collect();
                }
                CollapsedDiffVisibleRow::FileRow { row_ix } => {
                    return self.patch_src_ixs_for_file_diff_row(row_ix);
                }
            }
        }

        let Some(mapped_ix) = self.diff_mapped_ix_for_visible_ix(visible_ix) else {
            return Vec::new();
        };

        if self.is_file_diff_view_active() {
            return self.patch_src_ixs_for_file_diff_row(mapped_ix);
        }

        match self.diff_view {
            DiffViewMode::Inline => vec![mapped_ix],
            DiffViewMode::Split => {
                let Some(row) = self.patch_diff_split_row(mapped_ix) else {
                    return Vec::new();
                };
                match row {
                    PatchSplitRow::Raw { src_ix, .. } => vec![src_ix],
                    PatchSplitRow::Aligned {
                        old_src_ix,
                        new_src_ix,
                        ..
                    } => {
                        let mut out = Vec::with_capacity(2);
                        if let Some(ix) = old_src_ix {
                            out.push(ix);
                        }
                        if let Some(ix) = new_src_ix
                            && out.first().copied() != Some(ix)
                        {
                            out.push(ix);
                        }
                        out
                    }
                }
            }
        }
    }

    pub(super) fn diff_enclosing_hunk_src_ix(&self, src_ix: usize) -> Option<usize> {
        let src_ix = src_ix.min(self.patch_diff_row_len().saturating_sub(1));
        for ix in (0..=src_ix).rev() {
            let line = self.patch_diff_row(ix)?;
            if matches!(line.kind, gitcomet_core::domain::DiffLineKind::Header)
                && line.text.starts_with("diff --git ")
            {
                break;
            }
            if matches!(line.kind, gitcomet_core::domain::DiffLineKind::Hunk) {
                return Some(ix);
            }
        }
        None
    }
}

impl DiffRenderer {
    pub(in crate::view) fn select_all_diff_text(
        &mut self,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // Markdown preview (both file preview and diff preview) uses
        // markdown preview row counts instead of source-text line counts.
        if self.is_markdown_preview_active() {
            let Some(count) = self.markdown_preview_row_count() else {
                return;
            };
            if count == 0 {
                return;
            }
            let region = if self.is_file_preview_active() {
                DiffTextRegion::Inline
            } else {
                match self.diff_view {
                    DiffViewMode::Inline => DiffTextRegion::Inline,
                    DiffViewMode::Split => self
                        .diff_text_head
                        .or(self.diff_text_anchor)
                        .map(|p| p.region)
                        .filter(|r| {
                            matches!(r, DiffTextRegion::SplitLeft | DiffTextRegion::SplitRight)
                        })
                        .unwrap_or(DiffTextRegion::SplitLeft),
                }
            };
            let Some((end_visible_ix, end_offset)) = self.markdown_preview_region_eof(region)
            else {
                return;
            };

            self.diff_text_selecting = false;
            self.set_diff_text_span(
                DiffTextPos {
                    source_visible_ix: 0,
                    region,
                    offset: 0,
                },
                DiffTextPos {
                    source_visible_ix: end_visible_ix,
                    region,
                    offset: end_offset,
                },
            );
            if self.diff_text_has_selection() {
                self.diff_text_selection_owner.adopt(window, cx);
            }
            self.sync_diff_focus_to_text_selection();
            return;
        }

        if self.is_file_preview_active() {
            let Some(count) = self.worktree_preview_line_count() else {
                return;
            };
            if count == 0 {
                return;
            }
            let end_visible_ix = count - 1;
            let end_offset = self
                .diff_text_full_line_for_region(end_visible_ix, DiffTextRegion::Inline)
                .len();

            self.diff_text_selecting = false;
            self.set_diff_text_span(
                DiffTextPos {
                    source_visible_ix: 0,
                    region: DiffTextRegion::Inline,
                    offset: 0,
                },
                DiffTextPos {
                    source_visible_ix: end_visible_ix,
                    region: DiffTextRegion::Inline,
                    offset: end_offset,
                },
            );
            if self.diff_text_has_selection() {
                self.diff_text_selection_owner.adopt(window, cx);
            }
            self.sync_diff_focus_to_text_selection();
            return;
        }

        if self.diff_source_visible_len() == 0 {
            return;
        }

        let start_region = match self.diff_view {
            DiffViewMode::Inline => DiffTextRegion::Inline,
            DiffViewMode::Split => self
                .diff_text_head
                .or(self.diff_text_anchor)
                .map(|p| p.region)
                .filter(|r| matches!(r, DiffTextRegion::SplitLeft | DiffTextRegion::SplitRight))
                .unwrap_or(DiffTextRegion::SplitLeft),
        };

        let end_visible_ix = self.diff_source_visible_len() - 1;
        let end_region = start_region;
        let end_offset = self
            .diff_text_full_line_for_region(end_visible_ix, end_region)
            .len();

        self.diff_text_selecting = false;
        self.set_diff_text_span(
            DiffTextPos {
                source_visible_ix: 0,
                region: start_region,
                offset: 0,
            },
            DiffTextPos {
                source_visible_ix: end_visible_ix,
                region: end_region,
                offset: end_offset,
            },
        );
        if self.diff_text_has_selection() {
            self.diff_text_selection_owner.adopt(window, cx);
        }
        self.sync_diff_focus_to_text_selection();
    }

    pub(super) fn split_next_boundary_visible_ix(
        &self,
        from_visible_ix: usize,
        is_boundary: impl Fn(&PatchSplitRow) -> bool,
    ) -> Option<usize> {
        let visible_len = self.diff_visible_len();
        let from_visible_ix = from_visible_ix.min(visible_len.saturating_sub(1));
        for visible_ix in (from_visible_ix + 1)..visible_len {
            let row_ix = self.diff_mapped_ix_for_visible_ix(visible_ix)?;
            let row = self.patch_diff_split_row(row_ix)?;
            if is_boundary(&row) {
                return Some(visible_ix.saturating_sub(1));
            }
        }
        None
    }

    pub(super) fn diff_next_boundary_visible_ix(
        &self,
        from_visible_ix: usize,
        is_boundary: impl Fn(usize) -> bool,
    ) -> Option<usize> {
        let visible_len = self.diff_visible_len();
        let from_visible_ix = from_visible_ix.min(visible_len.saturating_sub(1));
        for visible_ix in (from_visible_ix + 1)..visible_len {
            let src_ix = self.diff_mapped_ix_for_visible_ix(visible_ix)?;
            if is_boundary(src_ix) {
                return Some(visible_ix.saturating_sub(1));
            }
        }
        None
    }
}

/// Decide whether a blame (re)load should be dispatched for the rendered target.
///
/// `same_target` is whether the currently loaded blame is for the same
/// file/source. `force` requests a retry of a previous failure (an explicit user
/// toggle); the per-frame Render path passes `false` so a persistent error does
/// not cause a dispatch-every-frame loop.
fn should_request_blame<T>(
    same_target: bool,
    blame: &gitcomet_state::model::Loadable<T>,
    force: bool,
) -> bool {
    use gitcomet_state::model::Loadable;
    if !same_target {
        // A new or changed target always (re)loads.
        return true;
    }
    match blame {
        // Already loaded or in flight for this target: nothing to do.
        Loadable::Ready(_) | Loadable::Loading => false,
        // A previous attempt failed: retry only on an explicit user toggle.
        Loadable::Error(_) => force,
        Loadable::NotLoaded => true,
    }
}

mod diff_wrap;
mod hover_tooltip;
mod live_syntax;
mod outline;
mod rendered_target;
mod scroll_sync;
mod zero_row_notice;

use diff_wrap::*;
use outline::*;

#[cfg(test)]
use scroll_sync::*;

#[cfg(test)]
mod tests;

/// How far apart a uniform list of `rows` rows laid them out when it last
/// did: the row it measured, which gpui snaps to device pixels. None before
/// it has laid any out.
pub(in crate::view) fn list_row_pitch(
    handle: &UniformListScrollHandle,
    rows: usize,
) -> Option<Pixels> {
    let size = handle.0.borrow().last_item_size?;
    (rows > 0).then(|| size.contents.height / rows as f32)
}

/// `length` as gpui lays it out at `scale_factor`: in whole device pixels,
/// halves toward zero, as its `round_to_device_pixel` does.
pub(in crate::view) fn device_snapped(length: Pixels, scale_factor: f32) -> Pixels {
    let device = f32::from(length) * scale_factor;
    px((device.abs() - 0.5).ceil().copysign(device) / scale_factor)
}
