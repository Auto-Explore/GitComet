use crate::{ContributionId, HostError, ViewTarget};
pub use gitcomet_state::session::{SidePanelLayout, SidePanelPlacement};
use gitcomet_ui_kit::gpui::{AnyView, App, FocusHandle};
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SidePanelOwner {
    View(ViewTarget),
    CanvasOverlay(ContributionId),
}

#[non_exhaustive]
pub struct SidePanelRequest {
    pub feature: ContributionId,
    pub owner: SidePanelOwner,
    pub placement: SidePanelPlacement,
    pub view: AnyView,
    pub focus: Option<FocusHandle>,
}

impl SidePanelRequest {
    pub fn new(
        feature: ContributionId,
        owner: SidePanelOwner,
        placement: SidePanelPlacement,
        view: AnyView,
    ) -> Self {
        Self {
            feature,
            owner,
            placement,
            view,
            focus: None,
        }
    }

    pub fn with_focus(mut self, focus: FocusHandle) -> Self {
        self.focus = Some(focus);
        self
    }
}

#[doc(hidden)]
pub trait SidePanelImpl {
    fn placement(&self, cx: &App) -> Option<SidePanelPlacement>;
    fn move_to(&self, placement: SidePanelPlacement, cx: &mut App) -> Result<(), HostError>;
    fn close(&self, cx: &mut App);
}

#[derive(Clone)]
pub struct SidePanelHandle(Rc<dyn SidePanelImpl>);

impl SidePanelHandle {
    #[doc(hidden)]
    pub fn new(panel: Rc<dyn SidePanelImpl>) -> Self {
        Self(panel)
    }

    pub fn placement(&self, cx: &App) -> Option<SidePanelPlacement> {
        self.0.placement(cx)
    }

    pub fn move_to(&self, placement: SidePanelPlacement, cx: &mut App) -> Result<(), HostError> {
        self.0.move_to(placement, cx)
    }

    pub fn close(&self, cx: &mut App) {
        self.0.close(cx)
    }
}
