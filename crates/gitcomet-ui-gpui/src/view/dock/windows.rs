//! Panels in a window of their own ("Open in New Window"). While a panel is
//! popped out its dock leaves it out; closing the window puts it back.

use super::hosts::ChangeSectionsView;
use super::*;
use gpui::AnyWindowHandle;

/// A popped-out panel's window and the view it shows.
pub(in crate::view) struct PoppedOutPanel {
    pub(in crate::view) window: AnyWindowHandle,
    /// Panes made for the window, kept alive while it is open.
    content: PopOutContent,
}

/// What a popped-out window draws.
enum PopOutContent {
    /// A sidebar pane of its own: the window themes it and counts its data
    /// request with the docked panes'.
    Sidebar {
        pane: Entity<SidebarPaneView>,
        _header_changed: gpui::Subscription,
    },
    Other(gpui::AnyView),
}

impl PopOutContent {
    fn view(&self) -> gpui::AnyView {
        match self {
            Self::Sidebar { pane, .. } => pane.clone().into(),
            Self::Other(view) => view.clone(),
        }
    }
}

impl PoppedOutPanel {
    pub(in crate::view) fn sidebar_pane_ref(&self) -> Option<&Entity<SidebarPaneView>> {
        match &self.content {
            PopOutContent::Sidebar { pane, .. } => Some(pane),
            PopOutContent::Other(_) => None,
        }
    }

    pub(in crate::view) fn sidebar_pane(&self) -> Option<Entity<SidebarPaneView>> {
        self.sidebar_pane_ref().cloned()
    }
}

impl GitCometView {
    pub(in crate::view) fn is_dock_panel_popped_out(&self, panel: &PanelId) -> bool {
        self.dock_popped_out.contains_key(panel)
    }

    /// Opens `panel` in a window of its own, or brings that window forward.
    pub(in crate::view) fn pop_out_dock_panel(
        &mut self,
        panel: &PanelId,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(popped) = self.dock_popped_out.get(panel) {
            if popped
                .window
                .update(cx, |_, window, _| window.activate())
                .is_ok()
            {
                return;
            }
            // The window went without telling us: forget it and open anew.
            self.return_popped_out_panel(panel, cx);
        }
        let Some(content) = self.pop_out_content(panel, cx) else {
            return;
        };
        let main = self.window_handle.window_id();
        let title = panel_title(&self.dock_layout, panel);
        let panel = panel.clone();
        let root = cx.entity().downgrade();
        // Deferred: a window draws as it opens, and a sidebar pane reads this
        // view to draw, which it cannot do during this view's update.
        cx.defer(move |cx| {
            let closed_panel = panel.clone();
            let closed_root = root.clone();
            let view = content.view();
            let Some(window) = crate::view::pop_out::open_window(
                main,
                title,
                true,
                None,
                Box::new(move |_, _| view),
                // Deferred: the main window may be what closes this one.
                Box::new(move |_, _, cx| {
                    cx.defer(move |cx| {
                        let _ = closed_root.update(cx, |root, cx| {
                            root.return_popped_out_panel(&closed_panel, cx)
                        });
                    });
                }),
                cx,
            ) else {
                return;
            };
            let _ = root.update(cx, |root, cx| {
                root.dock_popped_out
                    .insert(panel, PoppedOutPanel { window, content });
                cx.notify();
            });
        });
    }

    /// The window closed: the panel goes back to its dock.
    fn return_popped_out_panel(&mut self, panel: &PanelId, cx: &mut gpui::Context<Self>) {
        let Some(popped) = self.dock_popped_out.remove(panel) else {
            return;
        };
        self.update_dock_layout(|layout| layout.show_panel(panel), cx);
        if popped.sidebar_pane_ref().is_some() {
            self.dispatch_sidebar_data_request(cx);
        }
        cx.notify();
    }

    fn pop_out_content(
        &mut self,
        panel: &PanelId,
        cx: &mut gpui::Context<Self>,
    ) -> Option<PopOutContent> {
        let kind = PanelKind::of(panel);
        if kind.is_sidebar() {
            let tabs = panes::SidebarTabSet::from_panels([panel.as_str()]);
            let config = self.sidebar_tabs_config(tabs, false);
            // Its own pane, so the window does not share one with the dock.
            let (pane, header_changed) = self.new_dock_sidebar_pane(cx);
            self.configure_dock_sidebar_pane(&pane, config, cx);
            return Some(PopOutContent::Sidebar {
                pane,
                _header_changed: header_changed,
            });
        }
        match kind {
            PanelKind::Changes => {
                let sections = self.change_sections_in(panel);
                let details = self.details_pane.clone();
                let view = cx.new(|cx| ChangeSectionsView::new(details, sections, cx));
                Some(PopOutContent::Other(view.into()))
            }
            PanelKind::Reflog => Some(PopOutContent::Other(self.reflog_pane.clone().into())),
            _ => None,
        }
    }
}
