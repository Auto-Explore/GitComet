mod geometry;
mod index;
mod paint;
mod pane;
pub(super) use index::{EditIndex, Layout};
pub(super) use pane::PaneMaps;
#[cfg(test)]
mod tests;

use super::helpers::state::{DiffChangeSide, DiffChangeSides};
use super::merge::Tone;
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
    target: EditTarget,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum EditTarget {
    Source {
        end: usize,
        sides: DiffChangeSides,
    },
    /// The change of a merge that `first` names.
    Merge(Tone),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Tick {
    Source(DiffChangeSides),
    Merge(Tone),
}

impl Tick {
    fn combine(self, other: Self) -> Self {
        match (self, other) {
            (Self::Source(a), Self::Source(b)) => Self::Source(a.union(b)),
            (Self::Merge(a), Self::Merge(b)) if a == b => self,
            (Self::Merge(Tone::Conflict), Self::Merge(_)) => self,
            (Self::Merge(_), Self::Merge(Tone::Conflict)) => other,
            (Self::Merge(_), Self::Merge(_)) => Self::Merge(Tone::Modified),
            _ => unreachable!("one comparison type per map"),
        }
    }

    fn priority(self) -> u8 {
        u8::from(self == Self::Merge(Tone::Conflict))
    }
}

impl EditSpan {
    /// A change of a merge. One without lines is a thin line on the map too.
    pub(super) fn merge(change: usize, lines: Range<Pixels>, tone: Tone) -> Self {
        Self {
            top: lines.start,
            bottom: lines.end.max(lines.start + px(1.)),
            first: change,
            target: EditTarget::Merge(tone),
        }
    }

    fn tick(self) -> Tick {
        match self.target {
            EditTarget::Source { sides, .. } => Tick::Source(sides),
            EditTarget::Merge(tone) => Tick::Merge(tone),
        }
    }

    pub(in crate::view) fn source(self) -> (Range<usize>, DiffChangeSides) {
        let EditTarget::Source { end, sides } = self.target else {
            unreachable!("expected a source edit")
        };
        (self.first..end, sides)
    }
}

pub(super) struct Section<'a> {
    pub revision: u64,
    pub body: Pixels,
    pub boundary: Option<Pixels>,
    pub block: Option<DiffChangeSide>,
    pub edits: &'a [EditSpan],
    /// Which of the edits are conflicts nobody decided yet.
    pub conflicts: &'a [usize],
}

impl Section<'_> {
    fn visible(&self, start: Pixels, end: Pixels) -> impl Iterator<Item = (usize, EditSpan, Tick)> {
        let first = self
            .edits
            .partition_point(|edit| edit.bottom <= start - self.body);
        let end = end - self.body;
        self.edits[first..]
            .iter()
            .take_while(move |edit| edit.top < end)
            .zip(first..)
            .map(|(edit, index)| (index, *edit, edit.tick()))
    }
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

    /// The most content the map shows at once; by default as much as keeps
    /// the viewport outline visible.
    fn map_span(&self, _viewport: Pixels) -> Option<Pixels> {
        None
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
        index: usize,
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

    fn edge_edit(&self, below: bool) -> Option<(usize, EditSpan)> {
        let section = self.view.map_section(self.current);
        let edits = section.edits;
        let body = section.body;
        let conflicts = section.conflicts;
        let index = if below {
            let end = self.projection.end() - body;
            let after = edits.partition_point(|edit| edit.top < end);
            let next = conflicts.partition_point(|&i| i < after);
            conflicts.get(next).copied().unwrap_or(after)
        } else {
            let start = self.projection.start - body;
            let before = edits.partition_point(|edit| edit.bottom <= start);
            let previous = conflicts.partition_point(|&i| i < before);
            conflicts[..previous]
                .last()
                .copied()
                .or_else(|| before.checked_sub(1))?
        };
        Some((index, *edits.get(index)?))
    }

    fn target(&self, ix: usize, index: usize, edit: EditSpan) -> Hit {
        Hit::Edit {
            ix,
            revision: self.view.map_section(ix).revision,
            index,
            edit,
        }
    }

    fn hit(&self, at: Point<Pixels>) -> Hit {
        let map = self.projection;
        if !map.track.contains(&at) {
            return if map.dot_hit(at)
                && let Some((index, edit)) = self.edge_edit(at.y > map.track.bottom())
            {
                self.target(self.current, index, edit)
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
        let mut priority = 0;
        for ix in self.view.map_sections(start, end) {
            let section = self.view.map_section(ix);
            for (index, edit, mark) in section.visible(start, end) {
                let top = section.body + edit.top;
                if map.tick(map.y(top)) != tick {
                    continue;
                }
                let rank = mark.priority();
                let delta = (offset - top.max(map.start)).abs();
                if rank > priority || (rank == priority && delta < distance) {
                    hit = self.target(ix, index, edit);
                    distance = delta;
                    priority = rank;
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

    pub(super) fn cancel_press(&self) {
        self.press.set(None);
    }

    /// Moves the map with content the owner's layout moved by `delta`, so a
    /// correction above the viewport leaves the map where it was.
    pub(super) fn shift(&self, delta: Pixels) {
        if let Some(mut projection) = self.projection.get() {
            projection.start += delta;
            self.projection.set(Some(projection));
        }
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

    /// The map as it was painted last, and what is at a place on it.
    fn hit(&self, view: &V, at: Point<Pixels>) -> Option<(Projection, Hit)> {
        let projection = self.projection.get()?;
        let handle = view.map_handle(self.lane);
        let total = handle.max_offset().y + projection.viewport;
        let guide = Guide::new(view, projection, -handle.offset().y, total);
        Some((projection, guide.hit(at)))
    }

    /// The edit that a click at this place goes to, and where the map is. None
    /// while the map is pressed.
    pub(super) fn edit_at(
        &self,
        view: &V,
        at: Point<Pixels>,
    ) -> Option<(EditSpan, Bounds<Pixels>)> {
        if self.press.get().is_some() || view.map_len() == 0 {
            return None;
        }
        match self.hit(view, at)? {
            (projection, Hit::Edit { edit, .. }) => Some((edit, projection.bounds)),
            (_, Hit::Location(_) | Hit::Inert) => None,
        }
    }

    fn gesture(&self, view: &mut V, event: MinimapEvent, cx: &mut Context<V>) {
        if view.map_len() == 0 || !crate::session_ui::show_marker_map(cx) {
            self.reset();
            return;
        }
        match event {
            MinimapEvent::Press(at) => {
                let Some((projection, click)) = self.hit(view, at) else {
                    return;
                };
                let top = -view.map_handle(self.lane).offset().y;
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
                        Hit::Edit {
                            ix,
                            revision,
                            index,
                            edit,
                        } => {
                            if ix >= view.map_len() {
                                return;
                            }
                            let section = view.map_section(ix);
                            if section.revision == revision
                                && section.edits.get(index) == Some(&edit)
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
                px(0.)..total,
                view.map_span(viewport),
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
