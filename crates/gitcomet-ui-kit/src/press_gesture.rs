//! Ownership of the mouse press currently in flight.
//!
//! `div().on_click()` pairs press and release itself — gpui only remembers a
//! press that hit the element's own hitbox — so a click handler can never fire
//! for a release that began somewhere else. Hand-rolled `MouseUp` handlers get
//! no such pairing: they run for *any* release over their bounds, whatever the
//! press was doing. Dragging a text selection out of an input and letting go
//! over a commit row used to select that commit.
//!
//! So a gesture owner — text-input drag-selection, a resize handle, a scrollbar
//! thumb — claims the press in its own mouse-*down* handler with
//! [`claim_press`]. The shared canvas click adapter consults
//! [`is_press_claimed`] before acquiring a discrete press.
//!
//! The claim deliberately outlives the release: it is cleared at the *start* of
//! the next press, by [`install_reset`]. Clearing it on the release itself
//! would be too early, because the reset runs in the capture phase and the
//! handlers that read it run in the bubble phase of that same event.
//!
//! Every window that renders `view::window_frame` mounts the reset.
//! Standalone canvas roots also install the discrete-click reset through the
//! shared adapter; ownership never depends on a component's release handler.
//!
//! Discrete controls and canvas hitboxes use `kit::click` for completed-click
//! ownership. Menus obey the same rule; a release never transfers ownership.

use gpui::{
    App, DispatchPhase, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Window, WindowId,
};

/// Set while the press in flight belongs to an element that owns the whole
/// press → drag → release gesture.
#[derive(Default)]
struct PressGesture {
    claimed: bool,
}
crate::global_state!(PressGesture);

/// Live pointer feedback has a shorter lifetime than release ownership. There
/// is one mouse, but only its current window should suppress unrelated hover.
#[derive(Default)]
struct PointerPress {
    window: Option<WindowId>,
}
crate::global_state!(PointerPress);

pub fn pointer_is_down(window: &Window, cx: &App) -> bool {
    cx.try_read_global::<PointerPress>()
        .is_some_and(|press| press.window == Some(window.window_handle().window_id()))
}

pub fn clear_pointer_press(window: &mut Window, cx: &mut App) {
    set_pointer_down(false, window, cx);
}

fn set_pointer_down(down: bool, window: &mut Window, cx: &mut App) {
    let previous = cx
        .try_read_global::<PointerPress>()
        .and_then(|press| press.window);
    let window_id = window.window_handle().window_id();
    let next = if down {
        Some(window_id)
    } else {
        previous.filter(|owner| *owner != window_id)
    };
    if next != previous {
        crate::globals::set(cx, PointerPress { window: next });
    }
}

/// True when the release being handled belongs to another element's gesture.
pub fn is_press_claimed(cx: &App) -> bool {
    cx.try_read_global::<PressGesture>()
        .is_some_and(|state| state.claimed)
        || crate::click::is_pending(cx)
}

/// Claims the press in flight. Call from the gesture owner's own mouse-*down*
/// handler, unconditionally — a double-click that turns into a drag has to be
/// covered too.
pub fn claim_press(cx: &mut App) {
    set_claimed(true, cx);
}

fn set_claimed(claimed: bool, cx: &mut App) {
    if cx
        .try_read_global::<PressGesture>()
        .is_some_and(|state| state.claimed)
        != claimed
    {
        crate::globals::set(cx, PressGesture { claimed });
    }
}

/// Installs the claim resets. Called from the window frame's single root hook.
pub fn install_reset(window: &mut Window) {
    // Capture phase, so the reset lands before the element under the pointer
    // claims the new press in the bubble phase.
    window.on_mouse_event(|event: &MouseDownEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture {
            crate::click::reset(cx);
            set_claimed(false, cx);
            if event.button == MouseButton::Left {
                set_pointer_down(true, window, cx);
            }
        }
    });

    window.on_mouse_event(|event: &MouseUpEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
            clear_pointer_press(window, cx);
        }
    });

    // A move with no button held means the gesture is definitively over.
    // Bounds any claim left stranded by a release the window never saw.
    window.on_mouse_event(|event: &MouseMoveEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture {
            set_pointer_down(event.dragging(), window, cx);
            if event.pressed_button.is_none() {
                crate::click::reset_window(window, cx);
                set_claimed(false, cx);
            }
        }
    });
}
