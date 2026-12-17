use super::{
    REPO_TAB_DIRECTION_REVERSAL_PX, RepoTabDrag, RepoTabDragCarrier, RepoTabDragVisual,
    RepoTabsBarView, repo_tab_insert_before_for_drop,
};
use gitcomet_state::model::RepoId;
use gitcomet_state::msg::RepoTabSource;
use gpui::{
    AppContext as _, Bounds, Context, Div, DragMoveEvent, Pixels, Stateful,
    StatefulInteractiveElement as _, Window, point, px,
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
        if matches!(source, RepoTabSource::Worktree(_))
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
        if !matches!(source, RepoTabSource::Worktree(_)) {
            return delta;
        }
        let Some(span) = self
            .source_index(source)
            .and_then(|ix| self.slots[ix].group)
        else {
            return px(0.0);
        };
        let Some(group) = self.hit_range(span.header, span.last) else {
            return px(0.0);
        };
        let viewport = self.tab_scroll.viewport();
        delta.clamp(
            (group.left() - viewport.left()).min(px(0.0)),
            (group.right() - viewport.right()).max(px(0.0)),
        )
    }

    fn limits(&self, ix: usize) -> (usize, usize) {
        let slot = self.slots[ix];
        if let (RepoTabSource::Worktree(_), Some(span)) = (slot.source, slot.group) {
            (span.header + 1, span.last)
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
        let end = self
            .tab_scroll
            .tab_bounds(last)
            .map_or(viewport.right(), |tab| tab.right().min(viewport.right()));
        left.clamp(start, (end - width).max(start))
    }

    fn hit_range(&self, start: usize, last: usize) -> Option<Bounds<Pixels>> {
        let mut bounds = self.tab_scroll.tab_bounds(start)?;
        bounds.size.width = self.tab_scroll.tab_bounds(last)?.right() - bounds.left();
        Some(bounds)
    }

    fn drop_target(&self, ix: usize, center: Pixels, direction: i8) -> Option<Option<RepoId>> {
        let (first, last) = self.limits(ix);
        let member = matches!(self.slots[ix].source, RepoTabSource::Worktree(_));
        if member && self.slots[ix].group.is_some_and(|group| group.collapsed) {
            return None;
        }
        let mut target = first;
        while target <= last {
            let slot = self.slots[target];
            let end = if member {
                target
            } else {
                slot.group.map_or(target, |span| span.last)
            };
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
        if center >= self.tab_scroll.tab_bounds(last)?.right() && ix != last && direction >= 0 {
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
