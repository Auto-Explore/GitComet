//! Windows a main or settings window opens for one piece of content, such
//! as an extension's popped-out pane. They draw the title bar and frame of
//! the Settings window, share the main window's app id, and close with the
//! window that opened them.

use super::*;
use crate::kit::window_chrome::{TitleBarState, TitledWindow};
use gitcomet_extension_api::{
    HostError, OnWindowClosed, PopOutWindow, WindowContent, host::PopOutImpl,
};
use gpui::{DisplayId, WindowBounds, WindowDecorations, WindowOptions};
use std::rc::Rc;

const POP_OUT_DEFAULT_WIDTH_PX: f32 = 960.0;
const POP_OUT_DEFAULT_HEIGHT_PX: f32 = 680.0;
const POP_OUT_MIN_WIDTH_PX: f32 = 360.0;
const POP_OUT_MIN_HEIGHT_PX: f32 = 240.0;

/// Runs once when a pop-out closes, with the window that closed and whether
/// the user closed it while it was the active window.
pub(in crate::view) type OnPopOutClosed = Box<dyn FnOnce(gpui::WindowId, bool, &mut App)>;

pub(crate) struct PopOutView {
    window: gpui::WindowId,
    pub(super) title: SharedString,
    content: gpui::AnyView,
    title_bar: TitleBarState,
    closed_while_active: bool,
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

impl PopOutView {
    /// The user asked to close the window, from its title bar or the platform.
    fn note_close_request(&mut self, window: &Window, cx: &App) {
        self.closed_while_active = cx.active_window() == Some(window.window_handle());
    }
}

impl TitledWindow for PopOutView {
    fn title_bar_state(&mut self) -> &mut TitleBarState {
        &mut self.title_bar
    }

    fn close_window(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        self.note_close_request(window, cx);
        window.remove_window();
    }
}

impl Render for PopOutView {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        // The window follows its opener's theme and zoom.
        let theme = AppTheme::current(cx);
        let percent = crate::ui_scale::UiScale::current(cx).percent();
        let decorations = window.window_decorations();
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .when(
                crate::linux_gui_env::LinuxGuiEnvironment::should_render_custom_window_chrome(
                    decorations,
                ),
                |body| {
                    body.child(crate::kit::window_chrome::title_bar(
                        self.title.clone(),
                        theme,
                        window,
                        cx,
                    ))
                },
            )
            .child(div().flex_1().min_h(px(0.0)).child(self.content.clone()));
        let root = div()
            .id("extension_pop_out")
            .debug_selector(|| "extension_pop_out".to_string())
            .size_full()
            .font(crate::font_preferences::current_ui_font(cx))
            .text_color(theme.colors.foreground.primary);
        crate::kit::window_chrome::resizable_frame(
            self,
            root,
            crate::kit::window_chrome::client_side_decoration_inset(percent),
            window,
            cx,
        )
        .child(crate::kit::window_chrome::window_frame(
            theme,
            decorations,
            body.into_any_element(),
            None,
            percent,
        ))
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
        Box::new(move |_, _, cx| on_closed(cx)),
        cx,
    )
    .ok_or(HostError::Unsupported)?;
    Ok(PopOutWindow::new(Rc::new(HostedPopOut { handle })))
}

fn window_options(
    title: SharedString,
    bounds: WindowBounds,
    display_id: Option<DisplayId>,
    min_size: Size<Pixels>,
    focus: bool,
) -> WindowOptions {
    crate::app::with_main_window_background(WindowOptions {
        window_bounds: Some(bounds),
        display_id,
        window_min_size: Some(min_size),
        titlebar: Some(crate::kit::window_chrome::titlebar_options(title)),
        app_id: Some(
            gitcomet_core::identity::current()
                .window_app_id(gitcomet_core::identity::WindowKind::Main),
        ),
        window_decorations: Some(WindowDecorations::Client),
        icon: crate::assets::window_icon(),
        is_movable: true,
        is_resizable: true,
        focus,
        ..Default::default()
    })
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
        // Over the window that opened it, which may be on another display
        // than the primary one.
        None => cx
            .windows()
            .into_iter()
            .find(|window| window.window_id() == main)
            .and_then(|opener| {
                opener
                    .update(cx, |_, window, cx| {
                        crate::app::bounds_centered_over(window, default_size, min_size, cx)
                    })
                    .ok()
            })
            .unwrap_or_else(|| {
                (
                    WindowBounds::Windowed(Bounds::centered(None, default_size, cx)),
                    None,
                )
            }),
    };
    let title: SharedString = format!(
        "{} — {title}",
        gitcomet_core::identity::current().display_name()
    )
    .into();
    let options = window_options(title.clone(), bounds, display_id, min_size, focus);
    let handle = cx
        .open_window(options, move |window, cx| {
            // Renders at its main window's zoom and theme, and changes with them.
            crate::ui_scale::follow_window(cx, window.window_handle().window_id(), main);
            crate::theme::follow_window_theme(cx, window.window_handle().window_id(), main);
            crate::ui_scale::apply_to_window(window, percent);
            let popped = window.window_handle();
            let content = content(window, cx);
            let view = cx.new(|cx| PopOutView {
                window: popped.window_id(),
                title,
                content,
                title_bar: TitleBarState::default(),
                closed_while_active: false,
                on_closed: Some(on_closed),
                _main_closed: cx.on_window_closed(move |cx, closed| {
                    if closed == main {
                        let _ = popped.update(cx, |_, window, _| window.remove_window());
                    }
                }),
                _released: cx.on_release(|this: &mut PopOutView, cx| {
                    if let Some(on_closed) = this.on_closed.take() {
                        on_closed(this.window, this.closed_while_active, cx);
                    }
                }),
            });
            let closing = view.downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                let _ = closing.update(cx, |view, cx| view.note_close_request(window, cx));
                true
            });
            view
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pop_outs_draw_their_own_decorations() {
        let options = window_options(
            "GitComet — Diff".into(),
            WindowBounds::Windowed(Bounds::default()),
            None,
            size(px(POP_OUT_MIN_WIDTH_PX), px(POP_OUT_MIN_HEIGHT_PX)),
            true,
        );
        assert_eq!(
            options.window_decorations,
            Some(WindowDecorations::Client),
            "a compositor without server-side decorations would leave the window bare"
        );
        assert_eq!(
            options.titlebar.and_then(|titlebar| titlebar.title),
            Some("GitComet — Diff".into()),
            "the platform still names the window"
        );
    }
}
