use super::{HostWindow, handle_key, registry};
use crate::view::repository_views::MainSlot;
use crate::view::side_panels::{Owner, Panel, PanelId, SidePanels};
use gitcomet_core::identity::WindowKind;
use gitcomet_extension_api::{
    HostError, RepositoryHandle, SidePanelHandle, SidePanelOwner, SidePanelPlacement,
    SidePanelRequest, ViewTarget, side_panels::SidePanelImpl,
};
use gpui::prelude::*;
use gpui::{App, Entity, div};
use std::rc::{Rc, Weak};

struct Handle {
    id: PanelId,
    host: Weak<HostWindow>,
}

impl Handle {
    fn panels(&self) -> Option<Entity<SidePanels>> {
        self.host.upgrade()?.panels().ok()
    }
}

impl SidePanelImpl for Handle {
    fn placement(&self, cx: &App) -> Option<SidePanelPlacement> {
        self.panels()?.read(cx).placement(self.id)
    }

    fn move_to(&self, placement: SidePanelPlacement, cx: &mut App) -> Result<(), HostError> {
        self.panels()
            .ok_or(HostError::PanelClosed)?
            .update(cx, |panels, cx| {
                if panels
                    .move_to(self.id, placement)
                    .ok_or(HostError::PanelClosed)?
                {
                    cx.notify();
                }
                Ok(())
            })
    }

    fn close(&self, cx: &mut App) {
        if let Some(host) = self.host.upgrade() {
            host.remove_panels(|id, _| id == self.id, cx);
        }
    }
}

impl HostWindow {
    pub(super) fn panels(&self) -> Result<Entity<SidePanels>, HostError> {
        self.live()?;
        if self.kind != WindowKind::Main {
            return Err(HostError::Unsupported);
        }
        self.side_panels.upgrade().ok_or(HostError::WindowClosed)
    }

    pub(super) fn mount_side_panel(
        &self,
        repository: &RepositoryHandle,
        request: SidePanelRequest,
        cx: &mut App,
    ) -> Result<SidePanelHandle, HostError> {
        let panels = self.panels()?;
        let slot = match request.owner {
            SidePanelOwner::View(ViewTarget::History) => MainSlot::History,
            SidePanelOwner::View(ViewTarget::Extension(id)) => {
                let index = registry(cx)
                    .and_then(|registry| {
                        registry
                            .repository_views()
                            .iter()
                            .position(|(key, _)| key == &id)
                    })
                    .ok_or(HostError::Unsupported)?;
                MainSlot::View(index)
            }
            SidePanelOwner::CanvasOverlay(id) => MainSlot::Overlay(self.canvas_overlay_index(&id)?),
            _ => return Err(HostError::Unsupported),
        };
        let owner = Owner {
            repo: handle_key(repository),
            slot,
        };
        let feature = request.feature.to_string();
        let view = request.view;
        let view_id = view.entity_id();
        if panels
            .read(cx)
            .visible(owner)
            .any(|(_, panel)| panel.feature == feature.as_str() || panel.view_id == view_id)
        {
            return Err(HostError::InvalidRequest(
                "the panel is already open".into(),
            ));
        }
        let host = self
            .observers
            .host
            .borrow()
            .clone()
            .ok_or(HostError::WindowClosed)?;
        let focus = cx.focus_handle();
        let scope = focus.clone();
        let id = panels.update(cx, |panels, cx| {
            let id = panels.open(Panel {
                feature: feature.into(),
                owner,
                view_id,
                placement: request.placement,
                focus,
                focus_target: request.focus,
                mount: Box::new(move || {
                    div()
                        .size_full()
                        .key_context("ExtensionSidePanel")
                        .track_focus(&scope)
                        .child(view.clone())
                        .into_any_element()
                }),
            });
            cx.notify();
            id
        });
        Ok(SidePanelHandle::new(Rc::new(Handle { id, host })))
    }

    pub(super) fn remove_panels(&self, remove: impl Fn(PanelId, Owner) -> bool, cx: &mut App) {
        let Ok(panels) = self.panels() else { return };
        let mut removed = Vec::new();
        panels.update(cx, |panels, cx| {
            if panels.retain(|id, panel| {
                if remove(id, panel.owner) {
                    removed.push((panel.owner.repo, panel.focus.clone()));
                    return false;
                }
                true
            }) {
                cx.notify();
            }
        });
        if removed.is_empty() {
            return;
        }
        let window = self.window_handle;
        let view = self.view.clone();
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let _ = view.update(cx, |root, cx| {
                    let Some(repo) = root.active_repo() else {
                        return;
                    };
                    let key = crate::view::extension_panels::repo_key(repo);
                    if removed
                        .iter()
                        .any(|(owner, scope)| *owner == key && scope.contains_focused(window, cx))
                    {
                        if root.canvas_overlay_shown() {
                            window.focus(&root.canvas_overlay_focus, cx);
                        } else {
                            root.focus_main_view(repo, window, cx);
                        }
                    }
                });
            });
        });
    }
}
