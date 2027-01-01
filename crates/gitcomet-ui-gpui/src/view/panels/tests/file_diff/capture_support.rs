//! Shared by the GPU capture tests: wait for the diff pane, draw a frame and
//! save what the window shows.

use super::*;

type CaptureWindow = gpui::WindowHandle<super::super::super::GitCometView>;

const CAPTURE_ROUNDS: usize = 50;

/// Draws until `ready` holds for the diff pane.
pub(in crate::view::panels::tests) fn wait_for_pane(
    cx: &mut gpui::HeadlessAppContext,
    handle: CaptureWindow,
    what: &str,
    ready: impl Fn(&DiffRenderer) -> bool,
) {
    for _ in 0..CAPTURE_ROUNDS {
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, app| {
            let _ = window.draw(app);
        })
        .unwrap();
        let done = handle
            .read_with(cx, |view, app| ready(view.diff_pane().read(app)))
            .unwrap();
        if done {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}

pub(super) fn draw_frame(cx: &mut gpui::HeadlessAppContext, handle: CaptureWindow) {
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, app| {
        window.refresh();
        let _ = window.draw(app);
    })
    .unwrap();
}

/// Draws a frame and saves it to `path`.
pub(super) fn capture(
    cx: &mut gpui::HeadlessAppContext,
    handle: CaptureWindow,
    path: &std::path::Path,
) {
    draw_frame(cx, handle);
    cx.capture_screenshot(handle.into())
        .unwrap()
        .save(path)
        .unwrap();
}
