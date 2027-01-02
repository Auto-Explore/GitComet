use super::super::RepositoryWindow;
use super::form::SettingsForm;
use crate::kit::interaction::ControlActivation;
use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use crate::view::components::{self, ControlInteractionExt as _, SettingsNoteTone};
use gitcomet_core::git_flow::shared::{SharedDifference, Sharing};
use gitcomet_core::git_flow::snapshot::SharedSettings;
use gitcomet_state::store::repository_settings::GitFlowSettingsChange;
use gpui::prelude::*;
use gpui::{ClickEvent, div};

/// The section lists this many differences, the last line counting the rest.
const SHOWN_DIFFERENCES: usize = 4;
const TRUST_WARNING: &str = "Hooks are scripts from the repository, and the other paths can \
     read or write files on this computer.";

fn value(value: Option<&str>) -> &str {
    value.unwrap_or("not set")
}

/// `key: this clone → .gitflow`.
fn difference_text(difference: &SharedDifference) -> String {
    format!(
        "{}: {} → {}",
        difference.key,
        value(difference.local.as_deref()),
        value(difference.file.as_deref())
    )
}

/// The paths the file would copy, which wait for trust.
fn trusted_paths(shared: &SharedSettings) -> Vec<&SharedDifference> {
    shared
        .differences
        .iter()
        .filter(|difference| difference.sharing == Sharing::Path && difference.file.is_some())
        .collect()
}

pub(super) fn section(
    form: &SettingsForm,
    dirty: bool,
    theme: AppTheme,
    scale: UiScale,
    cx: &mut gpui::Context<RepositoryWindow>,
) -> gpui::Div {
    let shared = form.data.snapshot.shared.as_ref();
    let summary = match shared {
        _ if dirty => "Save or revert before using .gitflow.",
        None => "Save a .gitflow file to share these settings with your team.",
        Some(shared) if shared.differences.is_empty() => "This clone uses the team's .gitflow.",
        Some(_) => "The team's .gitflow differs from this clone.",
    };
    let differs = shared.is_some_and(|shared| !shared.differences.is_empty());
    let mut actions = div().max_w_full().flex().flex_wrap().gap_2();
    if differs {
        let trust = form.trust_paths;
        actions = actions.child(
            components::Button::new("git_flow_use_shared", "Use the team's settings")
                .style(components::ButtonStyle::Outlined)
                .disabled_when(dirty, summary)
                .on_click(theme, cx, move |this, _e, window, cx| {
                    this.save_git_flow(GitFlowSettingsChange::UseShared { trust }, window, cx);
                }),
        );
    }
    actions = actions.child(
        components::Button::new("git_flow_save_shared", "Save to .gitflow")
            .style(components::ButtonStyle::Outlined)
            .disabled_when(dirty, summary)
            .on_click(theme, cx, |this, _e, window, cx| {
                this.save_git_flow(GitFlowSettingsChange::Export, window, cx);
            }),
    );
    let mut section = components::settings_detail_container("git_flow_shared", theme)
        .p_2()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .justify_between()
                .gap_2()
                .child(
                    components::settings_note(summary, SettingsNoteTone::Secondary, theme)
                        .max_w_full()
                        .debug_selector(|| "git_flow_shared_summary".into()),
                )
                .child(actions),
        );
    let framed = |section: gpui::Stateful<gpui::Div>| {
        div()
            .px(scale.px(crate::view::settings_window::repository::SECTION_INSET_PX))
            .child(section)
    };
    let Some(shared) = shared.filter(|_| differs) else {
        return framed(section);
    };
    section = section.child(differences(&shared.differences, theme));
    let paths = trusted_paths(shared);
    if !paths.is_empty() {
        section = section.child(trust_box(form, &paths, theme, scale, cx));
    }
    framed(section)
}

fn differences(differences: &[SharedDifference], theme: AppTheme) -> gpui::Div {
    let overflow = differences.len() > SHOWN_DIFFERENCES;
    let shown = if overflow {
        SHOWN_DIFFERENCES - 1
    } else {
        differences.len()
    };
    let mut lines: Vec<String> = differences
        .iter()
        .take(shown)
        .map(difference_text)
        .collect();
    if overflow {
        lines.push(format!("…and {} more.", differences.len() - shown));
    }
    div()
        .debug_selector(|| "git_flow_shared_differences".to_string())
        .pl_2()
        .flex()
        .flex_col()
        .children(
            lines
                .into_iter()
                .map(|text| components::settings_note(text, SettingsNoteTone::Primary, theme)),
        )
}

/// "Use paths from .gitflow", each path it would copy, and the warning.
fn trust_box(
    form: &SettingsForm,
    paths: &[&SharedDifference],
    theme: AppTheme,
    scale: UiScale,
    cx: &mut gpui::Context<RepositoryWindow>,
) -> gpui::Div {
    let checkbox = components::settings_checkbox_row(
        "git_flow_trust_paths",
        "Use paths from .gitflow",
        "Only enable this for repositories you trust.",
        form.trust_paths,
        theme,
        scale,
    )
    .track_focus(&form.trust_focus)
    .on_activate(
        false,
        ControlActivation::Action,
        cx.listener(|this, _e: &ClickEvent, _w, cx| {
            if let Some(form) = this.git_flow.form_mut() {
                form.trust_paths = !form.trust_paths;
            }
            cx.notify();
        }),
    );
    div()
        .debug_selector(|| "git_flow_trust".to_string())
        .flex()
        .flex_col()
        .child(checkbox)
        .child(
            div()
                .pl_6()
                .flex()
                .flex_col()
                .children(paths.iter().map(|path| {
                    components::settings_note(
                        format!("{} = {}", path.key, value(path.file.as_deref())),
                        SettingsNoteTone::Secondary,
                        theme,
                    )
                }))
                .child(components::settings_note(
                    TRUST_WARNING,
                    SettingsNoteTone::Warning,
                    theme,
                )),
        )
}
