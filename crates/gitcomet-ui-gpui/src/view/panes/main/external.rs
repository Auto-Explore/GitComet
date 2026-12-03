//! The diff in a window of its own, for the External window placement. The
//! window is open exactly while that placement is in effect.

use super::super::super::*;
use super::MainPaneView;

pub(super) struct ExternalDiff {
    main_window: gpui::AnyWindowHandle,
    window: Option<gpui::AnyWindowHandle>,
    /// A window gate covers the app.
    blocked: bool,
}

impl ExternalDiff {
    pub(super) fn new(main_window: gpui::AnyWindowHandle) -> Self {
        Self {
            main_window,
            window: None,
            blocked: false,
        }
    }
}

/// The window's content: the main window's own diff renderer.
struct ExternalDiffView {
    diff: Entity<DiffRenderer>,
    root: WeakEntity<GitCometView>,
    main_window: gpui::AnyWindowHandle,
}

impl ExternalDiffView {
    /// From here the commit steps reach the main window; its other commands
    /// act on panes this window does not show.
    fn step_commit(
        &mut self,
        action: &crate::view::command_shortcuts::RunBuiltinCommand,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        use crate::view::commands::Command;
        if !matches!(
            Command::from_id(&action.id),
            Some(Command::PreviousCommit | Command::NextCommit)
        ) {
            return;
        }
        let (root, main_window, id) = (self.root.clone(), self.main_window, action.id.clone());
        cx.defer(move |cx| {
            let _ = main_window.update(cx, |_, window, cx| {
                let _ = root.update(cx, |root, cx| root.run_builtin_shortcut(&id, window, cx));
            });
        });
        cx.stop_propagation();
    }
}

impl Render for ExternalDiffView {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let content =
            crate::view::gitcomet_view_render::with_diff_actions(div().size_full(), &self.root)
                .on_action(cx.listener(Self::step_commit))
                .child(stable_cached_fill_view(self.diff.clone()));
        crate::kit::window_chrome::window_frame(
            AppTheme::current(cx),
            window.window_decorations(),
            content.into_any_element(),
            None,
            crate::ui_scale::UiScale::current(cx).percent(),
        )
    }
}

impl MainPaneView {
    fn external_diff_wanted(&self, cx: &App) -> bool {
        !self.external.blocked
            && self.diff_renderer.read(cx).effective_placement() == DiffPlacement::ExternalWindow
    }

    /// Opens or closes the window after the current update: a window cannot
    /// open during a draw, nor close from inside one of its own events.
    pub(super) fn schedule_external_diff_sync(&mut self, cx: &mut gpui::Context<Self>) {
        if self.external_diff_wanted(cx) == self.external.window.is_some() {
            return;
        }
        let pane = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = pane.update(cx, |pane, cx| pane.sync_external_diff(cx));
        });
    }

    fn sync_external_diff(&mut self, cx: &mut gpui::Context<Self>) {
        match (self.external_diff_wanted(cx), self.external.window) {
            (true, None) => self.open_external_diff(cx),
            (false, Some(window)) => {
                // Forgotten first, so its close reads as ours, not the user's.
                self.forget_external_diff_window(cx);
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
            (true, Some(_)) | (false, None) => return,
        }
        cx.notify();
    }

    fn open_external_diff(&mut self, cx: &mut gpui::Context<Self>) {
        let diff = self.diff_renderer.clone();
        let pane = cx.weak_entity();
        let (root, main_window) = (self.root_view.clone(), self.external.main_window);
        // The window takes the keyboard only from a main window that had it
        // in the diff, which leaves for History.
        let diff_focus = diff.read(cx).diff_panel_focus_handle.clone();
        let history_focus = self
            .history_view
            .read(cx)
            .history_panel_focus_handle
            .clone();
        let focus = main_window
            .update(cx, |_, window, cx| {
                let in_diff =
                    diff_focus.is_focused(window) || diff_focus.contains_focused(window, cx);
                if in_diff {
                    window.focus(&history_focus, cx);
                }
                in_diff
            })
            .unwrap_or(false);
        self.external.window = crate::view::pop_out::open_window(
            main_window.window_id(),
            "Diff".into(),
            focus,
            Box::new(move |window, cx| {
                // Ready for keys whenever the window is the active one.
                window.focus(&diff_focus, cx);
                cx.new(|_| ExternalDiffView {
                    diff,
                    root,
                    main_window,
                })
                .into()
            }),
            // Deferred: closing the diff reaches the root view.
            Box::new(move |closed, cx| {
                cx.defer(move |cx| {
                    let _ = pane.update(cx, |pane, cx| pane.external_diff_closed(closed, cx));
                });
            }),
            cx,
        );
        match self.external.window {
            Some(window) => crate::app::set_external_diff_window(
                window.window_id(),
                Some(main_window.window_id()),
                cx,
            ),
            // Never leave the diff with nowhere to draw.
            None => self.set_diff_placement(DiffPlacement::FullScreen, cx),
        }
    }

    fn forget_external_diff_window(&mut self, cx: &mut gpui::Context<Self>) {
        if let Some(window) = self.external.window.take() {
            crate::app::set_external_diff_window(window.window_id(), None, cx);
        }
    }

    /// The user closed the window: that closes the diff, as its × does.
    fn external_diff_closed(&mut self, closed: gpui::WindowId, cx: &mut gpui::Context<Self>) {
        if self.external.window.map(|window| window.window_id()) != Some(closed) {
            return;
        }
        self.forget_external_diff_window(cx);
        // A window closing with the main window closes nothing else.
        if !cx.windows().contains(&self.external.main_window) {
            return;
        }
        if let Some(repo_id) = self.active_repo_id() {
            self.diff_renderer.update(cx, |pane, cx| {
                pane.clear_status_multi_selection(repo_id, cx);
                pane.clear_diff_selection_or_exit(repo_id, cx)
            });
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

    pub(super) fn is_external_diff_window(&self, window: &Window) -> bool {
        self.external.window == Some(window.window_handle())
    }

    #[cfg(test)]
    pub(in crate::view) fn external_diff_blocked(&self) -> bool {
        self.external.blocked
    }
}
