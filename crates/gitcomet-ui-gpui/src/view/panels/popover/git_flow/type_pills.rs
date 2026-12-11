//! The row of branch type buttons the Start dialog and the Create branch
//! dialog share.

use super::super::{PopoverHost, segmented_row};
use crate::theme::AppTheme;
use crate::view::components;
use gitcomet_core::git_flow::config::FlowConfig;
use gitcomet_core::git_flow::next_action::type_label;
use gpui::Window;

/// One button per type, `selected` marked; `id` prefixes each button's id.
pub(super) fn type_pills(
    id: &'static str,
    config: &FlowConfig,
    selected: Option<&str>,
    disabled: bool,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
    on_pick: impl Fn(&mut PopoverHost, String, &mut Window, &mut gpui::Context<PopoverHost>)
    + Clone
    + 'static,
) -> gpui::Stateful<gpui::Div> {
    let buttons: Vec<_> = config
        .topics
        .iter()
        .map(|topic| {
            let type_id = topic.id.clone();
            let on_pick = on_pick.clone();
            components::Button::new(format!("{id}_{}", topic.id), type_label(&topic.id))
                .borderless()
                .style(components::ButtonStyle::Subtle)
                .selected(selected == Some(topic.id.as_str()))
                .selected_bg(components::control_open_background(theme))
                .disabled(disabled)
                .on_click(theme, cx, move |this, _e, window, cx| {
                    on_pick(this, type_id.clone(), window, cx);
                })
        })
        .collect();
    segmented_row(id, theme, buttons)
}
