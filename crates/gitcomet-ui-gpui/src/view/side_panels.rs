use super::GitCometView;
use super::extension_panels::{RepoKey, repo_key};
use super::repository_views::MainSlot;
use crate::ui_scale::{self, UiScale};
use geometry::Geometry;
use gitcomet_state::session::{SidePanelLayouts, SidePanelPlacement};
use gpui::{AnyElement, FocusHandle, Pixels, SharedString};
use std::rc::Rc;

mod geometry;
mod render;
pub(super) use render::PanelRow;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Owner {
    pub(super) repo: RepoKey,
    pub(super) slot: MainSlot,
}

pub(super) struct Panel {
    pub(super) feature: SharedString,
    pub(super) owner: Owner,
    pub(super) placement: SidePanelPlacement,
    pub(super) focus: FocusHandle,
    pub(super) mount: Rc<dyn Fn() -> AnyElement>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct PanelId(u64);

struct Resize {
    id: PanelId,
    start_x: Pixels,
    start_width: Pixels,
}

struct Frame {
    owner: Owner,
    space: Pixels,
    scale: u32,
    geometry: Geometry,
    resize: Option<Resize>,
}

pub(super) struct SidePanels {
    pub(super) layouts: SidePanelLayouts,
    open: Vec<(PanelId, Panel)>,
    next_id: u64,
    frame: Option<Frame>,
}

impl SidePanels {
    pub(super) fn new(layouts: SidePanelLayouts) -> Self {
        Self {
            layouts,
            open: Vec::new(),
            next_id: 0,
            frame: None,
        }
    }

    pub(super) fn restore(&mut self, layouts: SidePanelLayouts) {
        self.layouts = layouts;
        self.open.clear();
        self.frame = None;
    }

    pub(super) fn open(&mut self, panel: Panel) -> PanelId {
        self.next_id += 1;
        let id = PanelId(self.next_id);
        self.layouts
            .entry(panel.feature.to_string())
            .or_default()
            .placement = Some(panel.placement);
        self.frame = None;
        self.open.push((id, panel));
        id
    }

    pub(super) fn close(&mut self, id: PanelId) {
        self.open.retain(|(candidate, _)| *candidate != id);
        self.frame = None;
    }

    pub(super) fn find_feature(
        &self,
        feature: &str,
    ) -> Option<(PanelId, Owner, SidePanelPlacement)> {
        self.open
            .iter()
            .find(|(_, panel)| panel.feature == feature)
            .map(|(id, panel)| (*id, panel.owner, panel.placement))
    }

    pub(super) fn visible(
        &self,
        owner: Owner,
    ) -> impl DoubleEndedIterator<Item = (PanelId, &Panel)> {
        self.open
            .iter()
            .filter_map(move |(id, panel)| (panel.owner == owner).then_some((*id, panel)))
    }

    pub(super) fn edge_widths(&self, owner: Owner) -> (Pixels, Pixels) {
        let Some(frame) = self.frame.as_ref().filter(|frame| frame.owner == owner) else {
            return Default::default();
        };
        let mut widths = (Pixels::default(), Pixels::default());
        for ((_, panel), width) in self.visible(owner).zip(&frame.geometry.widths) {
            match panel.placement {
                SidePanelPlacement::LeftEdge => widths.0 += *width + frame.geometry.divider,
                SidePanelPlacement::RightEdge => widths.1 += *width + frame.geometry.divider,
                _ => {}
            }
        }
        widths
    }

    fn arrange(&mut self, owner: Owner, space: Pixels, scale: UiScale) {
        if self.frame.as_ref().is_some_and(|frame| {
            (frame.owner, frame.space, frame.scale) == (owner, space, scale.percent())
        }) {
            return;
        }
        let preferred: Vec<_> = self
            .visible(owner)
            .map(|(_, panel)| {
                self.layouts
                    .get(panel.feature.as_ref())
                    .and_then(|layout| layout.width(panel.placement))
            })
            .collect();
        self.frame = Some(Frame {
            owner,
            space,
            scale: scale.percent(),
            geometry: Geometry::new(space, scale, &preferred),
            resize: None,
        });
    }

    fn start_resize(&mut self, id: PanelId, x: Pixels) {
        let Some(frame) = &mut self.frame else { return };
        let Some(index) = self
            .open
            .iter()
            .filter(|(_, panel)| panel.owner == frame.owner)
            .position(|(key, _)| *key == id)
        else {
            return;
        };
        frame.resize = Some(Resize {
            id,
            start_x: x,
            start_width: frame.geometry.widths[index],
        });
    }

    fn drag(&mut self, id: PanelId, x: Pixels) -> bool {
        let Some(frame) = &mut self.frame else {
            return false;
        };
        let Some(resize) = frame.resize.as_ref().filter(|resize| resize.id == id) else {
            return false;
        };
        let Some((index, (_, panel))) = self
            .open
            .iter()
            .filter(|(_, panel)| panel.owner == frame.owner)
            .enumerate()
            .find(|(_, (key, _))| *key == id)
        else {
            return false;
        };
        let delta = if panel.placement.is_left() {
            x - resize.start_x
        } else {
            resize.start_x - x
        };
        if !frame.geometry.resize(index, resize.start_width + delta) {
            return false;
        }
        let scale = UiScale::from_percent(frame.scale);
        let width = scale.design_units_from_pixels(frame.geometry.widths[index]);
        if let Some(width) = ui_scale::stored_design_units(Some(width)) {
            self.layouts
                .entry(panel.feature.to_string())
                .or_default()
                .set_width(panel.placement, width);
        }
        true
    }

    fn finish_resize(&mut self, id: PanelId) -> bool {
        self.frame
            .as_mut()
            .and_then(|frame| frame.resize.take_if(|resize| resize.id == id))
            .is_some()
    }
}

impl GitCometView {
    pub(super) fn panel_owner(&self) -> Option<Owner> {
        Some(Owner {
            repo: repo_key(self.active_repo()?),
            slot: self.mounted_slot(),
        })
    }
}
