use super::{FakeWindowHost, HostRequest, WindowHostImpl};
use crate::{
    ContributionId, HostError, RepositoryHandle, SidePanelHandle, SidePanelOwner,
    SidePanelPlacement, SidePanelRequest, ViewTarget, side_panels::SidePanelImpl,
};
use gitcomet_ui_kit::gpui::{AnyView, App, AsEntityId as _};
use std::cell::Cell;
use std::rc::{Rc, Weak};

pub(super) struct Panel {
    window: Weak<FakeWindowHost>,
    pub(super) repository: RepositoryHandle,
    pub(super) owner: SidePanelOwner,
    feature: ContributionId,
    view: AnyView,
    placement: Cell<SidePanelPlacement>,
}

struct Handle(Weak<Panel>);

impl FakeWindowHost {
    pub(super) fn add_panel(
        &self,
        repository: &RepositoryHandle,
        request: SidePanelRequest,
    ) -> Result<SidePanelHandle, HostError> {
        match &request.owner {
            SidePanelOwner::View(ViewTarget::History) => {}
            SidePanelOwner::View(ViewTarget::Extension(id)) => {
                if !self.places.borrow().registered.contains_key(id) {
                    return Err(HostError::Unsupported);
                }
            }
            SidePanelOwner::CanvasOverlay(id) => self.check_overlay(id)?,
        }
        let mut open = self.side_panels.borrow_mut();
        if open.iter().any(|panel| {
            &panel.repository == repository
                && panel.owner == request.owner
                && (panel.feature == request.feature
                    || panel.view.entity_id() == request.view.entity_id())
        }) {
            return Err(HostError::InvalidRequest(
                "the panel is already open".into(),
            ));
        }
        let panel = Rc::new(Panel {
            window: self.weak.clone(),
            repository: repository.clone(),
            feature: request.feature,
            owner: request.owner,
            view: request.view,
            placement: Cell::new(request.placement),
        });
        self.side_panel_layouts
            .borrow_mut()
            .entry(panel.feature.clone())
            .or_default()
            .placement = Some(request.placement);
        self.record(HostRequest::OpenSidePanel {
            repository: repository.clone(),
            feature: panel.feature.clone(),
            owner: panel.owner.clone(),
            placement: request.placement,
        });
        let handle = Handle(Rc::downgrade(&panel));
        open.push(panel);
        Ok(SidePanelHandle::new(Rc::new(handle)))
    }
}

impl Handle {
    fn live(&self, cx: &App) -> Option<(Rc<Panel>, Rc<FakeWindowHost>)> {
        let panel = self.0.upgrade()?;
        let host = panel.window.upgrade()?;
        host.is_open(cx).then_some((panel, host))
    }
}

impl SidePanelImpl for Handle {
    fn placement(&self, cx: &App) -> Option<SidePanelPlacement> {
        Some(self.live(cx)?.0.placement.get())
    }

    fn move_to(&self, placement: SidePanelPlacement, cx: &mut App) -> Result<(), HostError> {
        let (panel, host) = self.live(cx).ok_or(HostError::PanelClosed)?;
        if panel.placement.replace(placement) != placement {
            host.side_panel_layouts
                .borrow_mut()
                .entry(panel.feature.clone())
                .or_default()
                .placement = Some(placement);
            host.record(HostRequest::MoveSidePanel {
                repository: panel.repository.clone(),
                feature: panel.feature.clone(),
                placement,
            });
        }
        Ok(())
    }

    fn close(&self, cx: &mut App) {
        if let Some((panel, host)) = self.live(cx) {
            host.side_panels
                .borrow_mut()
                .retain(|other| !Rc::ptr_eq(other, &panel));
            host.record(HostRequest::CloseSidePanel {
                repository: panel.repository.clone(),
                feature: panel.feature.clone(),
            });
        }
    }
}

#[cfg(test)]
mod tests;
