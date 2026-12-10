//! The diff in a window of its own, for the External window placement. The
//! window is open exactly while that placement is in effect.

use super::super::super::*;
use super::MainPaneView;

pub(super) struct ExternalDiff {
    main_window: gpui::AnyWindowHandle,
    window: Option<gpui::AnyWindowHandle>,
    pub(super) placement: Option<session::PortableWindowPlacement>,
    /// A window gate covers the app.
    blocked: bool,
}

impl ExternalDiff {
    pub(super) fn new(main_window: gpui::AnyWindowHandle) -> Self {
        Self {
            main_window,
            window: None,
            placement: None,
            blocked: false,
        }
    }
}

/// The window's content: the main window's own diff renderer.
struct ExternalDiffView {
    diff: Entity<DiffRenderer>,
}

impl Render for ExternalDiffView {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        crate::kit::window_chrome::window_frame(
            AppTheme::current(cx),
            window.window_decorations(),
            stable_cached_fill_view(self.diff.clone()),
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
                self.external.window = None;
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
            (true, Some(_)) | (false, None) => return,
        }
        cx.notify();
    }

    fn open_external_diff(&mut self, cx: &mut gpui::Context<Self>) {
        let diff = self.diff_renderer.clone();
        let pane = cx.weak_entity();
        self.external.window = crate::view::pop_out::open_window(
            self.external.main_window.window_id(),
            "Diff".into(),
            true,
            self.external.placement.as_ref(),
            Box::new(move |_, cx| cx.new(|_| ExternalDiffView { diff }).into()),
            // Deferred: closing the diff reaches the root view.
            Box::new(move |closed, cx| {
                cx.defer(move |cx| {
                    let _ = pane.update(cx, |pane, cx| pane.external_diff_closed(closed, cx));
                });
            }),
            cx,
        );
        if self.external.window.is_none() {
            // Never leave the diff with nowhere to draw.
            self.set_diff_placement(DiffPlacement::FullScreen, cx);
        }
    }

    /// The user closed the window: that closes the diff, as its × does.
    fn external_diff_closed(&mut self, closed: gpui::WindowId, cx: &mut gpui::Context<Self>) {
        if self.external.window.map(|window| window.window_id()) != Some(closed) {
            return;
        }
        self.external.window = None;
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

    #[cfg(test)]
    pub(in crate::view) fn external_diff_window(&self) -> Option<gpui::AnyWindowHandle> {
        self.external.window
    }

    pub(in crate::view) fn external_diff_placement(
        &self,
    ) -> Option<&session::PortableWindowPlacement> {
        self.external.placement.as_ref()
    }

    #[cfg(test)]
    pub(in crate::view) fn external_diff_blocked(&self) -> bool {
        self.external.blocked
    }
}
