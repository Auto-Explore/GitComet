use super::{
    WINDOW_DEFAULT_HEIGHT_PX, WINDOW_DEFAULT_WIDTH_PX, WINDOW_MIN_HEIGHT_PX, WINDOW_MIN_WIDTH_PX,
    bind_text_input_keys, fit_default_window_size, with_window_appearance,
};
pub use crate::view::components::{
    CommitLinkMenu, LinkTarget, interactive_commit_message, large_file_chip, search_options,
};
use gpui::{App, Bounds, WindowBounds, WindowOptions, px, size};

pub fn bind_keys(cx: &mut App) {
    bind_text_input_keys(cx);
}

pub fn window_options(title: &str, cx: &App) -> WindowOptions {
    let minimum = size(px(WINDOW_MIN_WIDTH_PX), px(WINDOW_MIN_HEIGHT_PX));
    let preferred = size(px(WINDOW_DEFAULT_WIDTH_PX), px(WINDOW_DEFAULT_HEIGHT_PX));
    let bounds = Bounds::centered(None, fit_default_window_size(preferred, minimum, cx), cx);
    with_window_appearance(WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(minimum),
        titlebar: Some(crate::kit::window_chrome::titlebar_options(
            title.to_owned(),
        )),
        icon: crate::assets::window_icon(),
        app_owns_titlebar_drag: true,
        ..Default::default()
    })
}
