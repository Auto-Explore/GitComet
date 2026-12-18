use super::super::RepositoryWindow;
use crate::theme::AppTheme;
use crate::view::components;
use gitcomet_core::git_flow::config::FlowProblem;
use gpui::div;
use gpui::prelude::*;

/// What a reader of the settings needs to know about one problem.
pub(super) fn problem_text(problem: &FlowProblem) -> String {
    match problem {
        FlowProblem::InvalidValue { key, value } => {
            format!("{key} has the invalid value \"{value}\".")
        }
        FlowProblem::MissingParent { branch } => format!("{branch} has no parent."),
        FlowProblem::UnknownParent { branch, parent } => {
            format!("{branch} finishes into \"{parent}\", which is not a base branch.")
        }
        FlowProblem::InvalidTypeName { topic } => {
            format!("\"{topic}\" can't name a branch type, so it is left out.")
        }
        FlowProblem::MissingPrefix { topic } => format!("{topic} has no prefix."),
        FlowProblem::DuplicatePrefix { prefix } => {
            format!("The prefix \"{prefix}\" is used twice.")
        }
        FlowProblem::NoBranchDefinitions => {
            "No branches are defined, so git-flow-next's defaults are used.".to_owned()
        }
        FlowProblem::KeysDisagree {
            avh_key,
            avh_value,
            followed,
        } => match followed {
            Some(followed) => format!(
                "git-flow AVH's {avh_key} is \"{avh_value}\", but the settings say \"{followed}\"."
            ),
            None => format!(
                "git-flow AVH's {avh_key} is \"{avh_value}\", which the settings don't use."
            ),
        },
        FlowProblem::MissingBaseBranch { name } => format!("The base branch {name} doesn't exist."),
        FlowProblem::SharedFileUnreadable { message } => {
            format!(".gitflow can't be read: {message}")
        }
        FlowProblem::StateFileUnreadable { message } => {
            format!("The paused Git Flow finish can't be read: {message}")
        }
    }
}

/// The problems, and a button that rewrites git-flow AVH's keys when they
/// disagree with the settings.
pub(super) fn problems(
    problems: &[FlowProblem],
    dirty: bool,
    theme: AppTheme,
    cx: &mut gpui::Context<RepositoryWindow>,
) -> gpui::Div {
    let disagree = problems
        .iter()
        .any(|problem| matches!(problem, FlowProblem::KeysDisagree { .. }));
    div()
        .debug_selector(|| "git_flow_problems".to_string())
        .px_2()
        .py_1()
        .flex()
        .flex_col()
        .gap_1()
        .children(problems.iter().map(|problem| {
            components::settings_note(
                problem_text(problem),
                components::SettingsNoteTone::Warning,
                theme,
            )
        }))
        .when(disagree, |section| {
            section.child(
                div().flex().child(
                    components::Button::new("git_flow_make_match", "Update git-flow AVH's keys")
                        .style(components::ButtonStyle::Outlined)
                        .disabled_when(dirty, "Save or revert your Git Flow changes first.")
                        .on_click(theme, cx, |this, _e, window, cx| {
                            this.submit_git_flow_settings(window, cx);
                        }),
                ),
            )
        })
}
