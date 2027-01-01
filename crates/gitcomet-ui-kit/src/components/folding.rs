use super::{PaintedWhen, painted_when_bounds};
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, Window,
};
use std::cell::Cell;
use std::rc::Rc;

/// A part of a wrapping line that folds to a short form when its full form
/// does not fit. The line holds an empty box of the short form's size, the
/// place, and after it the full form, pulled back over the place by a negative
/// margin so the two take the room of one. A full form that wraps off the line
/// leaves the place behind, and the short form is drawn there instead. Layout
/// decides; nothing is measured.
#[derive(Clone, Default)]
pub struct FoldPlace(Rc<Cell<Option<Bounds<Pixels>>>>);

impl FoldPlace {
    /// The box the short form is drawn in, laid out before the full form.
    pub fn mark(&self, place: impl IntoElement) -> PaintedWhen {
        let seen = Rc::clone(&self.0);
        painted_when_bounds(
            move |bounds| {
                seen.set(Some(bounds));
                true
            },
            place,
        )
    }

    /// `full` where the line put it, or `short` at the place once `full` has
    /// wrapped onto a later line. Only the one drawn is prepainted, so only
    /// it takes clicks.
    pub fn fold(&self, full: impl IntoElement, short: impl IntoElement) -> Folded {
        Folded {
            place: self.clone(),
            forms: Some((full.into_any_element(), short.into_any_element())),
        }
    }
}

pub struct Folded {
    place: FoldPlace,
    forms: Option<(AnyElement, AnyElement)>,
}

impl Element for Folded {
    type RequestLayoutState = (AnyElement, AnyElement);
    /// Whether the short form is the one drawn.
    type PrepaintState = bool;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let (mut full, short) = self.forms.take().expect("folded forms");
        (full.request_layout(window, cx), (full, short))
    }

    fn prepaint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (full, short): &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        match self.place.0.get() {
            Some(place) if bounds.top() >= place.bottom() => {
                short.prepaint_as_root(
                    place.origin,
                    place.size.map(AvailableSpace::Definite),
                    window,
                    cx,
                );
                true
            }
            _ => {
                full.prepaint(window, cx);
                false
            }
        }
    }

    fn paint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        (full, short): &mut Self::RequestLayoutState,
        folded: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if *folded {
            short.paint(window, cx);
        } else {
            full.paint(window, cx);
        }
    }
}

impl IntoElement for Folded {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::prelude::*;
    use gpui::{Context, Render, div, px};

    /// A wrapping line: a lead that keeps 50px, then a part 100px wide whole
    /// and 20px wide folded.
    struct Line {
        width: Pixels,
    }

    impl Render for Line {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let fold = FoldPlace::default();
            let gap = px(4.0);
            div()
                .debug_selector(|| "line".to_string())
                .w(self.width)
                .h(px(20.0))
                .flex()
                .flex_wrap()
                .content_start()
                .overflow_hidden()
                .gap_x(gap)
                .gap_y(px(0.0))
                .child(
                    div()
                        .debug_selector(|| "lead".to_string())
                        .flex_1()
                        .min_w(px(50.0))
                        .h_full(),
                )
                .child(fold.mark(div().flex_none().w(px(20.0)).h_full()))
                .child(
                    fold.fold(
                        div()
                            .debug_selector(|| "full".to_string())
                            .flex_none()
                            .w(px(100.0))
                            .h_full()
                            .ml(-(px(20.0) + gap)),
                        div().debug_selector(|| "short".to_string()).size_full(),
                    ),
                )
        }
    }

    fn drawn(cx: &mut gpui::TestAppContext, width: f32) -> [Option<Bounds<Pixels>>; 4] {
        let (_view, cx) = cx.add_window_view(|_window, _cx| Line { width: px(width) });
        crate::test_support::redraw(cx);
        ["line", "lead", "full", "short"].map(|part| cx.debug_bounds(part))
    }

    /// With room for the full form, it lies over its place and ends the line;
    /// the two take the room of the full form alone.
    #[gpui::test]
    fn a_full_form_that_fits_covers_its_place(cx: &mut gpui::TestAppContext) {
        let [line, lead, full, short] = drawn(cx, 200.0);
        let (line, lead, full) = (line.unwrap(), lead.unwrap(), full.unwrap());
        assert_eq!(short, None);
        assert_eq!(full.right(), line.right());
        assert_eq!(full.size.width, px(100.0));
        assert_eq!(lead.right() + px(4.0), full.left());
    }

    /// Without room for it, the full form is not drawn, the short form is
    /// drawn at the place, and the lead gets the room that frees.
    #[gpui::test]
    fn a_full_form_that_wraps_away_leaves_the_short_form_at_its_place(
        cx: &mut gpui::TestAppContext,
    ) {
        let [line, lead, full, short] = drawn(cx, 150.0);
        let (line, lead, short) = (line.unwrap(), lead.unwrap(), short.unwrap());
        assert_eq!(full, None);
        assert_eq!(short.size, gpui::size(px(20.0), px(20.0)));
        assert_eq!(short.right(), line.right());
        assert_eq!(short.top(), line.top());
        assert_eq!(lead.right() + px(4.0), short.left());
    }
}
