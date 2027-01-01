use super::ChangesView;
use crate::review::{REVIEW_LOG_PANEL, ReviewLog, extension_id};
use gitcomet_extension_api::{
    ContributionId, HostedAction, HostedMenuItem, SidePanelHandle, SidePanelOwner,
    SidePanelPlacement, SidePanelRequest, ViewTarget,
};
use gitcomet_ui_kit::gpui::{App, Context, Pixels, Point, context::AppContextEntity};

#[derive(Clone, Copy)]
pub(super) enum Feature {
    Diff,
    ReviewLog,
}

impl Feature {
    fn id(self) -> ContributionId {
        let local = match self {
            Self::Diff => "current-diff",
            Self::ReviewLog => REVIEW_LOG_PANEL,
        };
        extension_id().contribution(local).unwrap()
    }

    fn panel(self, view: &mut ChangesView) -> &mut Option<SidePanelHandle> {
        match self {
            Self::Diff => &mut view.diff_panel,
            Self::ReviewLog => &mut view.log_panel,
        }
    }
}

impl ChangesView {
    pub(super) fn diff_is_docked(&self, cx: &App) -> bool {
        self.diff_panel
            .as_ref()
            .and_then(|panel| panel.placement(cx))
            .is_some()
    }

    pub(super) fn close_empty_side_diff(&mut self, cx: &mut Context<Self>) {
        if self.diff_is_docked(cx)
            && self
                .current
                .as_ref()
                .is_some_and(|pane| pane.target(cx).is_none())
        {
            self.current = None;
            self.current_path = None;
            self.notes.clear();
            self.discussions.clear();
            self.position_panel(Feature::Diff, None, cx);
        }
    }

    pub(super) fn position_menu(
        &mut self,
        feature: Feature,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let current = feature
            .panel(self)
            .as_ref()
            .and_then(|panel| panel.placement(cx));
        let item = |label, placement| {
            let view = cx.weak_entity();
            HostedMenuItem::action(HostedAction::new(label, move |cx| {
                let _ = view.update(cx, |view, cx| view.position_panel(feature, placement, cx));
            }))
        };
        let mut items = Vec::new();
        if current.is_some() {
            let label = match feature {
                Feature::Diff => "Return to canvas",
                Feature::ReviewLog => "Close review log",
            };
            items.push(item(label, None));
        } else if let Ok(layout) = self.context.window.side_panel_layout(&feature.id(), cx)
            && let Some(last) = layout.placement
        {
            items.push(item("Last position", Some(last)));
        }
        for (label, placement) in [
            ("Split left", SidePanelPlacement::SplitLeft),
            ("Split right", SidePanelPlacement::SplitRight),
            ("Left edge", SidePanelPlacement::LeftEdge),
            ("Right edge", SidePanelPlacement::RightEdge),
        ] {
            let action = item(label, Some(placement));
            items.push(if current == Some(placement) {
                action
                    .disabled(true)
                    .with_tooltip("The panel is already in this position.")
            } else {
                action
            });
        }
        let _ = self.context.window.open_menu(at, items, cx);
    }

    fn position_panel(
        &mut self,
        feature: Feature,
        placement: Option<SidePanelPlacement>,
        cx: &mut Context<Self>,
    ) {
        let Some(placement) = placement else {
            if let Some(panel) = feature.panel(self).take() {
                panel.close(cx);
                cx.notify();
            }
            return;
        };
        if let Some(panel) = feature.panel(self)
            && panel.move_to(placement, cx).is_ok()
        {
            return;
        }
        let view = match feature {
            Feature::Diff => {
                let Some(diff) = self.current.as_ref().filter(|_| self.popped.is_none()) else {
                    return;
                };
                diff.view()
            }
            Feature::ReviewLog => cx.new(|cx| ReviewLog::new(self.context.clone(), cx)).into(),
        };
        let owner = SidePanelOwner::View(ViewTarget::Extension(
            extension_id().contribution("changes").unwrap(),
        ));
        let request = SidePanelRequest::new(feature.id(), owner, placement, view);
        *feature.panel(self) = self
            .context
            .window
            .open_side_panel(&self.context.repository, request, cx)
            .ok();
        cx.notify();
    }
}
