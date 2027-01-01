//! The chrome of a window whose title bar holds only its title, such as
//! Settings or a pop-out: the bar, with its drag surface and window controls,
//! and the resize band in the client-side frame around it.

use super::{
    MACOS_TRAFFIC_LIGHTS_SAFE_INSET, TITLE_BAR_HEIGHT, TitleBarDragState, begin_window_move,
    begin_window_resize, client_frame_corner_rounding, controls, cursor_style_for_resize_edge,
    handle_titlebar_double_click, macos_traffic_light_position, resize_edge,
    should_handle_titlebar_double_click, show_titlebar_secondary_menu, titlebar_control_button,
    toggle_window_zoom, window_controls_cluster,
};
use crate::click::PointerClickExt as _;
use crate::interaction::{ControlActivation, ControlInteractionExt as _};
use crate::theme::{AppTheme, with_alpha};
use gpui::prelude::*;
use gpui::{
    AnyElement, ClickEvent, Context, CursorStyle, Decorations, FontWeight, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, ResizeEdge, SharedString, Stateful, TitlebarOptions,
    Window, WindowButton, WindowControlArea, div, px,
};

/// What the chrome keeps between frames.
#[derive(Debug, Default)]
pub struct TitleBarState {
    drag: TitleBarDragState,
    resize_edge: Option<ResizeEdge>,
}

/// The root view of a window that wears this chrome.
pub trait TitledWindow: Sized + 'static {
    fn title_bar_state(&mut self) -> &mut TitleBarState;
    /// What the title bar's close control does.
    fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>);
}

/// The native title bar such a window asks for. Its own bar replaces it:
/// AppKit's traffic lights sit on that bar, and Windows draws no caption over it.
pub fn titlebar_options(title: impl Into<SharedString>) -> TitlebarOptions {
    TitlebarOptions {
        title: Some(title.into()),
        appears_transparent: cfg!(any(target_os = "macos", target_os = "windows")),
        traffic_light_position: cfg!(target_os = "macos").then_some(macos_traffic_light_position()),
    }
}

/// The bar: `title` on a drag surface, then the window controls the user's
/// mode and the desktop's button layout ask for. macOS draws its own controls.
pub fn title_bar<V: TitledWindow>(
    title: impl Into<SharedString>,
    theme: AppTheme,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Stateful<gpui::Div> {
    let is_macos = cfg!(target_os = "macos");
    let header_bg = if window.is_window_active() {
        with_alpha(
            theme.colors.surface.panel,
            if theme.is_dark { 0.98 } else { 0.94 },
        )
    } else {
        theme.colors.surface.panel
    };
    let header_border = if window.is_window_active() {
        theme.colors.stroke.default
    } else {
        with_alpha(theme.colors.stroke.default, 0.7)
    };

    let drag_region = div()
        .id("title_drag")
        .debug_selector(|| "titlebar_drag".to_string())
        .flex_1()
        .h_full()
        .flex()
        .items_center()
        .min_w(px(0.0))
        .px(px(12.0))
        .window_control_area(WindowControlArea::Drag)
        .when(is_macos, |this| this.pl(MACOS_TRAFFIC_LIGHTS_SAFE_INSET))
        .on_activate(
            false,
            ControlActivation::Composite,
            cx.listener(|this: &mut V, e: &ClickEvent, window, cx| {
                this.title_bar_state().drag.clear();
                cx.notify();
                if !should_handle_titlebar_double_click(e.click_count(), e.standard_click()) {
                    return;
                }

                cx.stop_propagation();
                handle_titlebar_double_click(window);
            }),
        )
        .on_pointer_click(
            MouseButton::Right,
            cx.listener(|_this: &mut V, e: &MouseDownEvent, window, cx| {
                show_titlebar_secondary_menu(e.position, window, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this: &mut V, e: &MouseDownEvent, _window, cx| {
                this.title_bar_state()
                    .drag
                    .on_left_mouse_down(e.click_count);
                cx.notify();
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this: &mut V, _e, _window, cx| {
                this.title_bar_state().drag.clear();
                cx.notify();
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this: &mut V, _e, _window, cx| {
                this.title_bar_state().drag.clear();
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(|this: &mut V, _e, window, _cx| {
            if this.title_bar_state().drag.take_move_request() {
                begin_window_move(window);
            }
        }))
        .child(
            div()
                .overflow_hidden()
                .text_size(px(13.0))
                .line_height(px(16.0))
                .font_weight(FontWeight::BOLD)
                .whitespace_nowrap()
                .child(title.into()),
        );

    let is_maximized = window.is_maximized();
    let control_layout = controls::resolve_visibility(
        controls::current(cx).mode,
        cx.button_layout(),
        cfg!(any(target_os = "linux", target_os = "freebsd")),
        window.window_decorations(),
        is_maximized,
    );
    let (left_controls, right_controls) = if is_macos {
        (Vec::new(), Vec::new())
    } else {
        let mut render = |button| window_control(button, is_maximized, theme, cx);
        (
            control_layout
                .left
                .into_iter()
                .flatten()
                .map(&mut render)
                .collect::<Vec<_>>(),
            control_layout
                .right
                .into_iter()
                .flatten()
                .map(render)
                .collect::<Vec<_>>(),
        )
    };
    let has_left_controls = !left_controls.is_empty();
    div()
        .id("title_bar")
        .h(TITLE_BAR_HEIGHT)
        .w_full()
        .flex()
        .items_center()
        .border_b_1()
        .border_color(header_border)
        .bg(header_bg)
        .when_some(
            client_frame_corner_rounding(theme, window),
            |d, rounding| {
                d.when(rounding.top_left, |d| d.rounded_tl(rounding.radius))
                    .when(rounding.top_right, |d| d.rounded_tr(rounding.radius))
            },
        )
        .when(has_left_controls, |this| {
            this.child(
                div()
                    .flex()
                    .items_center()
                    .h_full()
                    .gap(px(4.0))
                    .pl(px(8.0))
                    .children(left_controls),
            )
        })
        .child(drag_region)
        .child(window_controls_cluster(right_controls))
}

fn window_control<V: TitledWindow>(
    button: WindowButton,
    is_maximized: bool,
    theme: AppTheme,
    cx: &mut Context<V>,
) -> AnyElement {
    match button {
        WindowButton::Minimize => titlebar_control_button(
            "win_min_btn",
            "icons/generic_minimize.svg",
            theme.colors.foreground.secondary,
            theme.colors.foreground.primary,
        )
        .id("win_min")
        .debug_selector(|| "titlebar_win_min".to_string())
        .window_control_area(WindowControlArea::Min)
        .on_activate(
            false,
            ControlActivation::Action,
            cx.listener(|_this: &mut V, _e: &ClickEvent, window, cx| {
                cx.stop_propagation();
                window.minimize_window();
            }),
        )
        .into_any_element(),
        WindowButton::Maximize => titlebar_control_button(
            "win_max_btn",
            if is_maximized {
                "icons/generic_restore.svg"
            } else {
                "icons/generic_maximize.svg"
            },
            theme.colors.foreground.secondary,
            theme.colors.foreground.primary,
        )
        .id("win_max")
        .debug_selector(|| "titlebar_win_max".to_string())
        .window_control_area(WindowControlArea::Max)
        .on_activate(
            false,
            ControlActivation::Action,
            cx.listener(|_this: &mut V, _e: &ClickEvent, window, cx| {
                cx.stop_propagation();
                toggle_window_zoom(window);
                cx.notify();
            }),
        )
        .into_any_element(),
        WindowButton::Close => titlebar_control_button(
            "win_close_btn",
            "icons/generic_close.svg",
            theme.colors.foreground.secondary,
            theme.colors.status.danger.foreground,
        )
        .id("win_close")
        .debug_selector(|| "titlebar_win_close".to_string())
        .window_control_area(WindowControlArea::Close)
        .on_activate(
            false,
            ControlActivation::Action,
            cx.listener(|this: &mut V, _e: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.close_window(window, cx);
            }),
        )
        .into_any_element(),
    }
}

/// Declares the client-side frame's `inset` to the platform, and lets `root`
/// resize the window from it: the cursor shows the edge under the pointer,
/// and a press there starts the resize. A window the platform decorates
/// gets neither.
pub fn resizable_frame<V: TitledWindow, E: InteractiveElement + Styled>(
    view: &mut V,
    root: E,
    inset: Pixels,
    window: &mut Window,
    cx: &mut Context<V>,
) -> E {
    let tiling = match window.window_decorations() {
        Decorations::Client { tiling } => Some(tiling),
        Decorations::Server => None,
    };
    window.set_client_inset(if tiling.is_some() { inset } else { px(0.0) });
    let state = view.title_bar_state();
    if tiling.is_none() {
        state.resize_edge = None;
    }
    let cursor = state
        .resize_edge
        .map(cursor_style_for_resize_edge)
        .unwrap_or(CursorStyle::Arrow);
    let root = root.cursor(cursor).on_mouse_move(cx.listener(
        move |this: &mut V, e: &MouseMoveEvent, window, cx| {
            let next = match window.window_decorations() {
                Decorations::Client { tiling } => {
                    resize_edge(e.position, inset, window.viewport_size(), tiling)
                }
                Decorations::Server => None,
            };
            let state = this.title_bar_state();
            if next != state.resize_edge {
                state.resize_edge = next;
                cx.notify();
            }
        },
    ));
    if tiling.is_none() {
        return root;
    }
    root.on_mouse_down(
        MouseButton::Left,
        cx.listener(move |_this: &mut V, e: &MouseDownEvent, window, cx| {
            let Decorations::Client { tiling } = window.window_decorations() else {
                return;
            };
            let Some(edge) = resize_edge(e.position, inset, window.viewport_size(), tiling) else {
                return;
            };
            cx.stop_propagation();
            begin_window_resize(window, edge);
        }),
    )
}
