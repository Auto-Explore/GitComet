//! Pictures of GitComet's windows, for the ignored tests that write them.

use gpui::{AnyWindowHandle, AppContext as _, Bounds, Pixels, TestAppContext};
use std::path::Path;
use std::sync::Arc;

/// An application that draws with a GPU and the fonts of this machine.
pub(crate) fn app() -> TestAppContext {
    TestAppContext::builder()
        .with_assets(Arc::new(crate::assets::GitCometAssets::default()))
        .with_text_system(gpui_platform::current_text_system())
        .with_renderer_factory(gpui_platform::current_headless_renderer)
        .build()
}

/// Where `window` last drew the element with this debug selector.
pub(crate) fn bounds(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    selector: &str,
) -> Option<Bounds<Pixels>> {
    cx.update_window(window, |_, window, _| window.debug_bounds(selector))
        .unwrap()
}

/// Draws `window` again and writes the picture to `path`.
pub(crate) fn save(cx: &mut TestAppContext, window: AnyWindowHandle, path: &Path) {
    cx.run_until_parked();
    cx.update_window(window, |_, window, _| window.refresh())
        .unwrap();
    let picture = cx.capture_screenshot(window).expect("a GPU renderer");
    let [width, height] = [picture.size().width, picture.size().height].map(|side| side.0 as u32);
    let mut pixels = picture.into_bytes();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    image::RgbaImage::from_raw(width, height, pixels)
        .unwrap()
        .save(path)
        .unwrap();
}
