//! Dragging a branch onto another one.
use super::drag::{self, DragList};
use super::{BranchSection, SidebarPaneView};
use crate::theme::{AppTheme, composite_over};
use crate::view::branch_drop::{self, BranchDrop};
use crate::view::branch_sidebar::BranchMenuTarget;
use crate::view::mod_helpers::PopoverKind;
use gitcomet_state::model::{RepoId, RepoState};
use gitcomet_ui_kit::interaction::inset_outline;
use gpui::prelude::*;
use gpui::{EntityId, Pixels, Point, Render, SharedString, Window};

/// A branch on its way to another one.
#[derive(Clone)]
pub(in crate::view) struct BranchDrag {
    pub(super) repo_id: RepoId,
    /// The sidebar it started in: repository ids are only unique within a
    /// window.
    pub(super) sidebar: EntityId,
    pub(super) branch: BranchMenuTarget,
}

impl BranchDrag {
    /// The drop the current state allows on `target`, if any.
    fn drop_on(&self, repo: &RepoState, target: &BranchMenuTarget) -> Option<BranchDrop> {
        (self.repo_id == repo.id && branch_drop::accepts(repo, &self.branch, target)).then(|| {
            BranchDrop {
                repo_id: self.repo_id,
                source: self.branch.clone(),
                target: target.clone(),
            }
        })
    }
}

struct BranchDragPreview {
    branch: BranchMenuTarget,
    grab_offset: Point<Pixels>,
}

impl Render for BranchDragPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let icon = match self.branch.section() {
            BranchSection::Local => "icons/git_branch.svg",
            BranchSection::Remote => "icons/cloud.svg",
        };
        drag::preview(
            "branch_drag_preview",
            self.branch.label().into(),
            Some((icon, theme.colors.foreground.secondary)),
            None,
            theme,
            self.grab_offset,
            cx,
        )
    }
}

impl SidebarPaneView {
    pub(super) fn branch_drop(
        &self,
        sidebar: EntityId,
        drag: &BranchDrag,
        target: &BranchMenuTarget,
    ) -> Option<BranchDrop> {
        if drag.sidebar != sidebar {
            return None;
        }
        drag.drop_on(self.active_repo()?, target)
    }

    /// Lets `row` be dragged onto another branch, and take one.
    pub(in crate::view) fn branch_drag_and_drop(
        &self,
        row: gpui::Stateful<gpui::Div>,
        repo_id: RepoId,
        branch: &BranchMenuTarget,
        row_surface: gpui::Rgba,
        menu_invoker: SharedString,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let drag = BranchDrag {
            repo_id,
            sidebar: cx.entity_id(),
            branch: branch.clone(),
        };
        let sidebar = cx.weak_entity();
        let target = branch.clone();
        let theme = AppTheme::current(cx);
        row.on_drag(drag, |drag, grab_offset, _, cx| {
            let branch = drag.branch.clone();
            cx.new(|_| BranchDragPreview {
                branch,
                grab_offset,
            })
        })
        .drag_move_refresh(gpui::DragMoveRefresh::Preview)
        .can_drop({
            let target = target.clone();
            move |drag, _, cx| {
                let Some(drag) = drag.downcast_ref::<BranchDrag>() else {
                    return false;
                };
                sidebar.upgrade().is_some_and(|sidebar| {
                    sidebar
                        .read(cx)
                        .branch_drop(sidebar.entity_id(), drag, &target)
                        .is_some()
                })
            }
        })
        .on_drag_over::<BranchDrag>(move |style, _, _, _| {
            // Opaque: a pinned header lies over other rows.
            style
                .bg(composite_over(row_surface, drag::drop_fill(theme)))
                .shadow(vec![inset_outline(drag::drop_outline(theme), 1.0)])
        })
        .on_drop(cx.listener(move |this, drag: &BranchDrag, window, cx| {
            if let Some(drop) = this.branch_drop(cx.entity_id(), drag, &target) {
                let menu = PopoverKind::BranchDropMenu(drop).invoked_by(menu_invoker.clone());
                this.open_popover_at(menu, window.mouse_position(), window, cx);
            }
        }))
    }

    pub(super) fn branch_dragged(
        &mut self,
        event: &gpui::DragMoveEvent<BranchDrag>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.scroll_for_drag(DragList::Branches, event.event.position, window, cx);
    }

    /// Escape ends the drag of a branch before it does anything else.
    pub(super) fn cancel_branch_drag(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let dragging = cx
            .active_drag()
            .is_some_and(|drag| drag.value.is::<BranchDrag>());
        if dragging {
            window.cancel_drag(cx);
        }
        dragging
    }
}
