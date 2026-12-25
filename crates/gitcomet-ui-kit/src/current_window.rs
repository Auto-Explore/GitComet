//! The window being drawn or handling input, for what is looked up with only
//! the app at hand: a window's theme and zoom.
//!
//! GPUI knows it but does not say, so a window announces itself: its root
//! view as it renders, which is before anything in it does, and its frame and
//! the key interceptor as input arrives.

use gpui::{App, Window, WindowId};

struct CurrentWindow(WindowId);
crate::global_state!(CurrentWindow);

/// Makes `window` the current one. The first thing a window's root renders.
pub fn enter(window: &Window, cx: &mut App) {
    let window = window.window_handle().window_id();
    if id(cx) != Some(window) {
        crate::globals::set(cx, CurrentWindow(window));
    }
}

/// The window that last started to draw or to handle input.
pub fn id(cx: &App) -> Option<WindowId> {
    cx.try_global::<CurrentWindow>().map(|current| current.0)
}
