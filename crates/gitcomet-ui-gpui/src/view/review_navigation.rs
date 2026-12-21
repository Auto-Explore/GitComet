//! Focus transitions for reviewing a commit, its files, and a diff.
use super::*;
use crate::view::panes::main::MainPaneContent;
use crate::view::repository_views::MainSlot;
use gitcomet_state::session::SidePanelPlacement;

struct ReviewInput(std::cell::Cell<u64>);
gitcomet_ui_kit::global_state!(ReviewInput);

pub(super) fn track_input(cx: &mut App) -> u64 {
    if cx.try_read_global::<ReviewInput>().is_none() {
        gitcomet_ui_kit::globals::set(cx, ReviewInput(Default::default()));
        cx.intercept_keystrokes(|_, _, cx| cancel_focus(cx))
            .detach();
    }
    input_serial(cx)
}

pub(super) fn input_serial(cx: &App) -> u64 {
    cx.try_read_global::<ReviewInput>()
        .expect("ReviewInput global")
        .0
        .get()
}

pub(super) fn cancel_focus(cx: &App) {
    if let Some(serial) = cx.try_read_global::<ReviewInput>() {
        serial.0.set(serial.0.get().wrapping_add(1));
    }
}

#[derive(Clone, Copy)]
pub(in crate::view) enum ReviewNavigation {
    Files { from_graph: bool },
    Diff,
    Graph { close_diff: bool },
    WorkingCopy,
    Cycle(bool),
}

pub(in crate::view) fn defer(
    root: WeakEntity<GitCometView>,
    navigation: ReviewNavigation,
    window: &Window,
    cx: &mut App,
) {
    let handle = window.window_handle();
    cx.defer(move |cx| {
        let _ = handle.update(cx, |_, window, cx| {
            let _ = root.update(cx, |root, cx| root.navigate_review(navigation, window, cx));
        });
    });
}

impl GitCometView {
    /// The main slot's focus stops in drawn order: both panes in a split,
    /// else the one pane shown.
    fn mounted_main_focus(&self, cx: &App) -> Vec<FocusHandle> {
        match self.mounted_slot() {
            MainSlot::Document | MainSlot::View(_) => {
                return vec![self.repository_view_focus.clone()];
            }
            MainSlot::Overlay(_) => return vec![self.canvas_overlay_focus.clone()],
            MainSlot::History => {}
        }
        let main = self.main_pane.read(cx);
        let history = || {
            main.history_view
                .read(cx)
                .history_panel_focus_handle
                .clone()
        };
        let diff = || self.diff_renderer.read(cx).diff_panel_focus_handle.clone();
        match main.active_content(cx) {
            MainPaneContent::History => vec![history()],
            MainPaneContent::Diff => vec![diff()],
            MainPaneContent::Split
                if matches!(
                    self.diff_renderer.read(cx).effective_placement(),
                    DiffPlacement::Side(_)
                ) =>
            {
                vec![history()]
            }
            MainPaneContent::Split => {
                if self.diff_renderer.read(cx).effective_placement() == DiffPlacement::SplitAbove {
                    vec![diff(), history()]
                } else {
                    vec![history(), diff()]
                }
            }
            MainPaneContent::InteractiveRebase => Vec::new(),
        }
    }

    fn panel_focus_order(&self, window: &Window, cx: &App) -> Vec<FocusHandle> {
        let mut handles = Vec::new();
        let append = |handles: &mut Vec<FocusHandle>, placement: SidePanelPlacement| {
            let Some(owner) = self.panel_owner() else {
                return;
            };
            let focus = self
                .repositories
                .side_panels
                .read(cx)
                .visible(owner)
                .filter(|(_, panel)| panel.placement == placement)
                .map(|(_, panel)| panel.focus.clone());
            if placement.is_left() {
                handles.extend(focus);
            } else {
                handles.extend(focus.rev());
            }
        };
        append(&mut handles, SidePanelPlacement::LeftEdge);
        if !self.sidebar_collapsed {
            handles.push(self.sidebar_pane.read(cx).sidebar_focus.clone());
        }
        append(&mut handles, SidePanelPlacement::SplitLeft);
        handles.extend(self.mounted_main_focus(cx));
        append(&mut handles, SidePanelPlacement::SplitRight);
        if !self.details_collapsed {
            if self.active_details_view().is_none() {
                handles.extend(self.details_pane.read(cx).visible_review_focus_handles());
            } else if let Some(extensions) = &self.extension_window
                && let Some(pane) = extensions.diff_pane_for_keys(
                    |child| extensions.details_tab_focus.contains(child, window),
                    window,
                    cx,
                )
            {
                handles.push(pane.read(cx).diff_panel_focus_handle.clone());
            }
        }
        append(&mut handles, SidePanelPlacement::RightEdge);
        handles
    }

    /// Where focus lands with nowhere better to go: History when it is
    /// shown, else the main slot's first stop.
    fn main_fallback_focus(&self, cx: &App) -> Option<FocusHandle> {
        let stops = self.mounted_main_focus(cx);
        let main = self.main_pane.read(cx);
        let history = &main.history_view.read(cx).history_panel_focus_handle;
        stops
            .iter()
            .find(|stop| *stop == history)
            .or(stops.first())
            .cloned()
    }

    pub(in crate::view) fn preferred_main_focus(&self, cx: &App) -> Option<FocusHandle> {
        if self.mounted_slot() == MainSlot::History
            && matches!(
                self.main_pane.read(cx).active_content(cx),
                MainPaneContent::Diff | MainPaneContent::Split
            )
        {
            return Some(self.diff_renderer.read(cx).diff_panel_focus_handle.clone());
        }
        self.main_fallback_focus(cx)
    }

    pub(in crate::view) fn focus_after_external_diff(
        &self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.background_hovers_blocked(cx) {
            return;
        }
        if let Some(focus) = self.preferred_main_focus(cx) {
            window.focus(&focus, cx);
        }
    }

    pub(crate) fn defer_review_cycle(
        &self,
        backwards: bool,
        origin: gpui::AnyWindowHandle,
        cx: &mut gpui::Context<Self>,
    ) {
        let root = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = origin.update(cx, |_, window, cx| {
                let _ = root.update(cx, |root, cx| {
                    if origin == root.window_handle {
                        root.navigate_review(ReviewNavigation::Cycle(backwards), window, cx);
                    } else if root.external_diff_accepts_keys(window, cx) {
                        root.focus_diff_panel(window, cx);
                    }
                });
            });
        });
    }

    /// Reveal the log without moving focus away from the invoking pane.
    pub(in crate::view) fn show_review_graph(
        &mut self,
        close_diff: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        // History is already beside the diff unless the diff fills the pane.
        if self.diff_renderer.read(cx).effective_placement() == DiffPlacement::FullScreen {
            self.diff_renderer.update(cx, |pane, cx| {
                if let Some(repo_id) = pane.active_repo_id() {
                    pane.remember_review_position();
                    if close_diff {
                        pane.clear_diff_selection_or_exit(repo_id, cx);
                    } else {
                        pane.end_diff_engine_override_with_target();
                    }
                }
            });
        }
    }

    fn focus_review_graph(
        &mut self,
        close_diff: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.show_review_graph(close_diff, cx);
        let history = &self.main_pane.read(cx).history_view;
        let focus = history.read(cx).history_panel_focus_handle.clone();
        window.focus(&focus, cx);
    }

    /// Returns whether it ran: not while an overlay, a prompt or the terminal
    /// holds `window`'s keyboard.
    pub(in crate::view) fn navigate_review(
        &mut self,
        navigation: ReviewNavigation,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.view_mode != GitCometViewMode::Normal
            || self.background_hovers_blocked(cx)
            || self.focused_terminal_viewport(window, cx).is_some()
        {
            return false;
        }
        self.dismiss_hover_popovers(cx);
        match navigation {
            ReviewNavigation::Files { from_graph } => {
                let focused = self.details_pane.update(cx, |pane, cx| {
                    let focused = if from_graph {
                        pane.review_details_dismissed = false;
                        pane.focus_review_files(None, window, cx)
                    } else {
                        pane.restore_review_file_focus(window, cx)
                    };
                    cx.notify();
                    focused
                });
                if focused {
                    self.set_details_collapsed(false, cx);
                } else if !from_graph {
                    self.focus_review_graph(true, window, cx);
                } else if let Some(focus) = self.main_fallback_focus(cx) {
                    window.focus(&focus, cx);
                }
            }
            ReviewNavigation::Diff => {
                // The selected file may still be arriving from the store.
                // Its focus handle is stable across loading and loaded views.
                self.focus_diff_panel(window, cx);
            }
            ReviewNavigation::Graph { close_diff } => {
                self.focus_review_graph(close_diff, window, cx);
            }
            ReviewNavigation::WorkingCopy => {
                self.set_details_collapsed(false, cx);
                let focus = self.details_pane.update(cx, |pane, cx| {
                    pane.review_details_dismissed = true;
                    cx.notify();
                    pane.visible_review_focus_handles().into_iter().next()
                });
                if let Some(focus) = focus.or_else(|| self.main_fallback_focus(cx)) {
                    window.focus(&focus, cx);
                }
            }
            ReviewNavigation::Cycle(backwards) => {
                let handles = self.panel_focus_order(window, cx);
                let fallback = self.main_fallback_focus(cx);
                let current = handles
                    .iter()
                    .position(|focus| focus.contains_focused(window, cx));
                let next = match current {
                    Some(ix) if backwards => (ix + handles.len() - 1) % handles.len(),
                    Some(ix) => (ix + 1) % handles.len(),
                    None => fallback
                        .and_then(|focus| handles.iter().position(|stop| *stop == focus))
                        .unwrap_or(0),
                };
                if let Some(focus) = handles.get(next) {
                    let target = self.panel_owner().and_then(|owner| {
                        self.repositories
                            .side_panels
                            .read(cx)
                            .visible(owner)
                            .find(|(_, panel)| panel.focus == *focus)
                            .and_then(|(_, panel)| {
                                panel.focus_target.clone().or_else(|| {
                                    let pane = self.extension_window.as_ref()?.diff_pane_for_keys(
                                        |child| panel.focus.contains(child, window),
                                        window,
                                        cx,
                                    )?;
                                    Some(pane.read(cx).diff_panel_focus_handle.clone())
                                })
                            })
                    });
                    window.focus(target.as_ref().unwrap_or(focus), cx);
                }
            }
        }
        cx.notify();
        true
    }
}
