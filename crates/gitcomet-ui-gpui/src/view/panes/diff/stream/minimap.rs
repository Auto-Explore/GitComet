mod geometry;
mod paint;
#[cfg(test)]
mod tests;

use super::edits::EditSpan;
use super::{
    App, Bounds, Context, DiffStreamView, DiffViewId, LOADED_MARGIN, Pixels, Point, Range,
    WeakEntity, Window, point, px,
};
use crate::kit::{MinimapEvent, ScrollbarMinimap};
use geometry::Projection;
use std::cell::Cell;
use std::time::{Duration, Instant};

pub(super) struct StreamMinimap {
    owner: WeakEntity<DiffStreamView>,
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
    fn move_frame(&self, stream: &DiffStreamView, grab: Pixels, delta: Pixels) -> Pixels {
        let inset = self.projection.drag_inset(grab, delta);
        if self.drag.is_none_or(|drag| drag.inset != inset) {
            stream.set_map_offset(self.projection.start + inset);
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
        view: DiffViewId,
        edit: EditSpan,
    },
}

struct Guide<'a> {
    stream: &'a DiffStreamView,
    projection: Projection,
    top: Pixels,
    header: Pixels,
    current: usize,
}

impl DiffStreamView {
    pub(super) fn nearby_sections(&self) -> Range<usize> {
        if self.tops.len() != self.sections.len() + 1 || self.search.is_none() {
            return 0..self.sections.len();
        }
        let handle = self.scroll.handle();
        let top = -handle.offset().y;
        let visible = self.visible_at(top, top + handle.bounds().size.height);
        visible.start.saturating_sub(LOADED_MARGIN)
            ..(visible.end + LOADED_MARGIN).min(self.sections.len())
    }

    fn available(&self, top: Pixels, height: Pixels) -> Range<Pixels> {
        let visible = self.visible_at(top, top + height);
        let mut start = visible.start;
        let mut end = visible.end;
        let known = |ix: usize| {
            let section = &self.sections[ix];
            self.placeholder(section).is_some()
                || section.display.uses_media_viewport()
                || (section.live.is_some() && section.measured.is_some())
        };
        while start > visible.start.saturating_sub(LOADED_MARGIN) && known(start - 1) {
            start -= 1;
        }
        while end < (visible.end + LOADED_MARGIN).min(self.sections.len()) && known(end) {
            end += 1;
        }
        self.tops[start]..self.tops[end]
    }

    fn guide(&self, projection: Projection) -> Option<Guide<'_>> {
        let (_, header, _) = self.dimensions?;
        if self.sections.is_empty() || self.sections.len() + 1 != self.tops.len() {
            return None;
        }
        let top = -self.scroll.handle().offset().y;
        let viewed = self.viewed_section();
        let current = if self.tops.get(viewed + 1).is_some_and(|end| *end > top)
            && self.tops[viewed] < top + projection.viewport
        {
            viewed
        } else {
            self.top_section(top).min(self.sections.len() - 1)
        };
        Some(Guide {
            stream: self,
            projection,
            top,
            header,
            current,
        })
    }
}

impl Guide<'_> {
    fn body(&self, ix: usize) -> Pixels {
        self.stream.tops[ix] + self.header
    }

    fn edge_edit(&self, below: bool) -> Option<EditSpan> {
        let edits = self.stream.sections[self.current].edits();
        let body = self.body(self.current);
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
        match self.stream.sections[ix].view() {
            Some(view) => Hit::Edit { ix, view, edit },
            None => Hit::Inert,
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
        for ix in self.stream.visible_at(start, end) {
            let body = self.body(ix);
            let edits = self.stream.sections[ix].edits();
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

impl StreamMinimap {
    pub(super) fn new(owner: WeakEntity<DiffStreamView>) -> Self {
        Self {
            owner,
            projection: Cell::new(None),
            press: Cell::new(None),
        }
    }

    pub(super) fn reset(&self) {
        self.projection.set(None);
        self.press.set(None);
    }

    pub(super) fn autoscroll(&self, stream: &DiffStreamView, window: &Window, cx: &App) {
        let Some(mut press) = self.press.get() else {
            return;
        };
        let Some(drag) = &mut press.drag else { return };
        if !window.is_window_active() {
            self.reset();
            return;
        }
        if drag.velocity == px(0.) {
            return;
        }
        let handle = stream.scroll.handle();
        let top = -handle.offset().y;
        let max = handle.max_offset().y.max(px(0.));
        let (next, moving) = drag.advance(top, cx.background_executor().now(), max);
        if moving {
            window.request_animation_frame();
        }
        if next != top {
            stream.set_map_offset(next);
        }
        self.press.set(Some(press));
    }

    fn drag_to(&self, stream: &DiffStreamView, y: Pixels, cx: &App) {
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
        let inset = press.move_frame(stream, grab, delta);
        press.drag = Some(FrameDrag::at(
            press.projection,
            inset,
            press.drag,
            cx.background_executor().now(),
        ));
        self.press.set(Some(press));
    }

    fn gesture(
        &self,
        stream: &mut DiffStreamView,
        event: MinimapEvent,
        cx: &mut Context<DiffStreamView>,
    ) {
        match event {
            MinimapEvent::Press(at) => {
                let Some(projection) = self.projection.get() else {
                    return;
                };
                let Some(guide) = stream.guide(projection) else {
                    return;
                };
                let click = guide.hit(at);
                let top = guide.top;
                let grabbed = projection.frame(top).contains(&at);
                if grabbed || click != Hit::Inert {
                    stream.cancel_navigation();
                }
                self.press.set(Some(Press {
                    projection,
                    y: at.y,
                    grab: grabbed.then_some(top - projection.start),
                    click,
                    drag: None,
                }));
            }
            MinimapEvent::Drag(at) => self.drag_to(stream, at.y, cx),
            MinimapEvent::Release(at) => {
                let Some(press) = self.press.take() else {
                    return;
                };
                if let Some(grab) = press.grab
                    && press.drag.is_some()
                {
                    press.move_frame(stream, grab, at.y - press.y);
                } else if press.projection.bounds.contains(&at) {
                    match press.click {
                        Hit::Location(top) => stream.set_map_offset(top),
                        Hit::Edit { ix, view, edit } => {
                            if let Some(section) = stream.sections.get(ix)
                                && section.view() == Some(view)
                                && section
                                    .edits()
                                    .binary_search_by_key(&edit.first, |e| e.first)
                                    .is_ok_and(|at| section.edits()[at] == edit)
                            {
                                self.projection.set(None);
                                stream.jump_to_edit(ix, edit, cx);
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

impl ScrollbarMinimap for StreamMinimap {
    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &App) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let stream = owner.read(cx);
        if stream.sections.len() + 1 != stream.tops.len() || stream.sections.is_empty() {
            self.reset();
            return;
        }
        let handle = stream.scroll.handle();
        let top = -handle.offset().y;
        let viewport = handle.bounds().size.height;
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
                stream.available(top, viewport),
                top,
                viewport,
                self.projection.get(),
            )
        };
        self.projection.set(projection);
        if let Some(guide) = projection.and_then(|projection| stream.guide(projection)) {
            guide.paint(|quad| window.paint_quad(quad));
        }
    }

    fn input(&self, event: MinimapEvent, cx: &mut App) {
        let _ = self
            .owner
            .update(cx, |stream, cx| self.gesture(stream, event, cx));
    }
}

impl DiffStreamView {
    fn set_map_offset(&self, top: Pixels) {
        let handle = self.scroll.handle();
        handle.set_offset(point(
            handle.offset().x,
            -top.clamp(px(0.), handle.max_offset().y.max(px(0.))),
        ));
    }

    fn jump_to_edit(&mut self, ix: usize, edit: EditSpan, cx: &mut Context<Self>) {
        let Some(renderer) = self.sections[ix].renderer().cloned() else {
            return;
        };
        self.set_map_offset(self.tops[ix] + self.edit_offset(ix, edit));
        self.note_outside_scroll(cx);
        let section = &self.sections[ix];
        self.active = Some(section.entry.key.clone());
        self.focus_step = self.active.clone();
        self.selection = super::Selection::FollowViewport;
        renderer.update(cx, |pane, cx| {
            pane.clear_diff_text_selection();
            pane.diff_selection_range = None;
            if pane.is_markdown_preview_active() {
                pane.diff_focused_change_block = None;
                pane.diff_selection_anchor = Some(edit.first);
                if let Some((_, heading, _)) = self.dimensions {
                    pane.markdown_interaction.reveal.request_in_section(
                        edit.first,
                        self.tops[ix],
                        heading,
                    );
                }
            } else {
                let target = pane.diff_visual_ix_for_source_visible_ix(edit.first);
                pane.diff_selection_anchor = Some(target);
                pane.diff_focused_change_block =
                    Some(super::super::helpers::state::DiffFocusedChangeBlock {
                        anchor: target,
                        rows: edit.first..edit.end,
                        sides: edit.sides,
                        layout: pane.diff_visible_layout_key(),
                    });
            }
            cx.notify();
        });
    }

    pub(super) fn edit_offset(&self, ix: usize, edit: EditSpan) -> Pixels {
        let Some((pitch, header, viewport)) = self.dimensions else {
            return px(0.);
        };
        let body = viewport - header - self.sections[ix].bottom_gutter;
        let context = (body - pitch).max(px(0.)) * 0.5;
        (edit.top - context).max(px(0.))
    }
}
