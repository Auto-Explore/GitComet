//! Unseen elements that run a hook in every frame that draws them.
//!
//! Listeners an element registers on itself are gated on its hitbox. A hook
//! painted this way registers window-level ones instead, so a drag keeps
//! tracking after the pointer leaves the element that started it.

use gpui::{
    App, Bounds, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId,
    IntoElement, LayoutId, Pixels, Style, Styled as _, Window, px,
};

/// A child that tells `hook` the bounds of the element it is put in, from
/// inside that element's id.
pub fn on_prepaint(
    hook: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    gpui::canvas(hook, |_, (), _, _| {}).absolute().inset_0()
}

/// A child that runs `hook` as it is painted, with the bounds of the element
/// it is put in: the time to register window-level listeners.
pub fn on_paint(
    hook: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| {},
        |bounds, (), window, cx| hook(bounds, window, cx),
    )
    .absolute()
    .inset_0()
}

/// [`on_paint`] with a hitbox over the element it is put in, for listeners
/// that also hear the events it is not hovered for.
pub fn on_paint_hitbox(
    hook: impl FnOnce(Hitbox, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    gpui::canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        |_, hitbox, window, cx| hook(hitbox, window, cx),
    )
    .absolute()
    .inset_0()
}

/// What a [`PaintHookElement`] runs in every frame it is painted in.
pub trait PaintHook: 'static {
    fn paint(&mut self, window: &mut Window, cx: &mut App);
}

/// Takes no space and paints nothing; it only runs its hook.
pub struct PaintHookElement<H>(pub H);

impl<H: PaintHook> Element for PaintHookElement<H> {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = px(0.0).into();
        style.size.height = px(0.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0.paint(window, cx);
    }
}
