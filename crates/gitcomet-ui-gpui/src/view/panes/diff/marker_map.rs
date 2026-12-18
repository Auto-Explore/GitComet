mod geometry;
mod index;
mod paint;
mod pane;
pub(super) use index::{EditIndex, Layout};
pub(super) use pane::PaneMaps;
#[cfg(test)]
mod tests;

use super::helpers::state::{DiffChangeSide, DiffChangeSides};
use crate::kit::{MinimapEvent, ScrollbarMinimap};
use crate::theme::AppTheme;
use geometry::Projection;
use gpui::{App, Bounds, Context, Pixels, Point, ScrollHandle, WeakEntity, Window, point, px};
use std::cell::Cell;
use std::ops::Range;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::view) struct EditSpan {
    pub top: Pixels,
    pub bottom: Pixels,
    pub first: usize,
    pub end: usize,
    pub sides: DiffChangeSides,
}

pub(super) struct Section<'a> {
    pub revision: u64,
    pub body: Pixels,
    pub boundary: Option<Pixels>,
    pub block: Option<DiffChangeSide>,
    pub edits: &'a [EditSpan],
}

pub(super) trait MapView: Sized + 'static {
    type Lane: Copy;

    fn map_handle(&self, lane: Self::Lane) -> ScrollHandle;
    fn map_theme(&self) -> AppTheme;
    fn map_len(&self) -> usize;
    fn map_section(&self, ix: usize) -> Section<'_>;
    fn map_jump(&mut self, ix: usize, edit: EditSpan, cx: &mut Context<Self>);
    fn map_pressed(&mut self);

    fn map_sections(&self, _start: Pixels, _end: Pixels) -> Range<usize> {
        0..1
    }

    fn map_current(&self, _top: Pixels, _height: Pixels) -> usize {
        0
    }

    fn map_available(&self, _top: Pixels, _height: Pixels, total: Pixels) -> Range<Pixels> {
        px(0.)..total
    }
}

pub(super) fn set_offset(handle: &ScrollHandle, top: Pixels) {
    handle.set_offset(point(
        handle.offset().x,
        -top.clamp(px(0.), handle.max_offset().y.max(px(0.))),
    ));
}

pub(super) struct MarkerMap<V: MapView> {
    owner: WeakEntity<V>,
    lane: V::Lane,
    projection: Cell<Option<Projection>>,
    press: Cell<Option<Press>>,
}

#[derive(Clone, Copy)]
struct Press {
    projection: Projection,
    y: Pixels,
    grab: Option<Pixels>,
    click: Hit,
    drag: Option<FrameDrag>,
}

impl Press {
    fn move_frame(&self, handle: &ScrollHandle, grab: Pixels, delta: Pixels) -> Pixels {
        let inset = self.projection.drag_inset(grab, delta);
        if self.drag.is_none_or(|drag| drag.inset != inset) {
            set_offset(handle, self.projection.start + inset);
        }
        inset
    }
}

#[derive(Clone, Copy)]
struct FrameDrag {
    inset: Pixels,
    velocity: Pixels,
    remainder: Pixels,
    updated: Instant,
}

impl FrameDrag {
    fn at(map: Projection, inset: Pixels, previous: Option<Self>, now: Instant) -> Self {
        let velocity = map.edge_velocity(inset);
        if let Some(previous) = previous
            && previous.velocity != px(0.)
            && previous.velocity.signum() == velocity.signum()
        {
            return Self {
                inset,
                velocity,
                ..previous
            };
        }
        Self {
            inset,
            velocity,
            remainder: px(0.),
            updated: now,
        }
    }

    fn advance(&mut self, top: Pixels, now: Instant, max: Pixels) -> (Pixels, bool) {
        let elapsed = now
            .saturating_duration_since(self.updated)
            .min(Duration::from_millis(50));
        self.updated = now;
        let delta = self.velocity * elapsed.as_secs_f32() + self.remainder;
        let next = (top + delta).clamp(px(0.), max);
        let moving = if self.velocity < px(0.) {
            next > px(0.)
        } else {
            self.velocity > px(0.) && next < max
        };
        self.remainder = if moving { delta - (next - top) } else { px(0.) };
        (next, moving)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Inert,
    Location(Pixels),
    Edit {
        ix: usize,
        revision: u64,
        edit: EditSpan,
    },
}

struct Guide<'a, V> {
    view: &'a V,
    projection: Projection,
    top: Pixels,
    total: Pixels,
    current: usize,
}

impl<'a, V: MapView> Guide<'a, V> {
    fn new(view: &'a V, projection: Projection, top: Pixels, total: Pixels) -> Self {
        Self {
            view,
            projection,
            top,
            total,
            current: view.map_current(top, projection.viewport),
        }
    }

    fn edge_edit(&self, below: bool) -> Option<EditSpan> {
        let Section { edits, body, .. } = self.view.map_section(self.current);
        if below {
            let end = self.projection.end() - body;
            edits
                .get(edits.partition_point(|edit| edit.top < end))
                .copied()
        } else {
            let start = self.projection.start - body;
            let before = edits.partition_point(|edit| edit.bottom <= start);
            edits[..before].last().copied()
        }
    }

    fn target(&self, ix: usize, edit: EditSpan) -> Hit {
        Hit::Edit {
            ix,
            revision: self.view.map_section(ix).revision,
            edit,
        }
    }

    fn hit(&self, at: Point<Pixels>) -> Hit {
        let map = self.projection;
        if !map.track.contains(&at) {
            return if map.dot_hit(at)
                && let Some(edit) = self.edge_edit(at.y > map.track.bottom())
            {
                self.target(self.current, edit)
            } else {
                Hit::Inert
            };
        }
        let tick = map.tick(at.y);
        let offset = map.offset(at.y);
        let start = map.offset(tick - map.spacing);
        let end = map.offset(tick + map.spacing);
        let mut hit = Hit::Location(map.center(at.y));
        let mut distance = map.span;
        for ix in self.view.map_sections(start, end) {
            let Section { body, edits, .. } = self.view.map_section(ix);
            let next = edits.partition_point(|edit| edit.top < offset - body);
            for edit in edits[next.saturating_sub(1)..(next + 1).min(edits.len())]
                .iter()
                .copied()
            {
                let top = body + edit.top;
                if top >= map.end()
                    || body + edit.bottom <= map.start
                    || map.tick(map.y(top)) != tick
                {
                    continue;
                }
                let delta = (offset - top.max(map.start)).abs();
                if delta < distance {
                    hit = self.target(ix, edit);
                    distance = delta;
                }
            }
        }
        hit
    }
}

impl<V: MapView> MarkerMap<V> {
    pub(super) fn new(owner: WeakEntity<V>, lane: V::Lane) -> Self {
        Self {
            owner,
            lane,
            projection: Cell::new(None),
            press: Cell::new(None),
        }
    }

    pub(super) fn reset(&self) {
        self.projection.set(None);
        self.press.set(None);
    }

    pub(super) fn autoscroll(&self, view: &V, window: &Window, cx: &App) {
        let Some(mut press) = self.press.get() else {
            return;
        };
        let Some(drag) = &mut press.drag else { return };
        if !window.is_window_active() || !crate::session_ui::show_marker_map(cx) {
            self.reset();
            return;
        }
        if drag.velocity == px(0.) {
            return;
        }
        let handle = view.map_handle(self.lane);
        let top = -handle.offset().y;
        let max = handle.max_offset().y.max(px(0.));
        let (next, moving) = drag.advance(top, cx.background_executor().now(), max);
        if moving {
            window.request_animation_frame();
        }
        if next != top {
            set_offset(&handle, next);
        }
        self.press.set(Some(press));
    }

    fn drag_to(&self, view: &V, y: Pixels, cx: &App) {
        let Some(mut press) = self.press.get() else {
            return;
        };
        let delta = y - press.y;
        if press.drag.is_none() && delta.abs() < px(3.) {
            return;
        }
        let Some(grab) = press.grab else {
            self.press.set(None);
            return;
        };
        let inset = press.move_frame(&view.map_handle(self.lane), grab, delta);
        press.drag = Some(FrameDrag::at(
            press.projection,
            inset,
            press.drag,
            cx.background_executor().now(),
        ));
        self.press.set(Some(press));
    }

    fn gesture(&self, view: &mut V, event: MinimapEvent, cx: &mut Context<V>) {
        if view.map_len() == 0 || !crate::session_ui::show_marker_map(cx) {
            self.reset();
            return;
        }
        match event {
            MinimapEvent::Press(at) => {
                let Some(projection) = self.projection.get() else {
                    return;
                };
                let handle = view.map_handle(self.lane);
                let top = -handle.offset().y;
                let total = handle.max_offset().y + projection.viewport;
                let click = Guide::new(view, projection, top, total).hit(at);
                let grabbed = projection.frame(top).contains(&at);
                if grabbed || click != Hit::Inert {
                    view.map_pressed();
                }
                self.press.set(Some(Press {
                    projection,
                    y: at.y,
                    grab: grabbed.then_some(top - projection.start),
                    click,
                    drag: None,
                }));
            }
            MinimapEvent::Drag(at) => self.drag_to(view, at.y, cx),
            MinimapEvent::Release(at) => {
                let Some(press) = self.press.take() else {
                    return;
                };
                if let Some(grab) = press.grab
                    && press.drag.is_some()
                {
                    press.move_frame(&view.map_handle(self.lane), grab, at.y - press.y);
                } else if press.projection.bounds.contains(&at) {
                    match press.click {
                        Hit::Location(top) => set_offset(&view.map_handle(self.lane), top),
                        Hit::Edit { ix, revision, edit } => {
                            if ix >= view.map_len() {
                                return;
                            }
                            let section = view.map_section(ix);
                            if section.revision == revision
                                && section
                                    .edits
                                    .binary_search_by_key(&edit.first, |e| e.first)
                                    .is_ok_and(|at| section.edits[at] == edit)
                            {
                                self.projection.set(None);
                                view.map_jump(ix, edit, cx);
                            }
                        }
                        Hit::Inert => {}
                    }
                }
            }
            MinimapEvent::Cancel => self.press.set(None),
        }
    }
}

impl<V: MapView> ScrollbarMinimap for MarkerMap<V> {
    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &App) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let view = owner.read(cx);
        if view.map_len() == 0 {
            self.reset();
            return;
        }
        let handle = view.map_handle(self.lane);
        let top = -handle.offset().y;
        let viewport = handle.bounds().size.height;
        let total = handle.max_offset().y + viewport;
        let projection = if let Some(mut press) = self.press.get()
            && press.projection.bounds == bounds
            && press.projection.viewport == viewport
        {
            if let Some(drag) = press.drag
                && top != press.projection.start + drag.inset
            {
                press.projection.start = top - drag.inset;
                self.press.set(Some(press));
            }
            Some(press.projection.bounded(handle.max_offset().y))
        } else {
            self.press.set(None);
            Projection::new(
                bounds,
                view.map_available(top, viewport, total),
                top,
                viewport,
                self.projection.get(),
            )
        };
        self.projection.set(projection);
        if let Some(projection) = projection {
            Guide::new(view, projection, top, total).paint(|quad| window.paint_quad(quad));
        }
    }

    fn input(&self, event: MinimapEvent, cx: &mut App) {
        let _ = self
            .owner
            .update(cx, |view, cx| self.gesture(view, event, cx));
    }
}
