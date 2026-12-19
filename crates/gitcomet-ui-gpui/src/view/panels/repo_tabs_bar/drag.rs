use super::{
    REPO_TAB_DIRECTION_REVERSAL_PX, RepoTabDrag, RepoTabDragCarrier, RepoTabDragVisual,
    RepoTabsBarView, repo_tab_insert_before_for_drop,
};
use gitcomet_state::model::RepoId;
use gitcomet_state::msg::RepoTabSource;
use gpui::{
    Bounds, Context, Div, DragMoveEvent, Pixels, Stateful, StatefulInteractiveElement as _, Window,
    context::AppContextEntity as _, point, px,
};
use std::cell::Cell;
use std::rc::Rc;

impl RepoTabsBarView {
    pub(super) fn draggable(
        &self,
        tab: Stateful<Div>,
        ix: usize,
        window: &Window,
    ) -> Stateful<Div> {
        let scroll = self.tab_scroll.clone();
        let source = self.slots[ix].source;
        if self.slots[ix].parent.is_some()
            && self.slots[ix].group.is_some_and(|span| span.collapsed)
        {
            return tab;
        }
        tab.on_drag(
            RepoTabDrag {
                source,
                window: window.window_handle().window_id(),
                cursor_offset_x: Rc::new(Cell::new(px(0.0))),
                tab_width: Rc::new(Cell::new(px(0.0))),
                direction_anchor_x: Rc::new(Cell::new(px(0.0))),
                direction: Rc::new(Cell::new(0)),
            },
            move |drag, offset, window, cx| {
                drag.cursor_offset_x.set(offset.x);
                if let Some(bounds) = scroll.tab_bounds(ix) {
                    drag.tab_width.set(bounds.size.width);
                }
                drag.direction_anchor_x.set(window.mouse_position().x);
                cx.new(|_cx| RepoTabDragCarrier)
            },
        )
    }

    pub(super) fn move_tab(
        &mut self,
        event: &DragMoveEvent<RepoTabDrag>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drag = event.drag(cx);
        if drag.window != window.window_handle().window_id() {
            return;
        }
        let source = drag.source;
        let Some(ix) = self.source_index(source) else {
            return;
        };
        let cursor = event.event.position.x;
        let center = drag.center_x(cursor);
        let direction = drag.update_direction(cursor, px(REPO_TAB_DIRECTION_REVERSAL_PX));
        let visual = RepoTabDragVisual {
            source,
            left: self.clamp_tab_left(
                ix,
                cursor - drag.cursor_offset_x.get(),
                drag.tab_width.get(),
            ),
        };
        if self.repo_tab_drag_visual != Some(visual) {
            self.repo_tab_drag_visual = Some(visual);
            cx.notify();
        }
        self.reorder_at(source, center, direction);
    }

    fn source_index(&self, source: RepoTabSource) -> Option<usize> {
        self.slots.iter().position(|slot| slot.source == source)
    }

    pub(super) fn drag_scroll_delta(&self, source: RepoTabSource, delta: Pixels) -> Pixels {
        let Some(ix) = self.source_index(source) else {
            return px(0.0);
        };
        let Some(parent) = self.slots[ix].parent else {
            return delta;
        };
        let Some(group) = self.hit_range(parent, self.slots[parent].last) else {
            return px(0.0);
        };
        let viewport = self.tab_scroll.viewport();
        let left = self.slots[ix]
            .group
            .filter(|span| span.header != parent)
            .map_or(viewport.left(), |span| span.content_left(&self.tab_scroll));
        delta.clamp(
            (group.left() - left).min(px(0.0)),
            (group.right() - viewport.right()).max(px(0.0)),
        )
    }

    fn limits(&self, ix: usize) -> (usize, usize) {
        if let Some(parent) = self.slots[ix].parent {
            (parent + 1, self.slots[parent].last)
        } else {
            (0, self.slots.len() - 1)
        }
    }

    fn clamp_tab_left(&self, ix: usize, left: Pixels, width: Pixels) -> Pixels {
        let viewport = self.tab_scroll.viewport();
        let (first, last) = self.limits(ix);
        let mut start = self
            .tab_scroll
            .tab_bounds(first)
            .map_or(viewport.left(), |tab| tab.left().max(viewport.left()));
        if first > 0
            && let Some(group) = self.slots[ix].group
        {
            start = start.max(group.content_left(&self.tab_scroll));
        }
        let descendants = self
            .hit_range(ix, self.slots[ix].last)
            .map_or(px(0.0), |bounds| (bounds.size.width - width).max(px(0.0)));
        let end = self
            .tab_scroll
            .tab_bounds(last)
            .map_or(viewport.right(), |tab| {
                (tab.right() - descendants).min(viewport.right())
            });
        left.clamp(start, (end - width).max(start))
    }

    fn hit_range(&self, start: usize, last: usize) -> Option<Bounds<Pixels>> {
        let mut bounds = self.tab_scroll.tab_bounds(start)?;
        bounds.size.width = self.tab_scroll.tab_bounds(last)?.right() - bounds.left();
        Some(bounds)
    }

    fn drop_target(&self, ix: usize, center: Pixels, direction: i8) -> Option<Option<RepoId>> {
        let (first, last) = self.limits(ix);
        let member = self.slots[ix].parent.is_some();
        if member && self.slots[ix].group.is_some_and(|group| group.collapsed) {
            return None;
        }
        let mut target = first;
        while target <= last {
            let slot = self.slots[target];
            let end = slot.last;
            if target != ix
                && !matches!(
                    (direction, target.cmp(&ix)),
                    (1, std::cmp::Ordering::Less) | (-1, std::cmp::Ordering::Greater)
                )
            {
                let bounds = self.hit_range(target, end)?;
                let next = (end < last).then(|| self.slots[end + 1].source.repo_id());
                if let Some(before) = repo_tab_insert_before_for_drop(
                    slot.source.repo_id(),
                    next,
                    point(center, bounds.center().y),
                    bounds,
                    direction,
                ) {
                    return Some(before);
                }
            }
            target = end + 1;
        }
        if center >= self.tab_scroll.tab_bounds(last)?.right()
            && self.slots[ix].last != last
            && direction >= 0
        {
            return Some(None);
        }
        if member
            && center < self.tab_scroll.tab_bounds(first)?.left()
            && ix != first
            && direction <= 0
        {
            return Some(Some(self.slots[first].source.repo_id()));
        }
        None
    }

    pub(super) fn reorder_at(&self, source: RepoTabSource, center: Pixels, direction: i8) {
        let Some(ix) = self.source_index(source) else {
            return;
        };
        let Some(before) = self.drop_target(ix, center, direction) else {
            return;
        };
        if before != Some(source.repo_id()) {
            self.store.dispatch(source.reorder_before(before));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::{GitCometView, test_support};
    use gitcomet_core::domain::RepoSpec;
    use gitcomet_state::model::{AppState, Loadable, RepoState};
    use gitcomet_state::store::AppStore;
    use std::path::PathBuf;
    use std::sync::Arc;

    #[gpui::test]
    fn dragging_a_submodule_can_scroll_past_a_pinned_header(cx: &mut gpui::TestAppContext) {
        let (store, events) = AppStore::new_test(Arc::new(test_support::TestBackend));
        let (view, cx) =
            cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
        cx.simulate_resize(gpui::size(px(960.0), px(720.0)));
        let parent = PathBuf::from("/work/long-repository-title");
        let mut state = AppState::test_default();
        for id in 1..=16 {
            let path = match id {
                1 => parent.clone(),
                2 => PathBuf::from("/work/other-tree"),
                _ => parent.join(format!("module-{id}")),
            };
            let mut repo = RepoState::new_opening(RepoId(id), RepoSpec { workdir: path });
            if id <= 2 {
                repo.common_dir = Some(parent.join(".git").into());
                repo.is_linked_worktree = id == 2;
                repo.head_branch = Loadable::Ready(format!("b{id}"));
            } else {
                repo.superprojects = [parent.clone()].into();
            }
            state.repos.push(repo);
        }
        state.active_repo = Some(RepoId(1));
        view.update(cx, |view, cx| {
            test_support::push_test_state(view, Arc::new(state), cx)
        });
        cx.run_until_parked();
        test_support::redraw(cx);
        cx.update(|_, app| {
            let bar = view.read(app).repo_tabs_bar.read(app);
            let scroll = &bar.tab_scroll;
            let parent = scroll.tab_bounds(1).unwrap();
            assert!(scroll.scroll_by(parent.left() - scroll.viewport().left()));
            let group = bar.slots[2].group.unwrap();
            assert!(group.pinned_offset(scroll) > px(0.0));
            let delta = bar.drag_scroll_delta(bar.slots[3].source, px(-5000.0));
            assert!(scroll.scroll_by(delta));
            assert!(scroll.tab_bounds(2).unwrap().left() >= group.content_left(scroll));
        });
    }
}
