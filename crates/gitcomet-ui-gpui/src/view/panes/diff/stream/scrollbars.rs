use super::{DiffRenderer, DiffStreamView, DiffViewMode, VariableHeightListDecoration, components};
use gpui::{
    AnyElement, App, Bounds, Pixels, Point, UniformListScrollHandle, WeakEntity, Window, div,
    prelude::*, px,
};
use std::ops::Range;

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
        let mut remeasure = false;
        for ix in visible {
            let Some(section) = stream.sections.get(ix) else {
                break;
            };
            if stream.placeholder(section).is_some() {
                continue;
            }
            let Some(renderer) = section.renderer() else {
                continue;
            };
            let pane = renderer.read(cx);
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
                        .occlude()
                        .bg(stream.theme.colors.surface.canvas)
                        .child(DiffRenderer::render_diff_horizontal_scrollbar(
                            stream.theme,
                            id,
                            handle.clone(),
                            px(0.0),
                            id,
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
                handle.clone(),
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
