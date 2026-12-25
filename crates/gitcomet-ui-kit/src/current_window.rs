//! The window being drawn or handling input, for what is looked up with only
//! the app at hand: a window's theme and zoom.
//!
//! GPUI knows it but does not say, so a window announces itself: its root
//! view as it renders, which is before anything in it does, and its frame and
//! the key interceptor as input arrives.

use gpui::{
    AnyWindowHandle, App, DispatchPhase, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ScrollEvent,
    Window, WindowId,
};

struct CurrentWindow(WindowId);
crate::global_state!(CurrentWindow);

/// Makes `window` the current one. The first thing a window's root does when
/// it renders, and what opens a window does before it builds that root.
pub fn enter(window: &Window, cx: &mut App) {
    let window = window.window_handle().window_id();
    if id(cx) != Some(window) {
        crate::globals::set(cx, CurrentWindow(window));
    }
}

/// Makes the window the current one whenever the pointer does something in it.
/// [`crate::window_chrome::window_frame`] installs this before its content.
pub(crate) fn follow_pointer(window: &mut Window) {
    fn on<E: gpui::MouseEvent>(window: &mut Window) {
        window.on_mouse_event(|_: &E, phase, window, cx| {
            if phase == DispatchPhase::Capture {
                enter(window, cx);
            }
        });
    }
    on::<MouseDownEvent>(window);
    on::<MouseUpEvent>(window);
    on::<MouseMoveEvent>(window);
    on::<ScrollEvent>(window);
}

/// The window that last started to draw or to handle input.
pub fn id(cx: &App) -> Option<WindowId> {
    cx.try_global::<CurrentWindow>().map(|current| current.0)
}

/// The window an app-wide action came from, else the focused one. Only for the
/// action's own handler, which gpui does not tell: another window can be focused.
pub fn dispatching(cx: &mut App) -> Option<AnyWindowHandle> {
    // GPUI lends a window out while it handles an action, and refuses to update
    // one that is lent out.
    cx.windows()
        .into_iter()
        .find(|window| window.update(cx, |_, _, _| ()).is_err())
        .or_else(|| cx.active_window())
}
