use crate::view::GitCometView;
use crate::view::gitcomet_view_requests::{RootRequest, RootRequests as _};
use crate::view::mod_helpers::PopoverKind;
use gitcomet_core::domain::CommitId;
use gitcomet_state::model::RepoId;
use gpui::prelude::*;
use gpui::{
    App, Bounds, ElementId, Entity, MouseUpEvent, Pixels, Point, SharedString, WeakEntity, Window,
    div, px,
};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

/// What a link inside a read-only text input points at.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LinkTarget {
    Commit { commit_id: CommitId },
    Url(SharedString),
}

/// A clickable span of a read-only text input, as a byte range into its text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MessageLink {
    pub range: Range<usize>,
    pub target: LinkTarget,
}

type OpenMenu = dyn Fn(RepoId, LinkTarget, Bounds<Pixels>, &mut Window, &mut App);

/// Wraps a read-only [`TextInput`](crate::kit::TextInput) and turns single
/// clicks that land on one of its links into a menu anchored under the link.
///
/// The menu itself belongs to the popover host, which is what gives commit
/// messages the same link menu the markdown preview already shows.
pub struct CommitLinkMenu {
    input: Entity<crate::kit::TextInput>,
    repo_id: RepoId,
    links: Arc<[MessageLink]>,
    id: SharedString,
    open_menu: Rc<OpenMenu>,
    click: crate::kit::click::SubtargetClick<MessageLink>,
}

impl CommitLinkMenu {
    pub(crate) fn new(
        input: Entity<crate::kit::TextInput>,
        repo_id: RepoId,
        links: Arc<[MessageLink]>,
        id: impl Into<SharedString>,
        root_view: WeakEntity<GitCometView>,
    ) -> Self {
        Self::with_opener(
            input,
            repo_id,
            links,
            id,
            move |repo_id, target, anchor, window, cx| {
                let kind = match target {
                    LinkTarget::Commit { commit_id } => PopoverKind::CommitShaLinkMenu {
                        repo_id,
                        commit_id,
                        edit_message: false,
                    },
                    LinkTarget::Url(url) => PopoverKind::WebLinkMenu {
                        url,
                        load_remote_image_url: None,
                    },
                };
                let _ = root_view.request(
                    RootRequest::OpenPopoverForBounds(kind.into(), anchor),
                    Some(window),
                    cx,
                );
            },
        )
    }

    pub fn with_opener(
        input: Entity<crate::kit::TextInput>,
        repo_id: RepoId,
        links: Arc<[MessageLink]>,
        id: impl Into<SharedString>,
        open_menu: impl Fn(RepoId, LinkTarget, Bounds<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            input,
            repo_id,
            links,
            id: id.into(),
            open_menu: Rc::new(open_menu),
            click: Default::default(),
        }
    }

    pub fn sync(
        &mut self,
        input: Entity<crate::kit::TextInput>,
        repo_id: RepoId,
        links: Arc<[MessageLink]>,
        id: impl Into<SharedString>,
        cx: &mut gpui::Context<Self>,
    ) {
        let id = id.into();
        let target_changed = self.input != input || self.links != links || self.repo_id != repo_id;
        // Called from the details render: an unconditional notify there dirties
        // the pane again on every later frame.
        if !target_changed && self.id == id {
            return;
        }
        if target_changed {
            self.click = Default::default();
        }
        self.input = input;
        self.repo_id = repo_id;
        self.links = links;
        self.id = id;
        cx.notify();
    }

    /// The spans this menu treats as links — what the detector found, after the
    /// whole pipeline from message text to a clickable run.
    #[cfg(test)]
    pub fn links_for_tests(&self) -> Arc<[MessageLink]> {
        Arc::clone(&self.links)
    }

    fn link_at(&self, position: Point<Pixels>, cx: &gpui::App) -> Option<&MessageLink> {
        let ranges = self
            .links
            .iter()
            .map(|link| link.range.clone())
            .collect::<Vec<_>>();
        let ix = self.input.read_with(cx, |input, _| {
            input.hotspot_range_index_at_position(position, &ranges)
        })?;
        self.links.get(ix)
    }

    fn on_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let link = self.link_at(event.position, cx).cloned();
        if self.click.release(link.as_ref(), event).is_none() {
            return;
        }
        // A double or triple click is still a text selection, and so is a drag
        // that ended on the link — only a plain click follows it, so selecting
        // the words of a link keeps working.
        if event.click_count > 1 {
            return;
        }
        if self
            .input
            .read_with(cx, |input, _| !input.selected_range().is_empty())
        {
            return;
        }

        let Some(link) = link else {
            return;
        };

        // Anchor on the link's own box, so the menu opens flush under the words
        // it describes rather than on top of them or off beside the panel.
        let Some(anchor) = self
            .input
            .read_with(cx, |input, _| input.hotspot_bounds(&link.range))
        else {
            return;
        };

        cx.stop_propagation();

        let open_menu = Rc::clone(&self.open_menu);
        let repo_id = self.repo_id;
        window.defer(cx, move |window, cx| {
            open_menu(repo_id, link.target, anchor, window, cx)
        });
    }
}

impl Render for CommitLinkMenu {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let press_view = cx.entity();
        let move_view = cx.entity();
        let release_view = cx.entity();
        div()
            .id((ElementId::from("commit_link_menu_root"), self.id.clone()))
            .debug_selector({
                let id = self.id.clone();
                move || id.to_string()
            })
            .relative()
            .w_full()
            .min_w(px(0.0))
            .on_mouse_down_all(move |event, phase, hitbox, window, cx| {
                if phase == gpui::DispatchPhase::Capture {
                    press_view.update(cx, |this, cx| {
                        let target = hitbox
                            .is_hovered(window)
                            .then(|| this.link_at(event.position, cx).cloned())
                            .flatten();
                        this.click.press(target, event);
                    });
                }
            })
            .on_mouse_move_all(move |event, phase, _, _, cx| {
                if phase == gpui::DispatchPhase::Capture {
                    move_view.update(cx, |this, _| this.click.moved(event));
                }
            })
            .on_mouse_up_all(move |event, phase, hitbox, window, cx| {
                if phase == gpui::DispatchPhase::Capture && !hitbox.is_hovered(window) {
                    release_view.update(cx, |this, _| {
                        this.click.release(None, event);
                    });
                } else if phase == gpui::DispatchPhase::Bubble && hitbox.is_hovered(window) {
                    release_view.update(cx, |this, cx| this.on_mouse_up(event, window, cx));
                }
            })
            .child(self.input.clone())
    }
}
