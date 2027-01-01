//! Rows of one height laid out at the list's full height, for a list that
//! scrolls inside another scroller. It builds only the rows its clip shows:
//! `uniform_list` picks rows from its own height, so at full height it would
//! build every row. It scrolls sideways only; the scroller above it owns the
//! vertical scroll.

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId, Hitbox,
    InspectorElementId, InteractiveElement, Interactivity, IntoElement, ItemSize, LayoutId,
    ListHorizontalSizingBehavior, Overflow, Pixels, StatefulInteractiveElement, StyleRefinement,
    Styled, UniformListDecoration, UniformListScrollHandle, Window, point, px, size,
};
use std::ops::Range;

/// A list of `item_count` rows, each `row_pitch` tall, tracking `scroll_handle`
/// for its sideways offset.
pub fn flow_uniform_list<R: IntoElement>(
    id: impl Into<ElementId>,
    item_count: usize,
    row_pitch: Pixels,
    scroll_handle: &UniformListScrollHandle,
    render_rows: impl 'static + Fn(Range<usize>, &mut Window, &mut App) -> Vec<R>,
) -> FlowUniformList {
    let mut interactivity = Interactivity::new();
    interactivity.element_id = Some(id.into());
    interactivity.base_style.restrict_scroll_to_axis = Some(true);
    FlowUniformList {
        item_count,
        row_pitch,
        render_rows: Box::new(move |range, window, cx| {
            render_rows(range, window, cx)
                .into_iter()
                .map(IntoElement::into_any_element)
                .collect()
        }),
        decorations: Vec::new(),
        unconstrained_width: false,
        interactivity,
        scroll_handle: scroll_handle.clone(),
    }
    .track_scroll(&scroll_handle.0.borrow().base_handle)
}

type RenderRows = Box<dyn Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement>>;

pub struct FlowUniformList {
    item_count: usize,
    row_pitch: Pixels,
    render_rows: RenderRows,
    decorations: Vec<Box<dyn UniformListDecoration>>,
    unconstrained_width: bool,
    interactivity: Interactivity,
    scroll_handle: UniformListScrollHandle,
}

impl FlowUniformList {
    pub fn with_decoration(mut self, decoration: impl UniformListDecoration + 'static) -> Self {
        self.decorations.push(Box::new(decoration));
        self
    }

    /// As `uniform_list`'s: `Unconstrained` sizes the rows to the widest of
    /// them and scrolls sideways.
    pub fn with_horizontal_sizing_behavior(
        mut self,
        behavior: ListHorizontalSizingBehavior,
    ) -> Self {
        self.unconstrained_width = matches!(behavior, ListHorizontalSizingBehavior::Unconstrained);
        self.interactivity.base_style.overflow.x =
            self.unconstrained_width.then_some(Overflow::Scroll);
        self
    }

    fn content_height(&self) -> Pixels {
        self.row_pitch * self.item_count as f32
    }

    /// The first row's width at its widest, as `uniform_list` measures it.
    fn measured_row_width(&self, window: &mut Window, cx: &mut App) -> Pixels {
        if self.item_count == 0 {
            return Pixels::ZERO;
        }
        let Some(mut row) = (self.render_rows)(0..1, window, cx).pop() else {
            return Pixels::ZERO;
        };
        row.layout_as_root(
            size(AvailableSpace::MaxContent, AvailableSpace::MinContent),
            window,
            cx,
        )
        .width
    }
}

/// The rows of a list whose top is at `list_top` that overlap
/// `clip_top..clip_bottom`, all in window coordinates.
fn rows_in_clip(
    list_top: Pixels,
    clip_top: Pixels,
    clip_bottom: Pixels,
    row_pitch: Pixels,
    item_count: usize,
) -> Range<usize> {
    if row_pitch <= Pixels::ZERO || clip_bottom <= clip_top {
        return 0..0;
    }
    let row_at = |y: Pixels| ((y - list_top) / row_pitch).max(0.);
    let first = (row_at(clip_top).floor() as usize).min(item_count);
    let end = (row_at(clip_bottom).ceil() as usize).min(item_count);
    first..end.max(first)
}

pub struct FrameState {
    rows: Vec<AnyElement>,
    decorations: Vec<AnyElement>,
}

impl Element for FlowUniformList {
    type RequestLayoutState = FrameState;
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        self.interactivity.element_id.clone()
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let content_height = self.content_height();
        let layout_id = self.interactivity.request_layout(
            global_id,
            inspector_id,
            window,
            cx,
            |style, window, _cx| {
                window.with_text_style(style.text_style().cloned(), |window| {
                    window.request_measured_layout(style, move |known, available, _, _| {
                        let width = known.width.unwrap_or(match available.width {
                            AvailableSpace::Definite(width) => width,
                            AvailableSpace::MinContent | AvailableSpace::MaxContent => px(0.),
                        });
                        size(width, content_height)
                    })
                })
            },
        );
        (
            layout_id,
            FrameState {
                rows: Vec::new(),
                decorations: Vec::new(),
            },
        )
    }

    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        frame: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Hitbox> {
        let style = self
            .interactivity
            .compute_style(global_id, None, window, cx);
        let rem_size = window.rem_size();
        let border = style.border_widths.to_pixels(rem_size);
        let padding = style.padding.to_pixels(bounds.size.into(), rem_size);
        let viewport = Bounds::from_corners(
            bounds.origin + point(border.left + padding.left, border.top + padding.top),
            bounds.bottom_right()
                - point(border.right + padding.right, border.bottom + padding.bottom),
        );
        let content_width = if self.unconstrained_width {
            viewport.size.width.max(self.measured_row_width(window, cx))
        } else {
            viewport.size.width
        };
        let content_size = size(content_width, self.content_height());
        let deferred_scroll = {
            let mut handle = self.scroll_handle.0.borrow_mut();
            handle.last_item_size = Some(ItemSize {
                item: viewport.size,
                contents: content_size,
            });
            handle.deferred_scroll_to_item.take()
        };
        debug_assert!(
            deferred_scroll.is_none(),
            "a flow list scrolls only sideways: reveal its rows through the scroller above it"
        );

        let clip = window.content_mask().bounds;
        let visible_range = rows_in_clip(
            viewport.origin.y,
            clip.origin.y.max(viewport.origin.y),
            clip.bottom().min(viewport.bottom()),
            self.row_pitch,
            self.item_count,
        );
        let row_pitch = self.row_pitch;
        let item_count = self.item_count;
        let unconstrained_width = self.unconstrained_width;
        let render_rows = &self.render_rows;
        let decorations = &self.decorations;
        self.interactivity.prepaint(
            global_id,
            inspector_id,
            bounds,
            content_size,
            window,
            cx,
            |_style, mut scroll_offset, hitbox, window, cx| {
                debug_assert_eq!(
                    scroll_offset.y,
                    Pixels::ZERO,
                    "a flow list scrolls only sideways"
                );
                scroll_offset.y = Pixels::ZERO;
                let rows = render_rows(visible_range.clone(), window, cx);
                window.with_content_mask(Some(style.scroll_mask(bounds, rem_size)), |window| {
                    let row_width = if unconstrained_width {
                        viewport.size.width + scroll_offset.x.abs()
                    } else {
                        viewport.size.width
                    };
                    for (mut row, ix) in rows.into_iter().zip(visible_range.clone()) {
                        row.layout_as_root(
                            size(
                                AvailableSpace::Definite(row_width),
                                AvailableSpace::Definite(row_pitch),
                            ),
                            window,
                            cx,
                        );
                        row.prepaint_at(
                            viewport.origin
                                + scroll_offset
                                + point(Pixels::ZERO, row_pitch * ix as f32),
                            window,
                            cx,
                        );
                        frame.rows.push(row);
                    }
                    let shifted = Bounds::new(viewport.origin + scroll_offset, viewport.size);
                    for decoration in decorations {
                        let mut element = decoration.compute(
                            visible_range.clone(),
                            shifted,
                            scroll_offset,
                            row_pitch,
                            item_count,
                            window,
                            cx,
                        );
                        element.layout_as_root(
                            size(
                                AvailableSpace::Definite(shifted.size.width),
                                AvailableSpace::Definite(shifted.size.height),
                            ),
                            window,
                            cx,
                        );
                        element.prepaint_at(shifted.origin, window, cx);
                        frame.decorations.push(element);
                    }
                });
                hitbox
            },
        )
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        frame: &mut Self::RequestLayoutState,
        hitbox: &mut Option<Hitbox>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.interactivity.paint(
            global_id,
            inspector_id,
            bounds,
            hitbox.as_ref(),
            window,
            cx,
            |_, window, cx| {
                for element in frame.rows.iter_mut().chain(&mut frame.decorations) {
                    element.paint(window, cx);
                }
            },
        )
    }
}

impl IntoElement for FlowUniformList {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Styled for FlowUniformList {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.interactivity.base_style
    }
}

impl InteractiveElement for FlowUniformList {
    fn interactivity(&mut self) -> &mut Interactivity {
        &mut self.interactivity
    }
}

impl StatefulInteractiveElement for FlowUniformList {}

#[cfg(test)]
mod tests;
