use super::super::RepositoryWindow;
use super::form::SettingsForm;
use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use crate::view::components;
use gitcomet_core::git_flow::settings::FlowPreset;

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

fn preset_suffix(preset: SetupPreset) -> &'static str {
    match preset {
        SetupPreset::Shared => "shared",
        SetupPreset::Fixed(FlowPreset::Classic) => "classic",
        SetupPreset::Fixed(FlowPreset::GitHubFlow) => "github",
        SetupPreset::Fixed(FlowPreset::GitLabFlow) => "gitlab",
        SetupPreset::Fixed(FlowPreset::Custom) => "custom",
    }
}

const SETUP_NOTE: &str = "Choose a preset and adjust the branches for this repository.";
const REPLACE_NOTE: &str =
    "Choosing a preset replaces the branch definitions below. Save to apply it.";

/// The Presets button and its menu: the team's `.gitflow` first when setup
/// can start from it, then each fixed preset.
pub(super) fn preset_menu(
    form: &SettingsForm,
    setup: bool,
    theme: AppTheme,
    scale: UiScale,
    cx: &mut gpui::Context<RepositoryWindow>,
) -> gpui::Div {
    let shared = setup && super::shared_config(&form.data).is_some();
    let presets: Vec<SetupPreset> = shared
        .then_some(SetupPreset::Shared)
        .into_iter()
        .chain(FlowPreset::ALL.into_iter().map(SetupPreset::Fixed))
        .collect();
    let label = match form.preset {
        Some(preset) => format!("Preset: {}", preset_label(preset)),
        None => "Presets".to_owned(),
    };
    let choices = presets
        .iter()
        .map(|preset| (preset_suffix(*preset).into(), preset_label(*preset).into()))
        .collect();
    let selected = form
        .preset
        .and_then(|current| presets.iter().position(|preset| *preset == current));
    components::SettingsChoice::menu_button("git_flow_presets", label, choices, selected)
        .open(form.presets_open)
        .note(if setup { SETUP_NOTE } else { REPLACE_NOTE })
        .render(
            theme,
            scale,
            cx,
            |view, open, _, cx| {
                if let Some(form) = view.git_flow.form_mut() {
                    form.presets_open = open;
                }
                cx.notify();
            },
            move |view, index, window, cx| {
                if let Some(form) = view.git_flow.form_mut() {
                    form.presets_open = false;
                }
                view.select_git_flow_preset(presets[index], window, cx);
            },
        )
}
