//! The Git Flow badge: the checked-out branch's type, opening the menu of
//! what to do next. Only repositories set up for Git Flow show it.

use super::super::popover::git_flow::availability::{checked_out_branch, flow_config};
use super::ActionBarView;
use crate::theme::AppTheme;
use crate::view::components;
use crate::view::{GitFlowPopoverKind, PopoverKind};
use gitcomet_core::git_flow::next_action::badge_label;
use gitcomet_ui_kit::icons::svg_icon;
use gitcomet_ui_kit::tooltip::GitCometTooltipExt as _;
use gpui::SharedString;
use gpui::prelude::*;

const INVOKER: &str = "git_flow_badge";

impl ActionBarView {
    pub(super) fn git_flow_badge(
        &self,
        cx: &mut gpui::Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let repo = self.active_repo()?;
        let theme = AppTheme::current(cx);
        let label = badge_label(flow_config(repo)?, checked_out_branch(repo));
        let repo_id = repo.id;
        let invoker: SharedString = INVOKER.into();
        let icon_size = crate::ui_scale::scaler(crate::ui_scale::current(cx).percent)(14.0);
        Some(
            components::Button::new(INVOKER, label)
                .start_slot(svg_icon(
                    "icons/git_flow.svg",
                    theme.colors.foreground.secondary,
                    icon_size,
                ))
                .style(components::ButtonStyle::Subtle)
                .open(self.active_context_menu_invoker.as_deref() == Some(INVOKER))
                .selected_bg(components::control_open_background(theme))
                .on_click_with_bounds(theme, cx, move |this, _, bounds, window, cx| {
                    this.open_popover_for_bounds(
                        PopoverKind::git_flow(repo_id, GitFlowPopoverKind::NextActionMenu)
                            .invoked_by(invoker.clone()),
                        bounds,
                        window,
                        cx,
                    );
                })
                .debug_selector(|| INVOKER.to_owned())
                .gitcomet_tooltip(theme, "Git Flow".into()),
        )
    }
}
