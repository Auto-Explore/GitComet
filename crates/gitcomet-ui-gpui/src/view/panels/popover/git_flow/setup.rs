//! The Setup dialog's preset choice.

use super::super::{PopoverHost, popover_scaled_px_fn, segment_button, segmented_row};
use crate::theme::AppTheme;
use gitcomet_core::git_flow::settings::FlowPreset;
use gpui::div;
use gpui::prelude::*;

/// Where Setup's rows come from: the committed `.gitflow`, or a preset.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum SetupPreset {
    Shared,
    Fixed(FlowPreset),
}

pub(super) fn preset_label(preset: SetupPreset) -> &'static str {
    match preset {
        SetupPreset::Shared => "From .gitflow",
        SetupPreset::Fixed(FlowPreset::Classic) => "Classic",
        SetupPreset::Fixed(FlowPreset::GitHubFlow) => "GitHub flow",
        SetupPreset::Fixed(FlowPreset::GitLabFlow) => "GitLab flow",
        SetupPreset::Fixed(FlowPreset::Custom) => "Custom",
    }
}

fn preset_id(preset: SetupPreset) -> &'static str {
    match preset {
        SetupPreset::Shared => "git_flow_preset_shared",
        SetupPreset::Fixed(FlowPreset::Classic) => "git_flow_preset_classic",
        SetupPreset::Fixed(FlowPreset::GitHubFlow) => "git_flow_preset_github",
        SetupPreset::Fixed(FlowPreset::GitLabFlow) => "git_flow_preset_gitlab",
        SetupPreset::Fixed(FlowPreset::Custom) => "git_flow_preset_custom",
    }
}

/// The From .gitflow | Classic | GitHub flow | GitLab flow | Custom pill;
/// From .gitflow leads when the repository has the file.
pub(super) fn preset_picker(
    selected: SetupPreset,
    shared: bool,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let scaled_px = popover_scaled_px_fn(cx);
    let presets: Vec<_> = shared
        .then_some(SetupPreset::Shared)
        .into_iter()
        .chain(FlowPreset::ALL.into_iter().map(SetupPreset::Fixed))
        .map(|preset| {
            segment_button(
                preset_id(preset),
                preset_label(preset),
                preset == selected,
                theme,
            )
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
