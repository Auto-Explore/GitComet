//! Parts the Git Flow dialogs share: notes, the fetch line, an input row, the
//! remote check, the facts a dialog plans from, what stops it and the steps
//! a plan will run.

use super::super::{PopoverHost, input_label};
use super::availability::{branch_names, checked_out_branch};
use crate::theme::AppTheme;
use crate::view::components::{self, TextInput};
use gitcomet_core::git_flow::config::FlowConfig;
use gitcomet_core::git_flow::facts::{FactsRequest, FlowFacts};
use gitcomet_core::git_flow::plan::{FlowBlocker, FlowPlan};
use gitcomet_core::services::PullMode;
use gitcomet_state::model::{FlowFetchState, Loadable, RepoState};
use gitcomet_state::msg::Msg;
use gpui::prelude::*;
use gpui::{Entity, Pixels, SharedString, div, px};

pub(super) fn note(theme: AppTheme, color: gpui::Rgba, text: impl Into<SharedString>) -> gpui::Div {
    div()
        .px_2()
        .py_0p5()
        .text_size(theme.ui_text(12.0))
        .text_color(color)
        .child(text.into())
}

/// The dialog's fetch, while it runs or after it failed.
pub(super) fn fetch_note(
    repo: &RepoState,
    config: &FlowConfig,
    theme: AppTheme,
) -> Option<gpui::Div> {
    match repo.git_flow_facts.as_ref().map(|asked| &asked.fetch)? {
        FlowFetchState::Running(_) => Some(note(
            theme,
            theme.colors.foreground.secondary,
            format!("Fetching from {}…", config.remote),
        )),
        FlowFetchState::Failed => Some(note(
            theme,
            theme.colors.status.warning.foreground,
            format!(
                "Couldn't fetch from {}. The checks use what was fetched before.",
                config.remote
            ),
        )),
        FlowFetchState::Skipped | FlowFetchState::Succeeded => None,
    }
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
    repo.remotes
        .ready()
        .is_some_and(|remotes| remotes.iter().any(|remote| remote.name == config.remote))
}

/// The Git Flow remote's branch names, which a dialog's fetch may ask for;
/// `None` without that remote.
pub(super) fn published_branches<'a>(
    repo: &'a RepoState,
    config: &'a FlowConfig,
) -> Option<Vec<&'a str>> {
    has_remote(repo, config).then(|| branch_names(repo, &config.remote).1.collect())
}

/// "Steps" and one line per step the plan runs, described as it runs them.
pub(super) fn steps_section(
    selector: &'static str,
    plan: &FlowPlan,
    theme: AppTheme,
    min_height: Pixels,
) -> gpui::Div {
    div()
        .debug_selector(move || selector.to_owned())
        .px_2()
        .py_1()
        .flex()
        .flex_col()
        .min_h(min_height)
        .child(input_label(theme, "Steps"))
        .children(
            plan.steps
                .iter()
                .map(|step| note(theme, theme.colors.foreground.secondary, step.describe())),
        )
}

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
    let text = note(
        theme,
        theme.colors.status.danger.foreground,
        blocker.to_string(),
    );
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
