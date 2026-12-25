//! Windows a main or settings window opens for one piece of content, such
//! as an extension's popped-out pane. They draw the title bar and frame of
//! the Settings window, share the main window's app id, and close with the
//! window that opened them.

use super::*;
use crate::kit::window_chrome::{TitleBarState, TitledWindow};
use gitcomet_extension_api::{
    HostError, OnWindowClosed, PopOutWindow, WindowContent, host::PopOutImpl,
};
use gpui::{DisplayId, WindowBounds, WindowOptions};
use std::cell::Cell;
use std::rc::Rc;

const POP_OUT_DEFAULT_WIDTH_PX: f32 = 960.0;
const POP_OUT_DEFAULT_HEIGHT_PX: f32 = 680.0;
const POP_OUT_MIN_WIDTH_PX: f32 = 360.0;
const POP_OUT_MIN_HEIGHT_PX: f32 = 240.0;

/// Runs once when a pop-out closes, with the window that closed and whether
/// the user closed it while it was the active window.
pub(in crate::view) type OnPopOutClosed = Box<dyn FnOnce(gpui::WindowId, bool, &mut App)>;

pub(crate) struct PopOutView {
    toast_host: Entity<ToastHost>,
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
        crate::kit::current_window::enter(window, cx);
        // The window follows its opener's theme and zoom.
        let theme = AppTheme::current(cx);
        let percent = crate::ui_scale::UiScale::current(cx).percent();
        let decorations = window.window_decorations();
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .when(
                !crate::linux_gui_env::LinuxGuiEnvironment::has_native_title_bar(window),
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
        .child(ToastHost::layer(percent).child(self.toast_host.clone()))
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
    if !cx.windows().iter().any(|window| window.window_id() == main) {
        return Err(HostError::Unsupported);
    }
    let state = Rc::new(Cell::new(HostedState::Opening));
    let opened = state.clone();
    // Whichever comes first: the window closes, or it never opens.
    let on_closed = Rc::new(Cell::new(Some(on_closed)));
    let not_opened = on_closed.clone();
    open_window(
        main,
        title,
        true,
        None,
        content,
        Box::new(move |_, _, cx| {
            if let Some(on_closed) = on_closed.take() {
                on_closed(cx);
            }
        }),
        move |window, cx| match (window, opened.get()) {
            (Some(window), HostedState::Opening) => opened.set(HostedState::Open(window)),
            (Some(window), _) => close(window, cx),
            (None, _) => {
                opened.set(HostedState::Closed);
                if let Some(on_closed) = not_opened.take() {
                    on_closed(cx);
                }
            }
        },
        cx,
    );
    Ok(PopOutWindow::new(Rc::new(HostedPopOut { state })))
}

fn close(window: gpui::AnyWindowHandle, cx: &mut App) {
    let _ = window.update(cx, |_, window, _| window.remove_window());
}

fn window_options(
    title: SharedString,
    bounds: WindowBounds,
    display_id: Option<DisplayId>,
    min_size: Size<Pixels>,
    focus: bool,
) -> WindowOptions {
    crate::app::with_window_appearance(WindowOptions {
        window_bounds: Some(bounds),
        display_id,
        window_min_size: Some(min_size),
        titlebar: Some(crate::kit::window_chrome::titlebar_options(title)),
        app_id: Some(
            gitcomet_core::identity::current()
                .window_app_id(gitcomet_core::identity::WindowKind::Main),
        ),
        icon: crate::assets::window_icon(),
        is_movable: true,
        is_resizable: true,
        focus,
        ..Default::default()
    })
}

/// Opens `content` in a window of its own that follows window `main`'s zoom
/// and theme and closes with it. `focus` gives it the keyboard where the
/// platform lets a window open without it. `opened` gets the window, or
/// `None` when it could not open. `on_closed` runs once, however it closes.
pub(in crate::view) fn open_window(
    main: gpui::WindowId,
    title: SharedString,
    focus: bool,
    placement: Option<&session::PortableWindowPlacement>,
    content: WindowContent,
    on_closed: OnPopOutClosed,
    opened: impl FnOnce(Option<gpui::AnyWindowHandle>, &mut App) + 'static,
    cx: &mut App,
) {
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
    let build = move |window: &mut Window, cx: &mut App| {
        // Renders at its main window's zoom and theme, and changes with them.
        crate::ui_scale::follow_window(cx, window.window_handle().window_id(), main);
        crate::theme::follow_window_theme(cx, window.window_handle().window_id(), main);
        crate::ui_scale::apply_to_window(window, percent);
        let popped = window.window_handle();
        let content = content(window, cx);
        let view = cx.new(|cx| PopOutView {
            toast_host: cx.new(|cx| ToastHost::for_window(window, cx)),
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
    };
    crate::app::open_placed_window(cx, options, build, move |window, cx| {
        let window = window.ok().map(gpui::AnyWindowHandle::from);
        let main_is_open = cx.windows().iter().any(|open| open.window_id() == main);
        // It follows the main window's closing from when it was built on.
        if let Some(window) = window.filter(|_| !main_is_open) {
            close(window, cx);
        }
        opened(window.filter(|_| main_is_open), cx);
    });
}

#[derive(Clone, Copy)]
enum HostedState {
    /// Asked for, and closed at once if its owner closes it before it opens.
    Opening,
    Open(gpui::AnyWindowHandle),
    Closed,
}

struct HostedPopOut {
    state: Rc<Cell<HostedState>>,
}

impl PopOutImpl for HostedPopOut {
    fn close(&self, cx: &mut App) {
        if let HostedState::Open(window) = self.state.replace(HostedState::Closed) {
            close(window, cx);
        }
    }

    fn is_open(&self, cx: &App) -> bool {
        match self.state.get() {
            HostedState::Opening => true,
            HostedState::Open(window) => cx.windows().contains(&window),
            HostedState::Closed => false,
        }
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
            Some(gpui::WindowDecorations::Client),
            "a compositor without server-side decorations would leave the window bare"
        );
        assert_eq!(
            options.titlebar.and_then(|titlebar| titlebar.title),
            Some("GitComet — Diff".into()),
            "the platform still names the window"
        );
    }
}
