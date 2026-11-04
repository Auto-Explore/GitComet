//! Window layout and UI-setting persistence: snapshot construction and the
//! debounced writes to the workspace store and the session file.

use super::*;

#[derive(Default)]
pub(super) struct WindowPersistence {
    resize_seq: u64,
    layout_seq: u64,
    last_layout: LayoutSettings,
    /// Applying a settings broadcast updates controls in this window. The
    /// originating window already enqueued the write.
    pub(super) receiving: bool,
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
struct LayoutSettings {
    size: Option<(u32, u32)>,
    sidebar_width: Option<u32>,
    details_width: Option<u32>,
    sidebar_collapsed: bool,
    change_tracking_height: Option<u32>,
    untracked_height: Option<u32>,
}

fn window_dimensions(size: Size<Pixels>) -> Option<(u32, u32)> {
    let width: f32 = size.width.round().into();
    let height: f32 = size.height.round().into();
    let valid = |value: f32| value.is_finite() && value >= 1.0;
    (valid(width) && valid(height)).then_some((width as u32, height as u32))
}

impl LayoutSettings {
    fn patch(self, previous: Self) -> session::UiSettings {
        let size = self.size.filter(|_| previous.size != self.size);
        let changed = |value: Option<u32>, old| value.filter(|_| old != value);
        session::UiSettings {
            window_width: size.map(|s| s.0),
            window_height: size.map(|s| s.1),
            sidebar_width: changed(self.sidebar_width, previous.sidebar_width),
            details_width: changed(self.details_width, previous.details_width),
            sidebar_collapsed: (previous.sidebar_collapsed != self.sidebar_collapsed)
                .then_some(self.sidebar_collapsed),
            change_tracking_height: changed(
                self.change_tracking_height,
                previous.change_tracking_height,
            ),
            untracked_height: changed(self.untracked_height, previous.untracked_height),
            ..Default::default()
        }
    }
}

impl GitCometView {
    pub(super) fn save_preference(
        &self,
        change: super::preference_change::PreferenceChange,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.ui_persistence.receiving {
            preferences::patch::enqueue(change.settings_patch(), cx);
        }
    }

    /// Compare even the first save to this window's restored settings.
    /// Other windows may already have changed the defaults on disk.
    pub(super) fn remember_restored_layout(&mut self, size: Size<Pixels>, cx: &gpui::App) {
        self.ui_persistence.last_layout = self.layout_settings(size, cx);
    }

    fn layout_settings(&self, size: Size<Pixels>, cx: &gpui::App) -> LayoutSettings {
        let (change_tracking_height, untracked_height) =
            self.details_pane.read(cx).saved_status_section_heights();
        LayoutSettings {
            size: window_dimensions(size),
            sidebar_width: ui_scale::stored_design_units(Some(self.sidebar_width_design)),
            details_width: ui_scale::stored_design_units(Some(self.details_width_design)),
            sidebar_collapsed: self.sidebar_collapsed,
            change_tracking_height,
            untracked_height,
        }
    }

    pub(super) fn persist_layout(&mut self, cx: &mut gpui::Context<Self>) {
        let current = self.layout_settings(self.last_window_size, cx);
        let previous = std::mem::replace(&mut self.ui_persistence.last_layout, current);
        preferences::patch::enqueue(current.patch(previous), cx);
        let layout = self.workspace_layout(current, cx);
        crate::workspaces::update_window_environment(
            cx,
            self.window_handle.window_id(),
            layout,
            self.window_placement.clone(),
        );
    }

    pub(crate) fn current_workspace_layout(&self, cx: &gpui::App) -> session::WorkspaceLayout {
        self.workspace_layout(self.layout_settings(self.last_window_size, cx), cx)
    }

    fn workspace_layout(&self, layout: LayoutSettings, cx: &gpui::App) -> session::WorkspaceLayout {
        let mut dock = self.dock_layout.clone();
        dock.dock_mut(session::DockSide::Left).size = layout.sidebar_width;
        dock.dock_mut(session::DockSide::Right).size = layout.details_width;
        dock.dock_mut(session::DockSide::Bottom).size = ui_scale::stored_design_units(Some(
            self.ui_scale()
                .design_units_from_pixels(self.terminal_panel_height),
        ));
        let main = self.main_pane.read(cx);
        let history_split_height = ui_scale::stored_design_units(main.history_split_height());
        session::WorkspaceLayout {
            sidebar_width: layout.sidebar_width,
            details_width: layout.details_width,
            sidebar_collapsed: layout.sidebar_collapsed,
            change_tracking_height: layout.change_tracking_height,
            untracked_height: layout.untracked_height,
            diff_placement: Some(main.diff_placement(cx).key().to_string()),
            history_split_height,
            side_panels: self.repositories.side_panels.read(cx).layouts.clone(),
            external_diff_window: main.external_diff_placement().cloned(),
            dock: Some(dock),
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
        self.ui_persistence.resize_seq = self.ui_persistence.resize_seq.wrapping_add(1);
        let seq = self.ui_persistence.resize_seq;
        cx.spawn(
            async move |view: WeakEntity<GitCometView>, cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let size = view
                    .update(cx, |this, _cx| {
                        if this.ui_persistence.resize_seq != seq {
                            return None;
                        }
                        window_dimensions(this.last_window_size)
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

    /// Only layout is delayed. Save individual preference changes when the
    /// user makes them so a resize never writes a stale preference snapshot.
    pub(super) fn schedule_layout_persist(&mut self, cx: &mut gpui::Context<Self>) {
        #[cfg(test)]
        {
            self.ui_settings_persist_requests_for_test =
                self.ui_settings_persist_requests_for_test.wrapping_add(1);
        }
        self.ui_persistence.layout_seq = self.ui_persistence.layout_seq.wrapping_add(1);
        let seq = self.ui_persistence.layout_seq;

        cx.spawn(
            async move |view: WeakEntity<GitCometView>, cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let _ = view.update(cx, |this, cx| {
                    if this.ui_persistence.layout_seq == seq {
                        this.persist_layout(cx);
                    }
                });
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
