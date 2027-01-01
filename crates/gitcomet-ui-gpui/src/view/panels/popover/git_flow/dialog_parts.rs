//! Parts the Git Flow dialogs share: notes, the fetch line, an input row, the
//! remote check, the facts a dialog plans from, what stops it and the steps
//! a plan will run.

use super::super::{ConfirmDialog, PopoverHost, input_label};
use super::availability::{COMMAND_PAUSED, branch_names, checked_out_branch, git_flow_paused};
use super::preflight::Review;
use crate::theme::AppTheme;
use crate::view::components::{self, TextInput};
use gitcomet_core::git_flow::config::FlowConfig;
use gitcomet_core::git_flow::facts::{FactsRequest, FlowFacts};
use gitcomet_core::git_flow::plan::{FlowBlocker, FlowPlan, PlanResult};
use gitcomet_core::services::PullMode;
use gitcomet_state::model::{FlowFetchState, FlowPreflight, Loadable, RepoState};
use gitcomet_state::msg::Msg;
use gpui::prelude::*;
use gpui::{Entity, SharedString, div, px};

pub(super) fn note(theme: AppTheme, color: gpui::Rgba, text: impl Into<SharedString>) -> gpui::Div {
    div()
        .px_2()
        .py_0p5()
        .text_size(theme.ui_text(12.0))
        .text_color(color)
        .child(text.into())
}

/// Holds an empty line at a text line's height.
const BLANK_LINE: &str = "\u{a0}";

/// The dialog's fetch, while it runs or after it failed, in a one-line slot
/// each Git Flow dialog keeps just above its steps, so nothing moves as the
/// fetch comes and goes.
pub(super) fn fetch_slot(
    repo: &RepoState,
    config: &FlowConfig,
    review: &Review,
    theme: AppTheme,
) -> gpui::Div {
    if let Some(warning) = review.warning() {
        return div()
            .debug_selector(|| "git_flow_fetch_slot".to_owned())
            .child(
                note(
                    theme,
                    theme.colors.status.warning.foreground,
                    warning.to_owned(),
                )
                .debug_selector(|| "git_flow_preflight_warning".to_owned()),
            );
    }
    let fetch = repo.git_flow_facts.as_ref().map(|asked| &asked.fetch);
    let (color, text) = match fetch {
        Some(FlowFetchState::Running(_)) => (
            theme.colors.foreground.secondary,
            format!("Fetching from {}…", config.remote),
        ),
        Some(FlowFetchState::CheckingRemote(_)) => (
            theme.colors.foreground.secondary,
            format!("Checking for remote {}…", config.remote),
        ),
        _ if matches!(repo.git_flow_preflight, FlowPreflight::Refreshing { .. }) => (
            theme.colors.foreground.secondary,
            "Refreshing branch information…".to_owned(),
        ),
        _ if matches!(review, Review::Checking) => (
            theme.colors.foreground.secondary,
            "Checking Git Flow steps…".to_owned(),
        ),
        Some(FlowFetchState::Failed) => (
            theme.colors.status.warning.foreground,
            format!(
                "Couldn't fetch from {}. The checks use what was fetched before.",
                config.remote
            ),
        ),
        Some(FlowFetchState::Skipped | FlowFetchState::Succeeded) | None => {
            (theme.colors.foreground.secondary, BLANK_LINE.to_owned())
        }
    };
    note(theme, color, text).debug_selector(|| "git_flow_fetch_slot".to_owned())
}

/// The dialog's fetch still runs: the facts shown are the local ones, so
/// nothing runs until they are read again after it.
pub(super) fn fetch_running(repo: &RepoState) -> bool {
    matches!(repo.git_flow_preflight, FlowPreflight::Refreshing { .. })
        || repo
            .git_flow_facts
            .as_ref()
            .is_some_and(|asked| matches!(asked.fetch, FlowFetchState::Running(_)))
}

pub(super) fn field(input: &Entity<TextInput>) -> gpui::Div {
    div()
        .px_2()
        .pb_1()
        .w_full()
        .min_w(px(0.0))
        .child(input.clone())
}

pub(super) fn has_remote(repo: &RepoState, config: &FlowConfig) -> bool {
    repo.git_flow_facts
        .as_ref()
        .and_then(|asked| asked.facts.ready())
        .map_or_else(
            || {
                repo.remotes.ready().is_some_and(|remotes| {
                    remotes.iter().any(|remote| remote.name == config.remote)
                })
            },
            |facts| facts.remote_branches.is_some(),
        )
}

pub(super) fn published_branches<'a>(repo: &'a RepoState, config: &'a FlowConfig) -> Vec<&'a str> {
    branch_names(repo, &config.remote).1.collect()
}

/// What the steps block shows: the plan's steps, or one note in their place.
#[derive(Clone, Copy)]
pub(super) enum Steps<'a> {
    Plan(&'a FlowPlan),
    Note(&'a str),
}

/// "Steps" and one line per step the plan runs, described as it runs them,
/// or the note. The label and lines carry their own inset, so they line up
/// with the dialog's other rows.
pub(super) fn steps_section(
    selector: &'static str,
    steps: Steps<'_>,
    theme: AppTheme,
) -> gpui::Div {
    reserved_steps_section(selector, steps, 1, theme)
}

/// The steps block padded to `reserved_lines` lines, so the dialog keeps its
/// height as the plan comes and goes.
pub(super) fn reserved_steps_section(
    selector: &'static str,
    steps: Steps<'_>,
    reserved_lines: usize,
    theme: AppTheme,
) -> gpui::Div {
    let mut lines: Vec<String> = match steps {
        Steps::Plan(plan) => plan.steps.iter().map(|step| step.describe()).collect(),
        Steps::Note(text) => vec![text.to_owned()],
    };
    let reserved = reserved_lines.max(lines.len());
    lines.resize(reserved, BLANK_LINE.to_owned());
    div()
        .debug_selector(move || selector.to_owned())
        .py_1()
        .flex()
        .flex_col()
        .child(input_label(theme, "Steps").debug_selector(move || format!("{selector}_label")))
        .children(
            lines
                .into_iter()
                .map(|line| note(theme, theme.colors.foreground.secondary, line)),
        )
}

/// What a dialog shows in its steps while its facts are read.
pub(super) const CHECKING: &str = "Checking…";

/// The facts an open dialog plans from, once they arrive for its request.
#[derive(Debug, Eq, PartialEq)]
pub(in crate::view) enum FactsStatus<'a> {
    Checking,
    Unreadable(&'a str),
    Ready(&'a FlowFacts),
}

pub(in crate::view) fn facts_status<'a>(
    repo: &'a RepoState,
    request: &FactsRequest,
) -> FactsStatus<'a> {
    let Some(asked) = repo
        .git_flow_facts
        .as_ref()
        .filter(|asked| asked.request == *request)
    else {
        return FactsStatus::Checking;
    };
    match &asked.facts {
        Loadable::Ready(facts) => FactsStatus::Ready(facts),
        Loadable::Error(message) => FactsStatus::Unreadable(message),
        Loadable::NotLoaded | Loadable::Loading => FactsStatus::Checking,
    }
}

/// A blocker with its fix: Pull for the checked-out branch behind its copy.
pub(super) fn blocker_row(
    blocker: &FlowBlocker,
    repo: &RepoState,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    // Nothing to do is no fault, so it reads calm.
    let color = match blocker {
        FlowBlocker::UpToDate { .. } => theme.colors.foreground.secondary,
        _ => theme.colors.status.danger.foreground,
    };
    let text = note(theme, color, blocker.to_string());
    let pullable = matches!(
        blocker,
        FlowBlocker::BehindRemote { branch, .. } if checked_out_branch(repo) == Some(branch.as_str())
    );
    if !pullable {
        return text;
    }
    let repo_id = repo.id;
    div().flex().items_center().gap_2().child(text).child(
        components::Button::new("git_flow_pull", "Pull").on_click(
            theme,
            cx,
            move |this, _e, window, cx| {
                this.store.dispatch(Msg::Pull {
                    repo_id,
                    mode: PullMode::Default,
                });
                this.close_popover_and_restore_focus(window, cx);
            },
        ),
    )
}

/// The plan a dialog runs: the previewed plan, while no Git Flow command is
/// paused here. Its button and Enter both go by it.
pub(super) fn runnable_plan(
    repo: &RepoState,
    request: &FactsRequest,
    plan: impl FnOnce(&FlowFacts) -> PlanResult,
) -> Option<FlowPlan> {
    if git_flow_paused(repo) || fetch_running(repo) {
        return None;
    }
    match facts_status(repo, request) {
        FactsStatus::Ready(facts) => plan(facts).ok(),
        FactsStatus::Checking | FactsStatus::Unreadable(_) => None,
    }
}

/// A dialog's body once its facts load: the options, then the fetch slot and
/// the steps, the paused command's note or what stops it; before then, the
/// fetch slot and Checking in the steps, or the read's error.
pub(super) fn planned_sections(
    mut dialog: ConfirmDialog,
    review: &Review,
    repo: &RepoState,
    config: &FlowConfig,
    request: &FactsRequest,
    steps_selector: &'static str,
    options: impl FnOnce(&FlowFacts, &mut gpui::Context<PopoverHost>) -> Vec<gpui::AnyElement>,
    plan: impl FnOnce(&FlowFacts) -> PlanResult,
    cx: &mut gpui::Context<PopoverHost>,
) -> ConfirmDialog {
    let theme = AppTheme::current(cx);
    let fetch = fetch_slot(repo, config, review, theme);
    let facts = match facts_status(repo, request) {
        FactsStatus::Ready(facts) => facts,
        FactsStatus::Unreadable(message) => {
            return dialog.section(fetch).section(note(
                theme,
                theme.colors.status.danger.foreground,
                message.to_owned(),
            ));
        }
        FactsStatus::Checking => {
            return dialog.section(fetch).section(steps_section(
                steps_selector,
                Steps::Note(CHECKING),
                theme,
            ));
        }
    };
    for section in options(facts, cx) {
        dialog = dialog.section(section);
    }
    dialog = dialog.divider(theme).section(fetch);
    match plan(facts) {
        Ok(_) if git_flow_paused(repo) => dialog.section(note(
            theme,
            theme.colors.status.danger.foreground,
            COMMAND_PAUSED,
        )),
        Ok(plan) => dialog.section(steps_section(steps_selector, Steps::Plan(&plan), theme)),
        Err(blockers) => {
            for blocker in &blockers {
                dialog = dialog.section(blocker_row(blocker, repo, theme, cx));
            }
            dialog
        }
    }
}
