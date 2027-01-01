//! The row of branch type buttons the Start dialog and the Create branch
//! dialog share.

use super::super::{PopoverHost, components, popover_ui_scale};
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
    on_pick: impl Fn(&mut PopoverHost, String, &mut Window, &mut gpui::Context<PopoverHost>) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let type_ids: Vec<String> = config.topics.iter().map(|topic| topic.id.clone()).collect();
    let disabled_reason = is_bare.then_some(gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE);
    type_ids
        .iter()
        .fold(components::SegmentedControl::new(id), |control, type_id| {
            control.segment(
                components::Segment::new(format!("{id}_{type_id}"), type_label(type_id))
                    .selected(selected == Some(type_id.as_str()))
                    .disabled_reason(disabled_reason),
            )
        })
        .render(
            theme,
            popover_ui_scale(cx),
            cx,
            move |this, index, window, cx| {
                on_pick(this, type_ids[index].clone(), window, cx);
            },
        )
}
