//! A virtualized list of rows whose heights differ but are known up front.
//!
//! Rows sit at the tops of a prefix table and only rows overlapping the
//! viewport are built, found by binary search. `uniform_list` stays the list
//! for rows of one height; this one shares its scroll handle so scrollbars,
//! deferred scrolls and saved offsets work the same.

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, DeferredScrollToItem, Element, ElementId,
    GlobalElementId, Hitbox, InspectorElementId, InteractiveElement, Interactivity, IntoElement,
    ItemSize, LayoutId, Overflow, Pixels, Point, ScrollStrategy, Size, StatefulInteractiveElement,
    StyleRefinement, Styled, UniformListScrollHandle, Window, point, px, size,
};
use std::{ops::Range, rc::Rc};

/// `tops[ix]` is row `ix`'s top and the last entry is the content height, so
/// it holds one more value than there are rows, none decreasing.
pub fn variable_height_list<R: IntoElement>(
    id: impl Into<ElementId>,
    tops: Rc<[Pixels]>,
    scroll_handle: &UniformListScrollHandle,
    render_rows: impl 'static + Fn(Range<usize>, &mut Window, &mut App) -> Vec<R>,
) -> VariableHeightList {
    assert!(!tops.is_empty(), "row tops end with the content height");
    debug_assert!(tops.is_sorted(), "row tops must not decrease");
    let mut interactivity = Interactivity::new();
    interactivity.element_id = Some(id.into());
    interactivity.base_style.overflow.y = Some(Overflow::Scroll);
    VariableHeightList {
        tops,
        render_rows: Box::new(move |range, window, cx| {
            render_rows(range, window, cx)
                .into_iter()
                .map(IntoElement::into_any_element)
                .collect()
        }),
        decorations: Vec::new(),
        interactivity,
        scroll_handle: scroll_handle.clone(),
    }
    .track_scroll(&scroll_handle.0.borrow().base_handle)
}

/// Drawn over the list's rows each frame, e.g. rows pinned to the top.
pub trait VariableHeightListDecoration {
    /// `bounds` is the viewport shifted by `scroll_offset`, as rows are.
    fn compute(
        &self,
        visible_range: Range<usize>,
        bounds: Bounds<Pixels>,
        scroll_offset: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement;
}

type RenderRows = Box<dyn Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement>>;

pub struct VariableHeightList {
    tops: Rc<[Pixels]>,
    render_rows: RenderRows,
    decorations: Vec<Box<dyn VariableHeightListDecoration>>,
    interactivity: Interactivity,
    scroll_handle: UniformListScrollHandle,
}

impl VariableHeightList {
    pub fn with_decoration(
        mut self,
        decoration: impl VariableHeightListDecoration + 'static,
    ) -> Self {
        self.decorations.push(Box::new(decoration));
        self
    }
}

/// The new scroll top for a deferred scroll, or `None` to stay put.
fn scroll_top_for(
    tops: &[Pixels],
    target: DeferredScrollToItem,
    scroll_top: Pixels,
    viewport_height: Pixels,
) -> Option<Pixels> {
    let row_count = tops.len() - 1;
    let ix = target.item_index.min(row_count - 1);
    let row_top = tops[ix];
    let row_bottom = tops[ix + 1];
    // `offset` counts rows kept visible above the target.
    let kept_above = row_top - tops[ix.saturating_sub(target.offset)];
    let is_above = row_top < scroll_top + kept_above;
    let is_below = row_bottom > scroll_top + viewport_height;
    if !(target.scroll_strict || is_above || is_below) {
        return None;
    }
    let strategy = match target.strategy {
        ScrollStrategy::Nearest if is_above => ScrollStrategy::Top,
        ScrollStrategy::Nearest if is_below => ScrollStrategy::Bottom,
        strategy => strategy,
    };
    let wanted = match strategy {
        ScrollStrategy::Top => row_top - kept_above,
        ScrollStrategy::Center => {
            let row_center = (row_top + row_bottom) / 2.0;
            let view_center = kept_above + (viewport_height - kept_above) / 2.0;
            row_center - view_center
        }
        ScrollStrategy::Bottom => row_bottom - viewport_height,
        ScrollStrategy::Nearest => return None,
    };
    let max_scroll_top = (tops[row_count] - viewport_height).max(Pixels::ZERO);
    Some(wanted.clamp(Pixels::ZERO, max_scroll_top))
}

/// The rows overlapping `top..bottom`, in content coordinates.
fn visible_range(tops: &[Pixels], top: Pixels, bottom: Pixels) -> Range<usize> {
    let row_tops = &tops[..tops.len() - 1];
    let first = row_tops
        .partition_point(|row_top| *row_top <= top)
        .saturating_sub(1);
    let end = row_tops.partition_point(|row_top| *row_top < bottom);
    first..end.max(first)
}

pub struct FrameState {
    rows: Vec<AnyElement>,
    decorations: Vec<AnyElement>,
}

impl Element for VariableHeightList {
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
        let content_height = self.tops[self.tops.len() - 1];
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
                        let height = match available.height {
                            AvailableSpace::Definite(height) => content_height.min(height),
                            AvailableSpace::MinContent | AvailableSpace::MaxContent => {
                                content_height
                            }
                        };
                        size(width, height)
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
        let content_size = Size {
            width: viewport.size.width,
            height: self.tops[self.tops.len() - 1],
        };
        let deferred_scroll = {
            let mut handle = self.scroll_handle.0.borrow_mut();
            handle.last_item_size = Some(ItemSize {
                item: viewport.size,
                contents: content_size,
            });
            handle.deferred_scroll_to_item.take()
        };

        let tops = &*self.tops;
        let render_rows = &self.render_rows;
        let decorations = &self.decorations;
        let scroll_handle = &self.scroll_handle;
        self.interactivity.prepaint(
            global_id,
            inspector_id,
            bounds,
            content_size,
            window,
            cx,
            |_style, mut scroll_offset, hitbox, window, cx| {
                if tops.len() == 1 {
                    return hitbox;
                }
                if let Some(scroll_top) = deferred_scroll.and_then(|target| {
                    scroll_top_for(tops, target, -scroll_offset.y, viewport.size.height)
                }) {
                    scroll_offset.y = -scroll_top;
                    scroll_handle
                        .0
                        .borrow()
                        .base_handle
                        .set_offset(scroll_offset);
                }
                let visible_range = visible_range(
                    tops,
                    -(scroll_offset.y + padding.top),
                    -scroll_offset.y + viewport.size.height,
                );
                let rows = render_rows(visible_range.clone(), window, cx);
                window.with_content_mask(Some(style.scroll_mask(bounds, rem_size)), |window| {
                    for (mut row, ix) in rows.into_iter().zip(visible_range.clone()) {
                        let top = tops[ix];
                        let available = size(
                            AvailableSpace::Definite(viewport.size.width),
                            AvailableSpace::Definite(tops[ix + 1] - top),
                        );
                        row.layout_as_root(available, window, cx);
                        row.prepaint_at(
                            viewport.origin + scroll_offset + point(Pixels::ZERO, top),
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

impl IntoElement for VariableHeightList {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Styled for VariableHeightList {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.interactivity.base_style
    }
}

impl InteractiveElement for VariableHeightList {
    fn interactivity(&mut self) -> &mut Interactivity {
        &mut self.interactivity
    }
}

impl StatefulInteractiveElement for VariableHeightList {}

#[cfg(test)]
mod tests;
