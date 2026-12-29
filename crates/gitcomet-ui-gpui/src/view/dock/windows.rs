//! Panels in a window of their own ("Open in New Window"). While a panel is
//! popped out its dock leaves it out; closing the window puts it back.

use super::hosts::ChangeSectionsView;
use super::render::stack_sections;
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
    Sections(PopOutSections),
    Other(gpui::AnyView),
}

impl PopOutContent {
    fn view(&self) -> gpui::AnyView {
        match self {
            Self::Sections(sections) => sections.view.clone().into(),
            Self::Other(view) => view.clone(),
        }
    }
}

/// A sidebar tab, or a panel with sections, in a window of its own.
struct PopOutSections {
    view: Entity<PopOutSectionsView>,
    /// A sidebar pane of its own: the main window themes it and counts its
    /// data request with the docked panes'.
    sidebar: Option<(Entity<SidebarPaneView>, gpui::Subscription)>,
}

/// Draws a popped-out panel as its dock does: what the sidebar pane lists
/// above the change sections.
struct PopOutSectionsView {
    sidebar: Option<Entity<SidebarPaneView>>,
    changes: Option<Entity<ChangeSectionsView>>,
}

impl Render for PopOutSectionsView {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let sidebar = self.sidebar.clone().map(stable_cached_fill_view);
        let changes = self.changes.clone().map(stable_cached_fill_view);
        match (sidebar, changes) {
            (Some(sidebar), Some(changes)) => {
                stack_sections(AppTheme::current(cx), sidebar, changes)
            }
            (sidebar, changes) => div()
                .size_full()
                .children(sidebar)
                .children(changes)
                .into_any_element(),
        }
    }
}

impl PoppedOutPanel {
    pub(in crate::view) fn sidebar_pane_ref(&self) -> Option<&Entity<SidebarPaneView>> {
        match &self.content {
            PopOutContent::Sections(sections) => sections.sidebar.as_ref().map(|(pane, _)| pane),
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
                // Its pane may be the only one that lists a section.
                root.dispatch_sidebar_data_request(cx);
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
        if kind.is_sidebar() || kind == PanelKind::Changes {
            let mut sections = PopOutSections {
                view: cx.new(|_| PopOutSectionsView {
                    sidebar: None,
                    changes: None,
                }),
                sidebar: None,
            };
            self.place_popped_out_sections(panel, &mut sections, cx);
            return Some(PopOutContent::Sections(sections));
        }
        (kind == PanelKind::Reflog).then(|| PopOutContent::Other(self.reflog_pane.clone().into()))
    }

    /// Gives every popped-out panel the sections the layout has in it now.
    pub(super) fn sync_popped_out_sections(&mut self, cx: &mut gpui::Context<Self>) {
        let mut popped_out = std::mem::take(&mut self.dock_popped_out);
        for (panel, popped) in &mut popped_out {
            if let PopOutContent::Sections(sections) = &mut popped.content {
                self.place_popped_out_sections(panel, sections, cx);
            }
        }
        self.dock_popped_out = popped_out;
    }

    fn place_popped_out_sections(
        &mut self,
        panel: &PanelId,
        sections: &mut PopOutSections,
        cx: &mut gpui::Context<Self>,
    ) {
        let sidebar_tab = PanelKind::of(panel).is_sidebar();
        let config = if sidebar_tab {
            let tabs = panes::SidebarTabSet::from_panels([panel.as_str()]);
            Some(self.sidebar_tabs_config(tabs, false))
        } else {
            let references = self.reference_sections_in(panel);
            (!references.is_empty())
                .then(|| panes::SidebarDockConfig::sections_host(references.into()))
        };
        match config {
            Some(config) => {
                // Its own pane, so the window does not share one with the dock.
                let (pane, _) = sections
                    .sidebar
                    .get_or_insert_with(|| self.new_dock_sidebar_pane(cx));
                self.configure_dock_sidebar_pane(pane, config, cx);
            }
            None => sections.sidebar = None,
        }
        let sidebar = sections.sidebar.as_ref().map(|(pane, _)| pane.clone());
        let changes = self.change_sections_in(panel);
        let changes = (!sidebar_tab || !changes.is_empty()).then_some(changes);
        let details = self.details_pane.clone();
        sections.view.update(cx, |view, cx| {
            view.sidebar = sidebar;
            match (changes, &view.changes) {
                (Some(changes), Some(shown)) => {
                    shown.update(cx, |shown, cx| shown.set_sections(changes, cx));
                }
                (Some(changes), None) => {
                    view.changes = Some(cx.new(|cx| ChangeSectionsView::new(details, changes, cx)));
                }
                (None, _) => view.changes = None,
            }
            cx.notify();
        });
    }
}
