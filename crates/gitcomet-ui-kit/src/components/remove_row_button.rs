//! The hover-revealed remove cross a row carries at its trailing edge.

use super::{ControlInteractionExt, InteractionState, InteractionStyle};
use crate::interaction::ControlActivation;
use crate::theme::AppTheme;
use crate::tooltip_host::TooltipHost;
use crate::ui_scale::UiScale;
use gpui::prelude::*;
use gpui::{ClickEvent, MouseMoveEvent, SharedString, WeakEntity, Window, div, px};
use std::sync::Arc;

pub type OnRemoveFn<V> = dyn Fn(&mut V, usize, &mut Window, &mut gpui::Context<V>) + 'static;

/// A row's hover-revealed remove cross. `id_prefix` names its element id and
/// debug selector (`{id_prefix}_{index}`); the row must set `.group(row_group)`.
#[allow(clippy::too_many_arguments)]
pub fn remove_row_button<V: 'static>(
    id_prefix: &'static str,
    theme: AppTheme,
    ui_scale: UiScale,
    index: usize,
    row_group: SharedString,
    always_visible: bool,
    tooltip: Option<SharedString>,
    tooltip_host: Option<WeakEntity<TooltipHost>>,
    on_remove: Arc<OnRemoveFn<V>>,
    cx: &gpui::Context<V>,
) -> impl IntoElement {
    let scaled_px = crate::ui_scale::scaler(ui_scale);
    let tooltip_for_move = tooltip.clone();
    let host_for_move = tooltip_host.clone();
    let host_for_hover = tooltip_host;

    div()
        .id((id_prefix, index))
        .debug_selector(move || format!("{id_prefix}_{index}"))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .size(
            ui_scale
                .with_appearance(theme.metrics)
                .row_height(super::REMOVE_BUTTON_SIZE_PX, 32.0),
        )
        .rounded(px(theme.radii.row))
        .when(!always_visible, |button| {
            button
                .invisible()
                .group_hover_style(row_group, |style| style.visible())
        })
        .control_interaction(
            InteractionStyle::destructive(theme),
            InteractionState::default(),
        )
        .child(crate::icons::svg_icon(
            super::REMOVE_BUTTON_ICON,
            theme.colors.status.danger.foreground,
            scaled_px(super::REMOVE_BUTTON_ICON_SIZE_PX),
        ))
        .on_mouse_move(cx.listener(move |_this, event: &MouseMoveEvent, _w, cx| {
            let (Some(host), Some(tooltip)) = (host_for_move.as_ref(), tooltip_for_move.as_ref())
            else {
                return;
            };
            let _ = host.update(cx, |host, cx| {
                host.on_mouse_moved(event.position, cx);
                host.set_tooltip_text_if_changed(Some(tooltip.clone()), cx);
            });
        }))
        .on_hover(cx.listener(move |_this, hovering: &bool, _w, cx| {
            let (false, Some(host), Some(tooltip)) =
                (*hovering, host_for_hover.as_ref(), tooltip.as_ref())
            else {
                return;
            };
            let _ = host.update(cx, |host, cx| {
                host.clear_tooltip_if_matches(tooltip, cx);
            });
        }))
        .on_activate(
            false,
            ControlActivation::Nested,
            cx.listener(move |this, _event: &ClickEvent, window, cx| {
                (on_remove)(this, index, window, cx);
            }),
        )
}
