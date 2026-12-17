use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Window,
};

/// Lays `child` out every frame but prepaints and paints it only while
/// `visible` holds. `visible` is asked during prepaint, after any earlier
/// sibling has prepainted, so it can act on a measurement taken this frame
/// (a text's overflow, a scroll container's extent) without a frame of lag.
pub fn painted_when(visible: impl Fn() -> bool + 'static, child: impl IntoElement) -> PaintedWhen {
    PaintedWhen {
        child: Some(child.into_any_element()),
        visible: Box::new(move |_, _| visible()),
    }
}

/// Lays `child` out every frame but paints it only while it is at least
/// `min_width` wide: a part of a line that gives way is dropped whole once
/// too little of it is left to read.
pub fn painted_when_at_least(min_width: Pixels, child: impl IntoElement) -> PaintedWhen {
    painted_when_bounds(move |bounds| bounds.size.width >= min_width, child)
}

/// [`painted_when`], asked with the bounds layout gave `child`.
pub fn painted_when_bounds(
    visible: impl Fn(Bounds<Pixels>) -> bool + 'static,
    child: impl IntoElement,
) -> PaintedWhen {
    PaintedWhen {
        child: Some(child.into_any_element()),
        visible: Box::new(move |bounds, _| visible(bounds)),
    }
}

/// Keep a fully clipped control out of the hit-test tree and tab order.
/// The control still participates in layout, so it can reappear on resize.
pub fn painted_when_in_view(child: impl IntoElement) -> PaintedWhen {
    PaintedWhen {
        child: Some(child.into_any_element()),
        visible: Box::new(|bounds, window| {
            !bounds.intersect(&window.content_mask().bounds).is_empty()
        }),
    }
}

type Visibility = dyn Fn(Bounds<Pixels>, &Window) -> bool;

pub struct PaintedWhen {
    child: Option<AnyElement>,
    /// Asked with the child's own bounds.
    visible: Box<Visibility>,
}

impl Element for PaintedWhen {
    type RequestLayoutState = AnyElement;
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
        let mut child = self.child.take().expect("conditional child");
        (child.request_layout(window, cx), child)
    }

    fn prepaint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let visible = (self.visible)(bounds, window);
        if visible {
            child.prepaint(window, cx);
        }
        visible
    }

    fn paint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        visible: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if *visible {
            child.paint(window, cx);
        }
    }
}

impl IntoElement for PaintedWhen {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}
