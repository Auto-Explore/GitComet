use super::super::RepositoryWindow;
use crate::theme::AppTheme;
use crate::view::components;
use gitcomet_core::git_flow::settings::FlowPreset;
use gpui::div;
use gpui::prelude::*;

/// Where Setup's rows come from: the committed `.gitflow`, or a preset.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SetupPreset {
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

pub(super) fn preset_picker(
    selected: Option<SetupPreset>,
    shared: bool,
    theme: AppTheme,
    cx: &mut gpui::Context<RepositoryWindow>,
) -> gpui::Div {
    let presets = shared
        .then_some(SetupPreset::Shared)
        .into_iter()
        .chain(FlowPreset::ALL.into_iter().map(SetupPreset::Fixed))
        .map(|preset| {
            components::Button::new(preset_id(preset), preset_label(preset))
                .style(components::ButtonStyle::Outlined)
                .selected(Some(preset) == selected)
                .selected_bg(components::control_open_background(theme))
                .on_click(theme, cx, move |view, _, window, cx| {
                    view.select_git_flow_preset(preset, window, cx)
                })
        });
    div()
        .px_2()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            div()
                .text_size(theme.ui_text(13.0))
                .text_color(theme.colors.foreground.secondary)
                .child("Start from"),
        )
        .children(presets)
}
