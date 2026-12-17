//! Window layout and UI-setting persistence: snapshot construction and the
//! debounced writes to the workspace store and the session file.

use super::*;

impl GitCometView {
    pub(crate) fn current_workspace_layout(&self, cx: &gpui::App) -> session::WorkspaceLayout {
        let (change_tracking_height, untracked_height) =
            self.details_pane.read(cx).saved_status_section_heights();
        let sidebar_width = ui_scale::stored_design_units(Some(self.sidebar_width_design));
        let details_width = ui_scale::stored_design_units(Some(self.details_width_design));
        let main = self.main_pane.read(cx);
        let history_split_height = ui_scale::stored_design_units(main.history_split_height());
        session::WorkspaceLayout {
            sidebar_width,
            details_width,
            sidebar_collapsed: self.sidebar_collapsed,
            change_tracking_height,
            untracked_height,
            diff_placement: Some(main.diff_placement(cx).key().to_string()),
            history_split_height,
            side_panels: self.repositories.side_panels.read(cx).layouts.clone(),
            external_diff_window: main.external_diff_placement().cloned(),
        }
    }

    /// Record the live per-window layout synchronously. Debounced settings
    /// writes still handle ordinary resizing, but close/quit cannot wait for a
    /// weak-view timer that becomes invalid as soon as the window disappears.
    pub(crate) fn flush_workspace_environment(&self, cx: &mut gpui::Context<Self>) {
        let layout = self.current_workspace_layout(cx);
        let placement = self.window_placement.clone();
        crate::workspaces::update_window_environment(
            cx,
            self.window_handle.window_id(),
            layout,
            placement,
        );
    }

    /// Debounce the disk write for bounds-only changes. The live placement is
    /// already recorded in the group manager by the bounds observer; this
    /// flushes that manager without serializing this window's potentially
    /// stale copy of process-wide UI preferences.
    pub(super) fn schedule_workspace_persist(&mut self, cx: &mut gpui::Context<Self>) {
        self.workspace_persist_seq = self.workspace_persist_seq.wrapping_add(1);
        let seq = self.workspace_persist_seq;
        cx.spawn(
            async move |view: WeakEntity<GitCometView>, cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let _ = view.update(cx, |this, cx| {
                    if this.workspace_persist_seq == seq {
                        crate::workspaces::persist_unsaved_placement(cx);
                    }
                });
            },
        )
        .detach();
    }

    /// Focused mergetool windows do not participate in durable workspaces, so
    /// they keep their own size keys, which workspace writes never touch.
    /// Persist only the dimensions: a resize must not write a stale snapshot
    /// of unrelated preferences owned by another window.
    pub(super) fn schedule_legacy_window_bounds_persist(&mut self, cx: &mut gpui::Context<Self>) {
        #[cfg(test)]
        {
            self.ui_settings_persist_requests_for_test =
                self.ui_settings_persist_requests_for_test.wrapping_add(1);
        }
        self.ui_settings_persist_seq = self.ui_settings_persist_seq.wrapping_add(1);
        let seq = self.ui_settings_persist_seq;
        cx.spawn(
            async move |view: WeakEntity<GitCometView>, cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let size = view
                    .update(cx, |this, _cx| {
                        if this.ui_settings_persist_seq != seq {
                            return None;
                        }
                        let width: f32 = this.last_window_size.width.round().into();
                        let height: f32 = this.last_window_size.height.round().into();
                        let valid = |value: f32| value.is_finite() && value >= 1.0;
                        (valid(width) && valid(height)).then_some((width as u32, height as u32))
                    })
                    .ok()
                    .flatten();
                if let Some((width, height)) = size {
                    let _ = cx
                        .background_executor()
                        .spawn_with_priority(gpui::Priority::Low, async move {
                            crate::session_writes::persist_mergetool_window_size(width, height)
                        })
                        .await;
                }
            },
        )
        .detach();
    }

    /// Only write values owned by this window. The settings window, repository
    /// picker and hidden-section writer each persist their own preferences.
    /// Leaving those fields at None preserves the latest values on disk.
    fn ui_settings_snapshot(
        &self,
        layout: &session::WorkspaceLayout,
        cx: &mut gpui::App,
    ) -> session::UiSettings {
        let ww: f32 = self.last_window_size.width.round().into();
        let wh: f32 = self.last_window_size.height.round().into();
        let window_width = (ww.is_finite() && ww >= 1.0).then_some(ww as u32);
        let window_height = (wh.is_finite() && wh >= 1.0).then_some(wh as u32);
        let main = self.main_pane.read(cx);
        let (history_show_graph, history_show_author, history_show_date, history_show_sha) =
            main.history_visible_column_preferences(cx);
        let (history_show_tags, history_auto_fetch_tags_on_repo_activation) =
            main.history_tag_preferences(cx);
        let history_relative_dates = main.history_relative_dates(cx);
        let history_show_graph_gradient = main.history_show_graph_gradient(cx);
        let history_highlight_commit_chain = main.history_highlight_commit_chain(cx);
        let renderer = self.diff_renderer.read(cx);
        let (
            mergetool_auto_advance,
            mergetool_collapse_unchanged,
            mergetool_output_scroll_sync,
            mergetool_show_line_numbers,
        ) = renderer.mergetool_preferences();
        let mergetool_view_three_way = renderer.mergetool_view_three_way;
        let font_preferences = crate::font_preferences::current(cx);
        let appearance = crate::appearance::current(cx);
        let diff = &self.ui_model.read(cx).preferences.diff;
        session::UiSettings {
            window_width,
            window_height,
            sidebar_width: layout.sidebar_width,
            details_width: layout.details_width,
            sidebar_collapsed: Some(self.sidebar_collapsed),
            theme_mode: Some(self.theme_mode.key().to_string()),
            ui_density: Some(appearance.density.key().to_string()),
            ui_font_size_px: Some(appearance.ui_font_size_px),
            editor_font_size_px: Some(appearance.editor_font_size_px),
            markdown_preview_font_size_px: Some(appearance.markdown_preview_font_size_px),
            italic_comments: Some(appearance.italic_comments),
            ui_font_family: Some(font_preferences.ui_font_family),
            editor_font_family: Some(font_preferences.editor_font_family),
            use_font_ligatures: Some(font_preferences.use_font_ligatures),
            date_time_format: Some(self.date_time_format.key().to_string()),
            timezone: Some(self.timezone.key()),
            show_timezone: Some(self.show_timezone),
            change_tracking_view: Some(self.change_tracking_view.key().to_string()),
            file_list_layout: Some(self.file_list_layout.key().to_string()),
            file_list_sort: Some(self.file_list_sort.key().to_string()),
            diff_scroll_sync: Some(self.diff_scroll_sync.key().to_string()),
            diff_content_mode: Some(self.diff_content_mode.key().to_string()),
            diff_stream: Some(diff.stream),
            diff_whitespace_mode: Some(self.diff_whitespace_mode.key().to_string()),
            diff_case_mode: Some(diff.case_mode.key().to_string()),
            diff_engine: Some(diff.engine.key().to_string()),
            diff_view_mode: Some(self.diff_view_mode.key().to_string()),
            annotate_enabled: Some(self.annotate_enabled),
            diff_reveal_whitespace_chars: Some(self.diff_reveal_whitespace_chars),
            diff_word_wrap: Some(self.diff_word_wrap),
            diff_tab_size: Some(self.diff_tab_size),
            diff_show_line_numbers: Some(self.diff_show_line_numbers),
            remote_markdown_image_policy: Some(self.remote_markdown_image_policy.key().to_string()),
            allowed_remote_protocols: Some(
                self.remote_url_policy
                    .allowed_protocols()
                    .map(|protocol| protocol.key().to_string())
                    .collect(),
            ),
            check_for_updates_on_startup: Some(self.check_for_updates_on_startup),
            mergetool_auto_advance: Some(mergetool_auto_advance),
            mergetool_collapse_unchanged: Some(mergetool_collapse_unchanged),
            mergetool_output_scroll_sync: Some(mergetool_output_scroll_sync),
            mergetool_show_line_numbers: Some(mergetool_show_line_numbers),
            mergetool_view_three_way: Some(mergetool_view_three_way),
            change_tracking_height: layout.change_tracking_height,
            untracked_height: layout.untracked_height,
            history_show_graph: Some(history_show_graph),
            history_show_graph_gradient: Some(history_show_graph_gradient),
            history_show_author: Some(history_show_author),
            history_show_date: Some(history_show_date),
            history_show_sha: Some(history_show_sha),
            history_relative_dates: Some(history_relative_dates),
            history_highlight_commit_chain: Some(history_highlight_commit_chain),
            history_show_tags: Some(history_show_tags),
            history_tag_fetch_mode: Some(if history_auto_fetch_tags_on_repo_activation {
                gitcomet_state::model::GitLogTagFetchMode::OnRepositoryActivation
            } else {
                gitcomet_state::model::GitLogTagFetchMode::Disabled
            }),
            ..Default::default()
        }
    }

    pub(super) fn schedule_ui_settings_persist(&mut self, cx: &mut gpui::Context<Self>) {
        #[cfg(test)]
        {
            self.ui_settings_persist_requests_for_test =
                self.ui_settings_persist_requests_for_test.wrapping_add(1);
        }
        self.ui_settings_persist_seq = self.ui_settings_persist_seq.wrapping_add(1);
        let seq = self.ui_settings_persist_seq;

        cx.spawn(
            async move |view: WeakEntity<GitCometView>, cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let settings = view
                    .update(cx, |this, cx| {
                        if this.ui_settings_persist_seq != seq {
                            return None;
                        }

                        let layout = this.current_workspace_layout(cx);
                        let settings = this.ui_settings_snapshot(&layout, cx);
                        crate::workspaces::update_window_environment(
                            cx,
                            this.window_handle.window_id(),
                            layout,
                            this.window_placement.clone(),
                        );
                        Some(settings)
                    })
                    .ok()
                    .flatten();

                let Some(settings) = settings else {
                    return;
                };

                let _ = cx
                    .background_executor()
                    .spawn_with_priority(gpui::Priority::Low, async move {
                        crate::session_writes::persist_ui_settings(settings)
                    })
                    .await;
            },
        )
        .detach();
    }

    pub(super) fn clamp_pane_widths_to_window(&mut self) {
        let total_w = self.last_window_size.width;
        if total_w.is_zero() {
            return;
        }

        let handle_w = self.pane_resize_handle_width();
        let main_min = self.main_min_width();
        let sidebar_min = self.sidebar_min_width();
        let details_min = self.details_min_width();
        let collapsed_w = self.pane_collapsed_width();

        if !self.sidebar_collapsed {
            let details_w =
                self.pane_footprint(self.details_collapsed, self.details_width.max(details_min));
            let max_sidebar = (total_w - details_w - main_min - handle_w).max(sidebar_min);
            self.sidebar_width = self.sidebar_width.max(sidebar_min).min(max_sidebar);
        } else {
            self.sidebar_width = self.sidebar_width.max(sidebar_min);
        }

        if !self.details_collapsed {
            let sidebar_w =
                self.pane_footprint(self.sidebar_collapsed, self.sidebar_width.max(sidebar_min));
            let max_details = (total_w - sidebar_w - main_min - handle_w).max(details_min);
            self.details_width = self.details_width.max(details_min).min(max_details);
        } else {
            self.details_width = self.details_width.max(details_min);
        }

        let sidebar_target = if self.sidebar_collapsed {
            collapsed_w
        } else {
            self.sidebar_width
        };
        let details_target = if self.details_collapsed {
            collapsed_w
        } else {
            self.details_width
        };

        if !self.sidebar_width_animating {
            self.sidebar_render_width = sidebar_target;
        } else {
            self.sidebar_render_width = self.sidebar_render_width.max(px(0.0)).min(total_w);
        }
        if !self.details_width_animating {
            self.details_render_width = details_target;
        } else {
            self.details_render_width = self.details_render_width.max(px(0.0)).min(total_w);
        }
    }
}
