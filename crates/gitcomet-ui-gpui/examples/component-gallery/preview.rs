use gitcomet_ui_kit::{
    components::*, paint_hook::on_paint, theme::AppTheme, tooltip_host::TooltipHost,
    ui_scale::UiScale,
};
use gpui::prelude::*;
use gpui::{
    AnyElement, Bounds, Context, Div, FontWeight, MouseDownEvent, MouseMoveEvent, Pixels,
    ScrollHandle, SharedString, Window, anchored, deferred, div, point, px,
};

pub fn dismiss_on_escape<V: 'static>(
    window: &mut Window,
    cx: &mut Context<V>,
    dismiss: fn(&mut V),
) {
    let view = cx.weak_entity();
    window.use_state(cx, move |window, cx| {
        let id = window.window_handle().window_id();
        cx.intercept_keystrokes(move |key, window, cx| {
            if key.keystroke.key == "escape" && window.window_handle().window_id() == id {
                let _ = view.update(cx, |this, cx| {
                    dismiss(this);
                    cx.notify();
                    cx.stop_propagation();
                });
            }
        })
    });
}

pub fn popup<V: 'static>(
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut Context<V>,
    dismiss: fn(&mut V),
    items: impl IntoElement,
) -> AnyElement {
    dismiss_on_escape(window, cx, dismiss);
    let theme = AppTheme::current(cx);
    let scale = UiScale::current(cx);
    let surface = popover_surface(theme)
        .id("example-popup")
        .debug_selector(|| "example-popup".to_owned())
        .w(scale.px(220.))
        .p_1()
        .occlude()
        .on_mouse_down_out(cx.listener(move |this, _: &MouseDownEvent, _, cx| {
            dismiss(this);
            cx.notify();
        }))
        .child(context_menu(theme, items));
    deferred(
        anchored()
            .position(point(bounds.left(), bounds.bottom() + scale.px(4.)))
            .snap_to_window_with_margin(scale.px(8.))
            .child(surface),
    )
    .priority(1)
    .into_any_element()
}

pub fn scroll(
    id: &'static str,
    handle: &ScrollHandle,
    theme: AppTheme,
    content: impl IntoElement,
) -> Div {
    let area = div()
        .id(id)
        .size_full()
        .overflow_y_scroll()
        .track_scroll(handle)
        .pr(Scrollbar::gutter())
        .child(content);
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(gitcomet_ui_kit::restrict_scroll_to_vertical_axis(area))
        .child(
            Scrollbar::new(
                (gpui::ElementId::from("gallery-scroll"), id),
                handle.clone(),
            )
            .render(theme),
        )
}

pub fn column() -> Div {
    div().w_full().min_w_0().flex().flex_col().gap_5()
}

pub fn with_tooltips(content: Div, host: &gpui::Entity<TooltipHost>) -> Div {
    let tooltip = host.clone();
    content
        .child(deferred(host.clone()).priority(2))
        .child(on_paint(move |_, window, _| {
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase == gpui::DispatchPhase::Capture {
                    tooltip.update(cx, |host, cx| host.on_mouse_moved(event.position, cx));
                }
            });
        }))
}

pub fn input(
    options: TextInputOptions,
    text: &'static str,
    cx: &mut gpui::App,
) -> gpui::Entity<TextInput> {
    cx.new(|cx| {
        let mut input = TextInput::new(options, cx);
        input.set_text(text, cx);
        input
    })
}

pub fn row() -> Div {
    div().min_w_0().flex().flex_wrap().items_center().gap_3()
}

pub fn caption(theme: AppTheme, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(theme.ui_text(13.0))
        .text_color(theme.colors.foreground.secondary)
        .child(text.into())
}

pub fn section(
    theme: AppTheme,
    title: &'static str,
    note: &'static str,
    content: impl IntoElement,
) -> Div {
    div()
        .debug_selector(move || title.into())
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(theme.ui_text(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(caption(theme, note)),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .rounded(px(theme.radii.panel))
                .bg(theme.colors.surface.panel)
                .border_1()
                .border_color(theme.colors.stroke.subtle)
                .p_4()
                .child(content),
        )
}

pub fn labeled(
    theme: AppTheme,
    scale: UiScale,
    label: &'static str,
    content: impl IntoElement,
) -> Div {
    row()
        .child(caption(theme, label).w(scale.px(96.0)))
        .child(content)
}
