use super::thumb::ThumbTrack;
use super::{DiffRenderer, DiffStreamView, DiffViewMode, VariableHeightListDecoration, components};
use crate::kit::{ScrollbarAxis, ScrollbarDriver};
use gpui::{
    AnyElement, App, Bounds, Pixels, Point, UniformListScrollHandle, WeakEntity, Window, div,
    prelude::*, px,
};
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
struct ThumbDrag {
    offset: Pixels,
    last_jump: Option<Instant>,
}

#[derive(Clone)]
pub(super) struct StreamScroll {
    pub(super) list: UniformListScrollHandle,
    drag: Rc<Cell<Option<ThumbDrag>>>,
    thumb: Rc<Cell<Option<ThumbTrack>>>,
    end_requested: Rc<Cell<bool>>,
}

impl StreamScroll {
    pub(super) fn new() -> Self {
        Self {
            list: UniformListScrollHandle::new(),
            drag: Rc::default(),
            thumb: Rc::default(),
            end_requested: Rc::default(),
        }
    }

    pub(super) fn top(&self) -> Pixels {
        -self.handle().offset().y
    }

    /// The thumb for `top` on the track as last laid out.
    pub(super) fn thumb_at(&self, top: Pixels) -> Option<f32> {
        Some(self.thumb.get()?.fraction(top))
    }

    /// Holds the thumb at `fraction` over the list as just laid out; with no
    /// thumb yet, places it by the offset alone.
    pub(super) fn settle_thumb(&self, fraction: Option<f32>, top: Pixels, max: Pixels) {
        self.thumb.set(Some(match fraction {
            Some(fraction) => ThumbTrack::new(fraction, top, max),
            None => ThumbTrack::exact(top, max),
        }));
    }

    pub(super) fn forget_thumb(&self) {
        self.thumb.set(None);
        self.end_requested.set(false);
    }

    pub(super) fn take_end_request(&self) -> bool {
        self.end_requested.take()
    }

    pub(super) fn handle(&self) -> gpui::ScrollHandle {
        self.list.0.borrow().base_handle.clone()
    }

    pub(super) fn clear_drag(&self) {
        self.drag.set(None);
    }

    pub(super) fn dragging(&self) -> bool {
        self.drag.get().is_some()
    }

    pub(super) fn skipping_viewports(&self, cx: &App) -> bool {
        let Some(mut drag) = self.drag.get() else {
            return false;
        };
        let handle = self.handle();
        let offset = handle.offset().y;
        let now = cx.background_executor().now();
        if (offset - drag.offset).abs() >= handle.bounds().size.height.max(px(1.0)) {
            drag.last_jump = Some(now);
        }
        drag.offset = offset;
        self.drag.set(Some(drag));
        drag.last_jump
            .is_some_and(|jump| now.duration_since(jump) < Duration::from_millis(100))
    }
}

impl ScrollbarDriver for StreamScroll {
    fn max_offset(&self, axis: ScrollbarAxis) -> Pixels {
        self.list.max_offset(axis)
    }

    fn raw_offset(&self, axis: ScrollbarAxis) -> Pixels {
        self.list.raw_offset(axis)
    }

    fn logical_metrics(&self, axis: ScrollbarAxis) -> Option<(f64, f64)> {
        let track = self
            .thumb
            .get()
            .filter(|_| axis == ScrollbarAxis::Vertical)?;
        let viewport = self.handle().bounds().size.height;
        if track.max() <= px(0.) || viewport <= px(0.) {
            return None;
        }
        Some((
            f64::from(track.fraction(self.top())),
            f64::from(viewport / (track.max() + viewport)),
        ))
    }

    fn set_axis_offset(&self, axis: ScrollbarAxis, offset: Pixels) {
        let max = self.list.max_offset(axis);
        let track = self.thumb.get().filter(|_| axis == ScrollbarAxis::Vertical);
        let (Some(track), true) = (track, max > px(0.)) else {
            self.list.set_axis_offset(axis, offset);
            return;
        };
        // A click or drag to the end should follow the last file as it
        // loads, even if the old thumb was held there as the range grew.
        let end = offset.abs() >= max;
        self.end_requested.set(end);
        if end {
            // GPUI rounds the handle's limit, the list keeps the raw size.
            self.list
                .set_axis_offset(axis, -self.handle().max_offset().y);
            return;
        }
        // The scrollbar asks for the thumb's place on the track; the offset
        // under that place comes from the same map that draws the thumb.
        let top = track.offset(offset.abs() / max);
        self.list
            .set_axis_offset(axis, if offset < px(0.) { -top } else { top });
    }

    fn drag_started(&self, axis: ScrollbarAxis) {
        self.drag.set(Some(ThumbDrag {
            offset: self.raw_offset(axis),
            last_jump: None,
        }));
    }

    fn drag_ended(&self, _axis: ScrollbarAxis) {
        self.clear_drag();
    }
}

impl DiffRenderer {
    pub(in crate::view) fn stream_text_viewport(
        &self,
        scale: crate::ui_scale::UiScale,
    ) -> Option<Bounds<Pixels>> {
        let mut viewport = self.stream_scroll()?.bounds();
        let header = super::heading_height(scale.with_appearance(self.theme.metrics));
        viewport.origin.y += header;
        viewport.size.height = (viewport.size.height - header - bottom_gutter(self)).max(px(0.0));
        Some(viewport)
    }
}

/// The file owns horizontal scrolling. The stream places each bar below
/// that file's rows, keeping it in reach when the rows extend past the pane.
pub(super) struct HorizontalScrollbars(pub(super) WeakEntity<DiffStreamView>);

impl VariableHeightListDecoration for HorizontalScrollbars {
    fn compute(
        &self,
        visible: Range<usize>,
        bounds: Bounds<Pixels>,
        scroll_offset: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let mut layer = div().relative().size_full();
        let Some(stream) = self.0.upgrade() else {
            return layer.into_any_element();
        };
        let stream = stream.read(cx);
        let bottom = bounds.size.height - scroll_offset.y;
        let mut remeasure = stream
            .dimensions
            .is_some_and(|(_, _, height)| height != bounds.size.height);
        for ix in visible {
            let Some(section) = stream.sections.get(ix) else {
                break;
            };
            if stream.placeholder(section).is_some() || section.display.uses_media_viewport() {
                continue;
            }
            let Some(renderer) = section.renderer() else {
                continue;
            };
            let pane = renderer.read(cx);
            remeasure |= pane.measured_content_width != Some(bounds.size.width);
            if pane.is_markdown_preview_active() {
                continue;
            }
            let mut gutter = px(0.0);
            // The flow lists have laid out by now. Their bounds include the
            // actual split ratio and exclude the shared vertical scrollbar.
            for (id, handle, height) in visible_columns(pane) {
                gutter = height;
                let column = handle.0.borrow().base_handle.bounds();
                let top = (column.bottom() - bounds.top()).min(bottom - height);
                if top < column.top() - bounds.top() {
                    continue;
                }
                layer = layer.child(
                    div()
                        .id((id, renderer.entity_id()))
                        .absolute()
                        .top(top)
                        .left(column.left() - bounds.left())
                        .w(column.size.width)
                        .h(height)
                        .block_mouse_except_scroll()
                        .bg(stream.theme.colors.surface.canvas)
                        .child(DiffRenderer::render_diff_horizontal_scrollbar(
                            stream.theme,
                            id,
                            handle.clone(),
                            px(0.0),
                        )),
                );
            }
            remeasure |= gutter != section.bottom_gutter;
        }
        if remeasure {
            // The lists discovered overflow during layout. Make room for
            // the tracks before the last rows can rest under them.
            let stream = self.0.clone();
            window.on_next_frame(move |_, cx| {
                let _ = stream.update(cx, |_, cx| cx.notify());
            });
        }
        layer.into_any_element()
    }
}

fn visible_columns(
    pane: &DiffRenderer,
) -> impl Iterator<Item = (&'static str, &UniformListScrollHandle, Pixels)> {
    let unwrapped = !pane.diff_word_wrap && pane.diff_visible_len() > 0;
    let split = pane.diff_view == DiffViewMode::Split;
    let first = if split {
        "diff_split_left_hscrollbar"
    } else {
        "diff_hscrollbar"
    };
    std::iter::once((first, &pane.diff_scroll))
        .chain(split.then_some(("diff_split_right_hscrollbar", &pane.diff_split_right_scroll)))
        .filter(move |_| unwrapped)
        .filter_map(|(id, handle)| {
            let height = components::Scrollbar::visible_gutter(
                handle,
                components::ScrollbarAxis::Horizontal,
            );
            (height > px(0.0)).then_some((id, handle, height))
        })
}

pub(super) fn bottom_gutter(pane: &DiffRenderer) -> Pixels {
    // Split columns share the same strip below the last row.
    visible_columns(pane)
        .next()
        .map(|(_, _, height)| height)
        .unwrap_or_default()
}
