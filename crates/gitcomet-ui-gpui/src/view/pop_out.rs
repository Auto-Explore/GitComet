//! Windows a main or settings window opens for one piece of content, such
//! as an extension's popped-out pane. They take native decorations like the
//! focused difftool, share the main window's app id, and close with the
//! window that opened them.

use super::*;
use gitcomet_extension_api::{
    HostError, OnWindowClosed, PopOutWindow, WindowContent, host::PopOutImpl,
};
use gpui::{TitlebarOptions, WindowBounds, WindowDecorations, WindowOptions};
use std::rc::Rc;

const POP_OUT_DEFAULT_WIDTH_PX: f32 = 960.0;
const POP_OUT_DEFAULT_HEIGHT_PX: f32 = 680.0;
const POP_OUT_MIN_WIDTH_PX: f32 = 360.0;
const POP_OUT_MIN_HEIGHT_PX: f32 = 240.0;

/// Runs once when a pop-out closes, with the window that closed.
pub(in crate::view) type OnPopOutClosed = Box<dyn FnOnce(gpui::WindowId, &mut App)>;

pub(crate) struct PopOutView {
    window: gpui::WindowId,
    content: gpui::AnyView,
    on_closed: Option<OnPopOutClosed>,
    _main_closed: gpui::Subscription,
    _released: gpui::Subscription,
}

pub(in crate::view) fn content<V: Render>(window: &Window, cx: &App) -> Option<Entity<V>> {
    window
        .root::<PopOutView>()
        .flatten()?
        .read(cx)
        .content
        .clone()
        .downcast()
        .ok()
}

impl Render for PopOutView {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        // The window follows its opener's theme.
        let theme = AppTheme::current(cx);
        div()
            .id("extension_pop_out")
            .debug_selector(|| "extension_pop_out".to_string())
            .size_full()
            .bg(theme.colors.surface.canvas)
            .text_color(theme.colors.foreground.primary)
            .child(self.content.clone())
    }
}

/// Opens `content` in a window of its own for an extension of window `main`.
pub(in crate::view) fn open(
    main: gpui::WindowId,
    title: SharedString,
    content: WindowContent,
    on_closed: OnWindowClosed,
    cx: &mut App,
) -> Result<PopOutWindow, HostError> {
    let handle = open_window(
        main,
        title,
        true,
        None,
        content,
        Box::new(move |_, cx| on_closed(cx)),
        cx,
    )
    .ok_or(HostError::Unsupported)?;
    Ok(PopOutWindow::new(Rc::new(HostedPopOut { handle })))
}

/// Opens `content` in a window of its own that follows window `main`'s zoom
/// and theme and closes with it. `focus` gives it the keyboard where the
/// platform lets a window open without it. `on_closed` runs once, however
/// it closes.
pub(in crate::view) fn open_window(
    main: gpui::WindowId,
    title: SharedString,
    focus: bool,
    placement: Option<&session::PortableWindowPlacement>,
    content: WindowContent,
    on_closed: OnPopOutClosed,
    cx: &mut App,
) -> Option<gpui::AnyWindowHandle> {
    let percent = crate::ui_scale::percent_for_window(cx, main);
    let default_size = crate::ui_scale::design_size_from_percent(
        POP_OUT_DEFAULT_WIDTH_PX,
        POP_OUT_DEFAULT_HEIGHT_PX,
        percent,
    );
    let min_size = crate::ui_scale::design_size_from_percent(
        POP_OUT_MIN_WIDTH_PX,
        POP_OUT_MIN_HEIGHT_PX,
        percent,
    );
    let (bounds, display_id) = match placement {
        Some(placement) => crate::app::restored_window_bounds(
            placement,
            default_size,
            min_size,
            crate::workspaces::WorkspaceWindow::ExternalDiff,
            cx,
        ),
        None => (
            WindowBounds::Windowed(Bounds::centered(None, default_size, cx)),
            None,
        ),
    };
    let identity = gitcomet_core::identity::current();
    let options = WindowOptions {
        window_bounds: Some(bounds),
        display_id,
        window_min_size: Some(min_size),
        titlebar: Some(TitlebarOptions {
            title: Some(format!("{} — {title}", identity.display_name()).into()),
            appears_transparent: false,
            traffic_light_position: Some(crate::kit::window_chrome::macos_traffic_light_position()),
        }),
        app_id: Some(identity.window_app_id(gitcomet_core::identity::WindowKind::Main)),
        window_decorations: Some(WindowDecorations::Server),
        icon: crate::assets::window_icon(),
        is_movable: true,
        is_resizable: true,
        focus,
        ..Default::default()
    };
    let handle = cx
        .open_window(options, move |window, cx| {
            // Renders at its main window's zoom and theme, and changes with them.
            crate::ui_scale::follow_window(cx, window.window_handle().window_id(), main);
            crate::theme::follow_window_theme(cx, window.window_handle().window_id(), main);
            crate::ui_scale::apply_to_window(window, percent);
            let popped = window.window_handle();
            let content = content(window, cx);
            cx.new(|cx| PopOutView {
                window: popped.window_id(),
                content,
                on_closed: Some(on_closed),
                _main_closed: cx.on_window_closed(move |cx, closed| {
                    if closed == main {
                        let _ = popped.update(cx, |_, window, _| window.remove_window());
                    }
                }),
                _released: cx.on_release(|this: &mut PopOutView, cx| {
                    if let Some(on_closed) = this.on_closed.take() {
                        on_closed(this.window, cx);
                    }
                }),
            })
        })
        .ok()?;
    Some(handle.into())
}

struct HostedPopOut {
    handle: gpui::AnyWindowHandle,
}

impl PopOutImpl for HostedPopOut {
    fn close(&self, cx: &mut App) {
        let _ = self
            .handle
            .update(cx, |_, window, _| window.remove_window());
    }

    fn is_open(&self, cx: &App) -> bool {
        cx.windows().contains(&self.handle)
    }
}
