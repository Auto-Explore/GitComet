//! The row of branch type buttons the Start dialog and the Create branch
//! dialog share.

use super::super::{PopoverHost, segment_button, segmented_row};
use crate::theme::AppTheme;
use gitcomet_core::git_flow::config::FlowConfig;
use gitcomet_core::git_flow::next_action::type_label;
use gpui::Window;

/// One button per type, `selected` marked; `id` prefixes each button's id.
pub(super) fn type_pills(
    id: &'static str,
    config: &FlowConfig,
    selected: Option<&str>,
    is_bare: bool,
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
            segment_button(
                format!("{id}_{}", topic.id),
                type_label(&topic.id),
                selected == Some(topic.id.as_str()),
                theme,
            )
            .disabled_when(
                is_bare,
                gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE,
            )
            .on_click(theme, cx, move |this, _e, window, cx| {
                on_pick(this, type_id.clone(), window, cx);
            })
        })
        .collect();
    segmented_row(id, theme, buttons)
}
