//! The Setup dialog's preset choice.

use super::super::{PopoverHost, popover_scaled_px_fn, segmented_row};
use crate::theme::AppTheme;
use crate::view::components;
use gitcomet_core::git_flow::settings::FlowPreset;
use gpui::div;
use gpui::prelude::*;

pub(super) fn preset_label(preset: FlowPreset) -> &'static str {
    match preset {
        FlowPreset::Classic => "Classic",
        FlowPreset::GitHubFlow => "GitHub flow",
        FlowPreset::GitLabFlow => "GitLab flow",
        FlowPreset::Custom => "Custom",
    }
}

fn preset_id(preset: FlowPreset) -> &'static str {
    match preset {
        FlowPreset::Classic => "git_flow_preset_classic",
        FlowPreset::GitHubFlow => "git_flow_preset_github",
        FlowPreset::GitLabFlow => "git_flow_preset_gitlab",
        FlowPreset::Custom => "git_flow_preset_custom",
    }
}

/// The Classic | GitHub flow | GitLab flow | Custom pill.
pub(super) fn preset_picker(
    selected: FlowPreset,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let scaled_px = popover_scaled_px_fn(cx);
    let presets: Vec<_> = FlowPreset::ALL
        .into_iter()
        .map(|preset| {
            components::Button::new(preset_id(preset), preset_label(preset))
                .borderless()
                .style(components::ButtonStyle::Subtle)
                .selected(preset == selected)
                .selected_bg(theme.colors.interaction.pressed_background)
                .on_click(theme, cx, move |this, _e, window, cx| {
                    this.select_git_flow_preset(preset, window, cx);
                })
        })
        .collect();
    let pill = segmented_row("git_flow_preset", theme, presets);
    div()
        .px_2()
        .py_1()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.foreground.secondary)
                .child("Start from"),
        )
        .child(pill)
        .min_h(scaled_px(24.0))
}
