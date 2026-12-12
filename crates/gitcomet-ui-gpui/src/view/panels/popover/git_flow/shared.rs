//! The Settings dialog's `.gitflow` section: how the committed file differs
//! from this clone, "Use the team's settings" with its trust box for paths,
//! and "Save to .gitflow".

use super::super::{PopoverHost, checkbox_row};
use super::form::SettingsForm;
use crate::kit::interaction::ControlActivation;
use crate::theme::AppTheme;
use crate::view::components::{self, ControlInteractionExt as _};
use gitcomet_core::git_flow::shared::{SharedDifference, Sharing};
use gitcomet_core::git_flow::snapshot::SharedSettings;
use gitcomet_state::msg::{GitFlowMsg, Msg};
use gpui::prelude::*;
use gpui::{ClickEvent, SharedString, div};

/// The section lists this many differences, the last line counting the rest.
const SHOWN_DIFFERENCES: usize = 4;
const TEXT_SIZE: f32 = 12.0;
const TRUST_WARNING: &str = "Hooks are scripts from the repository, and the other paths can \
     read or write files on this computer. Tick only if you trust the repository.";

fn line(theme: AppTheme, color: gpui::Rgba, text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(theme.ui_text(TEXT_SIZE))
        .text_color(color)
        .child(text.into())
}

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

/// What the file says against this clone, and the actions on it; `shared`
/// is `None` when the repository has no `.gitflow`.
pub(super) fn section(
    form: &SettingsForm,
    shared: Option<&SharedSettings>,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let secondary = theme.colors.foreground.secondary;
    let summary = match shared {
        None => "No .gitflow yet. Save these settings to it to share them with the team.",
        Some(shared) if shared.differences.is_empty() => "This clone uses the team's .gitflow.",
        Some(_) => "The team's .gitflow differs from this clone:",
    };
    let differs = shared.is_some_and(|shared| !shared.differences.is_empty());
    let mut actions = div().flex().gap_2();
    if differs {
        actions = actions.child(
            components::Button::new("git_flow_use_shared", "Use the team's settings")
                .style(components::ButtonStyle::Outlined)
                .on_click(theme, cx, |this, _e, _window, cx| {
                    this.use_team_git_flow_settings();
                    cx.notify();
                }),
        );
    }
    actions = actions.child(
        components::Button::new("git_flow_save_shared", "Save to .gitflow")
            .style(components::ButtonStyle::Outlined)
            .on_click(theme, cx, |this, _e, _window, cx| {
                this.save_git_flow_shared_file();
                cx.notify();
            }),
    );
    let mut section = div()
        .debug_selector(|| "git_flow_shared".to_string())
        .px_2()
        .py_1()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(line(theme, secondary, summary))
                .child(actions),
        );
    let Some(shared) = shared.filter(|_| differs) else {
        return section;
    };
    section = section.child(differences(&shared.differences, theme));
    let paths = trusted_paths(shared);
    if !paths.is_empty() {
        section = section.child(trust_box(form, &paths, theme, cx));
    }
    section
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
                .map(|text| line(theme, theme.colors.foreground.primary, text)),
        )
}

/// "Use paths from .gitflow", each path it would copy, and the warning.
fn trust_box(
    form: &SettingsForm,
    paths: &[&SharedDifference],
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let checkbox = checkbox_row(
        "git_flow_trust_paths",
        "git_flow_trust_paths",
        "Use paths from .gitflow",
        form.trust_paths,
        &form.trust_focus,
        theme,
        cx,
    )
    .on_activate(
        false,
        ControlActivation::Action,
        cx.listener(|this, _e: &ClickEvent, _w, cx| {
            if let Some(form) = this.git_flow.settings.as_mut() {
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
                    line(
                        theme,
                        theme.colors.foreground.secondary,
                        format!("{} = {}", path.key, value(path.file.as_deref())),
                    )
                }))
                .child(line(
                    theme,
                    theme.colors.status.warning.foreground,
                    TRUST_WARNING,
                )),
        )
}

impl PopoverHost {
    /// Copies the team's settings, with the paths only when the box is
    /// ticked. The dialog stays open and shows the result on reload.
    pub(in crate::view::panels::popover) fn use_team_git_flow_settings(&mut self) {
        let Some(form) = self.git_flow.settings.as_mut() else {
            return;
        };
        let (repo_id, trust) = (form.repo_id, form.trust_paths);
        form.trust_paths = false;
        self.store
            .dispatch(Msg::GitFlow(GitFlowMsg::UseSharedSettings {
                repo_id,
                trust,
            }));
    }

    /// Writes the saved settings to `.gitflow`, for the user to commit.
    pub(in crate::view::panels::popover) fn save_git_flow_shared_file(&mut self) {
        let Some(repo_id) = self.git_flow.settings.as_ref().map(|form| form.repo_id) else {
            return;
        };
        self.store
            .dispatch(Msg::GitFlow(GitFlowMsg::SaveSharedFile { repo_id }));
    }
}
