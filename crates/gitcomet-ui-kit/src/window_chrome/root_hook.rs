//! A zero-size element that installs window-level mouse listeners from `paint`,
//! so they fire for presses anywhere rather than being gated on a hitbox.
//!
//! Deliberately not `capture_any_mouse_down`: that is gated on the root's
//! hitbox and the hit test stops at the first `occlude()`, so a press inside a
//! centered prompt popover would never reach it.
//!
//! Mount as the *first* child of the window frame. Capture-phase listeners run
//! in registration order, and a deep handler calling `stop_propagation` there
//! would skip the bubble phase entirely.

use gpui::{App, Window};

/// Runs `install` from `paint`, for every frame it is painted in, so whatever
/// listeners it registers are window-level rather than hitbox-gated.
pub struct WindowRootHook {
    install: fn(&mut Window),
}

impl WindowRootHook {
    pub fn new(install: fn(&mut Window)) -> Self {
        Self { install }
    }
}

impl gpui::IntoElement for WindowRootHook {
    type Element = crate::paint_hook::PaintHookElement<Self>;

    fn into_element(self) -> Self::Element {
        crate::paint_hook::PaintHookElement(self)
    }
}

impl crate::paint_hook::PaintHook for WindowRootHook {
    fn paint(&mut self, window: &mut Window, _cx: &mut App) {
        (self.install)(window);
    }
}
