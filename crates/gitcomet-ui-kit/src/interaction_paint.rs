//! Bridges the ordinary control's interaction state to custom painting. The
//! tracker spans the whole control, so a graph node or badge sees the same
//! hover/press background even when the pointer is over a sibling label.
use super::interaction::{InteractionFeedback, InteractionState, InteractionStyle};
use gpui::{prelude::*, *};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Clone)]
pub struct InteractionPaint {
    style: InteractionStyle,
    state: InteractionState,
    pointer: Rc<RefCell<Option<PointerState>>>,
}

struct PointerState {
    hitbox: Hitbox,
    pressed: Rc<Cell<bool>>,
}

impl InteractionPaint {
    pub fn new(style: InteractionStyle, state: InteractionState) -> Self {
        Self {
            style,
            state,
            pointer: Rc::default(),
        }
    }

    pub fn background(&self, surface: Rgba, window: &Window) -> Rgba {
        let pointer = self.pointer.borrow();
        let feedback = match pointer.as_ref() {
            Some(pointer) if pointer.pressed.get() => InteractionFeedback::Pressed,
            Some(pointer) if pointer.hitbox.is_hovered(window) => InteractionFeedback::Hovered,
            _ => InteractionFeedback::Resting,
        };
        self.style
            .resolved_background(surface, self.state, feedback)
    }

    pub fn apply(&self, control: Stateful<Div>) -> Stateful<Div> {
        // The tracker positions itself over the control: a wrapping div would
        // add a layout node and a `Div` to every row of every list.
        self.style
            .clone()
            .apply(control, self.state)
            .relative()
            .child(Tracker {
                paint: self.clone(),
            })
    }
    /// The pointer tracker alone, without the control it would cover.
    #[cfg(test)]
    pub(crate) fn tracker(&self) -> impl IntoElement {
        Tracker {
            paint: self.clone(),
        }
    }

    /// Apply ordinary control feedback when an existing canvas tracks pointers.
    pub fn apply_with_canvas(&self, control: Stateful<Div>) -> Stateful<Div> {
        self.style.clone().apply(control, self.state)
    }

    /// Reuse the canvas's single hitbox and stable element state.
    pub fn prepaint_canvas(
        &self,
        id: &GlobalElementId,
        bounds: Bounds<Pixels>,
        window: &mut Window,
    ) -> Hitbox {
        let pressed = window.with_element_state(id, |pressed: Option<Rc<Cell<bool>>>, _| {
            let pressed = pressed.unwrap_or_default();
            (pressed.clone(), pressed)
        });
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        *self.pointer.borrow_mut() = Some(PointerState {
            hitbox: hitbox.clone(),
            pressed: pressed.clone(),
        });
        hitbox
    }

    pub fn canvas_hitbox(&self) -> Option<Hitbox> {
        self.pointer
            .borrow()
            .as_ref()
            .map(|pointer| pointer.hitbox.clone())
    }

    /// Install pointer tracking in the canvas's paint phase, including frames
    /// subsequently replayed by GPUI's production view cache.
    pub fn paint_canvas(&self, window: &mut Window) {
        let pointer = self.pointer.borrow();
        let Some(pointer) = pointer.as_ref() else {
            return;
        };
        let hitbox = pointer.hitbox.id;
        let hovered_at_paint = hitbox.is_hovered(window);
        let pressed = pointer.pressed.clone();
        let pressed_on_down = pressed.clone();
        // Press feedback is painted by this view alone: dirty it, not the window.
        let view = window.current_view();
        window.on_mouse_event(move |_: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble
                && !window.default_prevented()
                && hitbox.is_hovered(window)
            {
                pressed_on_down.set(true);
                cx.notify(view);
            }
        });
        let pressed_on_up = pressed.clone();
        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture && pressed_on_up.replace(false) {
                cx.notify(view);
            }
        });
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            let released = event.pressed_button.is_none() && pressed.replace(false);
            if released || (hovered_at_paint && !hitbox.is_hovered(window)) {
                cx.notify(view);
            }
        });
    }
}

struct Tracker {
    paint: InteractionPaint,
}

impl IntoElement for Tracker {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for Tracker {
    type RequestLayoutState = ();
    type PrepaintState = (Hitbox, Rc<Cell<bool>>);

    fn id(&self) -> Option<ElementId> {
        Some("interaction_paint_tracker".into())
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.refine(&StyleRefinement::default().absolute().inset_0().size_full());
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Self::PrepaintState {
        let hitbox =
            self.paint
                .prepaint_canvas(id.expect("paint tracker has an id"), bounds, window);
        let pressed = self
            .paint
            .pointer
            .borrow()
            .as_ref()
            .unwrap()
            .pressed
            .clone();
        (hitbox, pressed)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        pointer: &mut Self::PrepaintState,
        window: &mut Window,
        _: &mut App,
    ) {
        let _ = pointer;
        self.paint.paint_canvas(window);
    }
}
