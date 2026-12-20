use super::super::path_display;
use super::super::perf::{self, ViewPerfSpan};
use super::super::*;
use std::sync::atomic::{AtomicI32, Ordering};

mod actions_impl;
mod change_index;
mod conflict_actions;
mod conflict_edits;
mod core_impl;
pub(in crate::view) mod diff_cache;
mod diff_patch;
pub(in crate::view) mod diff_search;
mod diff_stage;
pub(in crate::view) mod diff_text;
mod file_disk;
pub(in crate::view) mod file_editor;
pub(in crate::view) mod helpers;
mod hosted_binding;
mod hosted_change_stops;
mod hosted_people;
mod hosted_views;
pub(in crate::view) mod input;
mod markdown_state;
mod marker_map;
mod media;
mod preview;
mod review_navigation;
mod row_selection;
mod scroll;
mod search_landing;
pub(in crate::view) mod services;
pub(in crate::view) mod stream;
pub(in crate::view) use preview::{
    TextDecodeRequest, preflight_worktree_file_for_editing, read_worktree_file_for_editing,
    read_worktree_file_version_for_editing,
};
mod file_place;
pub(in crate::view) mod submodule_summary;
mod surface;
mod text_format;
pub(in crate::view) use file_place::FileList;
pub(in crate::view) use search_landing::SearchLanding;
pub(in crate::view) use text_format::TextEncodingMenuState;

// The editor's free functions are exercised directly by the panel tests; the
// pane itself reaches them through `impl DiffRenderer`.
use crate::view::documents::disk::DiskIdentity;
pub(in crate::view) use crate::view::rows::LineNumberCells;
pub(in crate::view) use core_impl::{
    DiffRendererInit, EngineNotice, ZeroRowNotice, device_snapped, list_row_pitch,
};
#[cfg(test)]
pub(in crate::view) use diff_text::take_opened_web_links_for_tests;
pub(in crate::view) use file_disk::{DiskCheckCause, DiskSurface, FileDiskNotice, FileDiskSeen};
#[cfg(test)]
pub(in crate::view) use file_editor::*;
pub(crate) use helpers::state::DiffRenderer;
use helpers::*;
pub(in crate::view) use hosted_binding::PatchControlTarget;
pub(in crate::view) use hosted_views::measure_hosted_views;
use input::{DiffPaneInput, DiffSourceId};
pub(in crate::view) use markdown_state::*;
#[cfg(test)]
pub(in crate::view) use preview::{
    remote_markdown_image_row_visits_for_tests, reset_remote_markdown_image_row_visits_for_tests,
    take_link_followability_checks_for_tests,
};
use services::{DiffCommand, DiffCommands, DiffPopoverAnchor, DiffPreference, DiffServices};
#[cfg(test)]
pub(in crate::view) use surface::take_file_preview_active_checks_for_tests;
pub(in crate::view) use surface::{DiffBody, DiffSurfaceMemo};

#[cfg(not(test))]
const CONFLICT_RESOLVED_OUTLINE_DEBOUNCE_MS: u64 = 140;
const FOCUSED_MERGETOOL_EXIT_SUCCESS: i32 = 0;
const FOCUSED_MERGETOOL_EXIT_CANCELED: i32 = 1;
const FOCUSED_MERGETOOL_EXIT_ERROR: i32 = 2;

#[inline]
pub(in crate::view) fn pane_non_main_width_for_layout(
    sidebar_w: Pixels,
    details_w: Pixels,
    _sidebar_collapsed: bool,
    _details_collapsed: bool,
) -> Pixels {
    // Resize handles overlay pane boundaries and therefore consume no layout width.
    sidebar_w + details_w
}

#[inline]
pub(in crate::view) fn pane_content_width_for_layout_from_non_main_width(
    total_w: Pixels,
    non_main_w: Pixels,
) -> Pixels {
    (total_w - non_main_w).max(px(0.0))
}

/// The two steps above in one, for tests and benchmarks that hold the panes'
/// widths rather than their sum.
#[cfg(any(test, feature = "benchmarks"))]
pub(in crate::view) fn pane_content_width_for_layout(
    total_w: Pixels,
    sidebar_w: Pixels,
    details_w: Pixels,
    sidebar_collapsed: bool,
    details_collapsed: bool,
) -> Pixels {
    pane_content_width_for_layout_from_non_main_width(
        total_w,
        pane_non_main_width_for_layout(sidebar_w, details_w, sidebar_collapsed, details_collapsed),
    )
}

impl DiffRenderer {
    pub(in crate::view) fn measured_view(diff: Entity<Self>) -> AnyElement {
        gpui::container_query(move |size, _, cx| {
            diff.update(cx, |pane, _| pane.measured_content_width = Some(size.width));
            stable_cached_fill_view(diff)
        })
        .into_any_element()
    }
}

impl Render for DiffRenderer {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        #[cfg(any(test, feature = "benchmarks"))]
        {
            self.render_count += 1;
        }
        // Preview eligibility can change on disk between frames.
        self.invalidate_diff_surface();
        self.last_window_size = window.viewport_size();
        self.sync_layout_snapshot(cx);
        let bare_working_file = self.active_repo().is_some_and(RepoState::is_bare)
            && matches!(
                self.rendered_diff_target(),
                Some(
                    DiffTarget::WorkingTree { worktree: None, .. }
                        | DiffTarget::CommitRange {
                            to_commit_id: None,
                            ..
                        }
                )
            );
        if !bare_working_file && self.annotate_enabled && self.rendered_diff_target().is_some() {
            self.request_blame_for_current_target(false, cx);
        }
        let inner = if bare_working_file {
            components::empty_state(
                self.theme,
                "No working tree in bare mode",
                gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE,
            )
            .debug_selector(|| "bare_mode_diff".to_owned())
            .into_any_element()
        // The stream outlives a cleared selection, as after staging its file.
        } else if self.rendered_diff_target().is_some() || self.stream_body().is_some() {
            let body = self.diff_view(window, cx).into_any_element();
            self.report_hosted_change_stops(cx);
            body
        } else {
            div().into_any_element()
        };
        let search_action = std::mem::take(&mut self.diff_search_probe_render);
        crate::ui_probe::action_phase(search_action, "rendered", || {
            serde_json::json!({
                "window":format!("{:?}", window.window_handle().window_id()),
                "revision":self.diff_search_debounce_seq, "matches":self.diff_search_matches.len()
            })
        });
        div()
            .relative()
            .w_full()
            .map(|d| {
                if self.is_stream_section() && self.is_markdown_preview_active() {
                    d.flex_none()
                } else {
                    d.h_full()
                }
            })
            .child(inner)
    }
}

impl Drop for DiffRenderer {
    fn drop(&mut self) {
        self.file_diff_cancellation.cancel();
        if let Some(cache) = self
            .hosted_decor
            .as_ref()
            .and_then(|decor| decor.file_cache.as_ref())
        {
            cache.cancel();
        }
        self.patch_cancellation.cancel();
        if let Some(token) = &self.diff_search_cancellation {
            token.cancel();
        }
    }
}

#[cfg(test)]
mod tests;
