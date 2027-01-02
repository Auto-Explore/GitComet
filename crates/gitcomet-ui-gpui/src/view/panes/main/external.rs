//! The diff in a window of its own, for the External window placement. The
//! window is open exactly while that placement is in effect.

use super::MainPaneView;
use crate::view::gitcomet_view_requests::{RootRequest, RootRequests};
use crate::view::{
    DiffPlacement, DiffRenderer, GitCometView, PopoverHost, TooltipHost, review_navigation,
    stable_overlay_view, tooltip,
};
use gitcomet_state::model::RepoId;
use gitcomet_state::session;
use gpui::prelude::*;
use gpui::{App, Entity, MouseDownEvent, MouseMoveEvent, WeakEntity, Window, div};

pub(super) struct ExternalDiff {
    main_window: gpui::AnyWindowHandle,
    window: Option<gpui::AnyWindowHandle>,
    /// The window was asked for and does not exist yet.
    opening: bool,
    pub(super) placement: Option<session::PortableWindowPlacement>,
    /// A window gate covers the app.
    blocked: bool,
    /// The diff whose window the user closed, by repository and target
    /// revision: it opens no window while the store clears it.
    closed: Option<(RepoId, u64)>,
}

impl ExternalDiff {
    pub(super) fn new(main_window: gpui::AnyWindowHandle) -> Self {
        Self {
            main_window,
            window: None,
            opening: false,
            placement: None,
            blocked: false,
            closed: None,
        }
    }
}

/// The window's content: the main window's own diff renderer.
struct ExternalDiffView {
    diff: Entity<DiffRenderer>,
    root: WeakEntity<GitCometView>,
    tooltip: Entity<TooltipHost>,
    popover: Option<Entity<PopoverHost>>,
}

impl GitCometView {
    /// Activate either end of the file list ↔ external diff transition.
    pub(in crate::view) fn activate_review_window(
        window: &Window,
        source: gpui::AnyWindowHandle,
        cx: &mut App,
    ) {
        review_navigation::cancel_focus(cx);
        #[cfg(target_os = "linux")]
        crate::view::wslg::focus(source, window.window_handle(), cx);
        #[cfg(not(target_os = "linux"))]
        let _ = source;
        window.activate_window();
    }

    pub(in crate::view) fn external_diff_menu_open(window: &Window, cx: &App) -> bool {
        crate::view::pop_out::content::<ExternalDiffView>(window, cx)
            .is_some_and(|view| view.read(cx).menu_open(cx))
    }

    pub(in crate::view) fn diff_popover_host(
        &self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Entity<PopoverHost> {
        let Some(view) = crate::view::pop_out::content::<ExternalDiffView>(window, cx) else {
            return self.popover_host.clone();
        };
        view.update(cx, |view, cx| {
            let editor_available = self.popover_host.read(cx).extension_editor_available;
            let host = view.popover.get_or_insert_with(|| {
                let init = self
                    .popover_host
                    .read(cx)
                    .diff_window_init(view.tooltip.downgrade());
                cx.notify();
                cx.new(|cx| {
                    PopoverHost::new(self.store.clone(), self.ui_model.clone(), init, window, cx)
                })
            });
            host.update(cx, |host, _| {
                host.extension_editor_available = editor_available
            });
            host.clone()
        })
    }
}

impl ExternalDiffView {
    fn new(
        diff: Entity<DiffRenderer>,
        root: Entity<GitCometView>,
        owner: WeakEntity<MainPaneView>,
        preview: Option<gpui::FocusHandle>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let focus = diff.read(cx).diff_panel_focus_handle.clone();
        window.focus(&focus, cx);
        let main_tooltip = root.read(cx).tooltip_host.downgrade();
        let tooltip = cx.new(|_| TooltipHost::default());
        diff.update(cx, |pane, cx| {
            pane.use_tooltip_host(tooltip.downgrade(), cx)
        });
        let main = root.read(cx).window_handle;
        cx.observe_window_activation(window, move |view, window, cx| {
            if window.is_window_active() {
                crate::app::mark_gitcomet_window_focused(cx, main.window_id());
                #[cfg(target_os = "macos")]
                cx.defer(crate::app::refresh_macos_app_menus);
                if window.focused(cx).is_none() && !view.menu_open(cx) {
                    let focus = view.diff.read(cx).diff_panel_focus_handle.clone();
                    window.focus(&focus, cx);
                }
                return;
            }
            crate::press_gesture::clear_pointer_press(window, cx);
            if let Some(host) = &view.popover {
                host.update(cx, |host, cx| host.dismiss_context_menu(cx));
            }
            view.diff.update(cx, |pane, cx| {
                if pane.effective_placement() == DiffPlacement::ExternalWindow {
                    pane.flush_file_editor_buffer(cx);
                }
            });
            crate::window_focus::reset_on_deactivation(window, cx);
        })
        .detach();
        cx.observe_window_bounds(window, move |_, window, cx| {
            let _ = owner.update(cx, |pane, cx| pane.save_external_diff_bounds(window, cx));
        })
        .detach();
        cx.on_release(move |view: &mut Self, cx| {
            if let Some(host) = view.popover.take().filter(|host| host.read(cx).is_open()) {
                host.update(cx, |host, cx| host.close_popover(cx));
            }
            view.diff.update(cx, |diff, cx| {
                if diff.tooltip_host == view.tooltip.downgrade() {
                    diff.use_tooltip_host(main_tooltip, cx);
                }
            });
        })
        .detach();
        if let Some(focus) = preview {
            Self::watch_preview(main, focus, window, cx);
        }
        Self {
            diff,
            root: root.downgrade(),
            tooltip,
            popover: None,
        }
    }

    fn watch_preview(
        main: gpui::AnyWindowHandle,
        focus: gpui::FocusHandle,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let input = review_navigation::track_input(cx);
        let source = window.window_handle();
        let preview_until = cx.background_executor().now() + std::time::Duration::from_secs(1);
        let restore = move |cx: &mut App| {
            cx.spawn(async move |cx| {
                let _ = main.update(cx, |_, window, cx| {
                    if cx.background_executor().now() < preview_until
                        && review_navigation::input_serial(cx) == input
                        && cx.active_window() == Some(source)
                    {
                        window.focus(&focus, cx);
                        GitCometView::activate_review_window(window, source, cx);
                    }
                });
            })
            .detach();
        };
        if window.is_window_active() {
            restore(cx);
        } else {
            let mut pending = Some(restore);
            cx.observe_window_activation(window, move |_, window, cx| {
                if window.is_window_active()
                    && let Some(restore) = pending.take()
                {
                    restore(cx);
                }
            })
            .detach();
        }
    }

    fn menu_open(&self, cx: &App) -> bool {
        self.popover
            .as_ref()
            .is_some_and(|host| host.read(cx).is_open())
    }
}

impl Render for ExternalDiffView {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let root = self.root.clone();
        let content =
            crate::view::gitcomet_view_render::with_diff_actions(div().size_full(), &self.root)
                .on_action(
                    move |action: &crate::view::command_shortcuts::RunBuiltinCommand,
                          window,
                          cx| {
                        let _ = root.update(cx, |root, cx| {
                            root.run_builtin_shortcut(&action.id, window, cx)
                        });
                    },
                )
                .capture_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    review_navigation::cancel_focus(cx);
                    tooltip::dismiss_tooltips_on_mouse_down(cx);
                    this.tooltip.update(cx, |host, cx| host.clear_tooltip(cx));
                }))
                .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                    this.tooltip
                        .update(cx, |host, cx| host.on_mouse_moved(event.position, cx));
                }))
                .child(DiffRenderer::measured_view(self.diff.clone()));
        let overlays = div()
            .absolute()
            .inset_0()
            .children(self.popover.clone().map(stable_overlay_view))
            .child(stable_overlay_view(self.tooltip.clone()));
        div()
            .relative()
            .size_full()
            .child(content)
            .child(gpui::deferred(overlays))
    }
}

impl MainPaneView {
    fn external_diff_wanted(&self, cx: &App) -> bool {
        !self.external.blocked
            && self
                .external
                .closed
                .is_none_or(|closed| self.shown_diff_rev() != Some(closed))
            && self.diff_renderer.read(cx).effective_placement() == DiffPlacement::ExternalWindow
    }

    fn shown_diff_rev(&self) -> Option<(RepoId, u64)> {
        self.active_repo()
            .map(|repo| (repo.id, repo.diff_state.diff_target_rev))
    }

    /// Opens or closes the window after the current update: a window cannot
    /// open during a draw, nor close from inside one of its own events.
    pub(super) fn schedule_external_diff_sync(&mut self, cx: &mut gpui::Context<Self>) {
        let has_window = self.external.window.is_some() || self.external.opening;
        if self.external_diff_wanted(cx) == has_window {
            return;
        }
        let pane = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = pane.update(cx, |pane, cx| pane.sync_external_diff(cx));
        });
    }

    fn sync_external_diff(&mut self, cx: &mut gpui::Context<Self>) {
        if self.external.opening {
            // Synced again once it is open.
            return;
        }
        match (self.external_diff_wanted(cx), self.external.window) {
            (true, None) => self.open_external_diff(cx),
            (false, Some(window)) => {
                let return_focus = !self.external.blocked && cx.active_window() == Some(window);
                // Forgotten first, so its close reads as ours, not the user's.
                self.external.window = None;
                let _ = window.update(cx, |_, window, _| window.remove_window());
                if return_focus {
                    self.return_focus_to_main(true, cx);
                }
            }
            (true, Some(_)) | (false, None) => return,
        }
        cx.notify();
    }

    fn open_external_diff(&mut self, cx: &mut gpui::Context<Self>) {
        let diff = self.diff_renderer.clone();
        let pane = cx.weak_entity();
        let owner = pane.clone();
        let opener = pane.clone();
        let main_window = self.external.main_window;
        let Some(root) = self.root_view.upgrade() else {
            return;
        };
        // The window takes the keyboard only from a main window that had it
        // in the diff, which leaves for History.
        let diff_focus = diff.read(cx).diff_panel_focus_handle.clone();
        let history_focus = self
            .history_view
            .read(cx)
            .history_panel_focus_handle
            .clone();
        let Ok((focus, preview)) = main_window.update(cx, |_, window, cx| {
            let in_diff = diff_focus.is_focused(window) || diff_focus.contains_focused(window, cx);
            if in_diff {
                window.focus(&history_focus, cx);
            }
            let active = cx.active_window() == Some(main_window);
            let preview = if active && !in_diff {
                root.read(cx)
                    .details_pane
                    .read(cx)
                    .visible_review_focus_handles()
                    .into_iter()
                    .find(|focus| focus.is_focused(window))
            } else {
                None
            };
            (in_diff && active, preview)
        }) else {
            return;
        };
        self.external.opening = true;
        crate::view::pop_out::open_window(
            main_window.window_id(),
            "Diff".into(),
            focus,
            self.external.placement.as_ref(),
            Box::new(move |window, cx| {
                cx.new(|cx| ExternalDiffView::new(diff, root, owner, preview, window, cx))
                    .into()
            }),
            // Deferred: closing the diff reaches the root view.
            Box::new(move |closed, closed_while_active, cx| {
                crate::app::set_external_diff_window(closed, None, cx);
                cx.defer(move |cx| {
                    let _ = pane.update(cx, |pane, cx| {
                        pane.external_diff_closed(closed, closed_while_active, cx)
                    });
                });
            }),
            move |window, cx| {
                if let Some(window) = window {
                    crate::app::set_external_diff_window(
                        window.window_id(),
                        Some(main_window.window_id()),
                        cx,
                    );
                }
                let _ = opener.update(cx, |pane, cx| pane.external_diff_opened(window, cx));
            },
            cx,
        );
    }

    fn external_diff_opened(
        &mut self,
        window: Option<gpui::AnyWindowHandle>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.external.opening = false;
        self.external.window = window;
        cx.notify();
        let Some(window) = window else {
            // Never leave the diff with nowhere to draw.
            self.set_diff_placement(DiffPlacement::FullScreen, cx);
            return;
        };
        if self
            .external
            .placement
            .as_ref()
            .is_none_or(|saved| saved.normal_frame.is_none())
            && let Ok(initial) = window.update(cx, |_, window, cx| {
                crate::app::capture_window_placement(window, cx, self.external.placement.as_ref())
            })
        {
            self.record_external_diff_placement(initial, cx);
        }
        // The diff it was opened for may be gone by now.
        self.sync_external_diff(cx);
    }

    fn save_external_diff_bounds(&mut self, window: &Window, cx: &mut gpui::Context<Self>) {
        if !self.is_external_diff_window(window) {
            return;
        }
        let placement =
            crate::app::capture_window_placement(window, cx, self.external.placement.as_ref());
        self.record_external_diff_placement(placement, cx);
    }

    fn record_external_diff_placement(
        &mut self,
        placement: session::PortableWindowPlacement,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.external.placement.as_ref() == Some(&placement) {
            return;
        }
        self.external.placement = Some(placement.clone());
        crate::workspaces::record_window_placement(
            cx,
            self.external.main_window.window_id(),
            crate::workspaces::WorkspaceWindow::ExternalDiff,
            placement,
        );
        self.root_view
            .request(RootRequest::ScheduleWorkspacePersist, None, cx);
    }

    fn return_focus_to_main(&self, activate: bool, cx: &mut gpui::Context<Self>) {
        let owner = self.external.main_window;
        let root = self.root_view.clone();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, window, cx| {
                if activate {
                    window.activate_window();
                }
                if activate || window.focused(cx).is_none() {
                    let _ = root.update(cx, |root, cx| root.focus_after_external_diff(window, cx));
                }
            });
        });
    }

    /// The user closed the window: that closes the diff, as its × does.
    fn external_diff_closed(
        &mut self,
        closed: gpui::WindowId,
        closed_while_active: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.external.window.map(|window| window.window_id()) != Some(closed) {
            return;
        }
        self.external.window = None;
        // A window closing with the main window closes nothing else.
        if !cx.windows().contains(&self.external.main_window) {
            return;
        }
        // The diff still shows until the store clears it, and a renderer
        // notify before then would open a new window for it.
        self.external.closed = self.shown_diff_rev();
        if let Some(repo_id) = self.active_repo_id() {
            self.diff_renderer.update(cx, |pane, cx| {
                pane.clear_status_multi_selection(repo_id, cx);
                pane.clear_diff_selection_or_exit(repo_id, cx)
            });
        }
        let active = cx.active_window();
        let owner_active = active == Some(self.external.main_window);
        let return_focus = active.is_some_and(|window| window.window_id() == closed)
            || (closed_while_active && (active.is_none() || owner_active));
        if return_focus || owner_active {
            self.return_focus_to_main(return_focus, cx);
        }
        cx.notify();
    }

    pub(in crate::view) fn set_external_diff_blocked(
        &mut self,
        blocked: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.external.blocked = blocked;
        self.schedule_external_diff_sync(cx);
    }

    pub(in crate::view) fn external_diff_window(&self) -> Option<gpui::AnyWindowHandle> {
        self.external.window
    }

    pub(in crate::view) fn external_diff_placement(
        &self,
    ) -> Option<&session::PortableWindowPlacement> {
        self.external.placement.as_ref()
    }

    pub(super) fn is_external_diff_window(&self, window: &Window) -> bool {
        self.external.window == Some(window.window_handle())
    }

    #[cfg(test)]
    pub(in crate::view) fn external_diff_blocked(&self) -> bool {
        self.external.blocked
    }

    /// As in a workspace that never saved the window's frame.
    #[cfg(test)]
    pub(in crate::view) fn forget_external_diff_placement_for_test(&mut self) {
        self.external.placement = None;
    }
}
