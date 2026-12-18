use super::super::{
    ConfirmDialog, DIALOG_540_WIDTH, DIALOG_640_WIDTH, PopoverHost, dialog_cancel_button,
};
use super::availability::{COMMAND_PAUSED, NOT_SET_UP, flow_config, git_flow_paused};
use super::dialog_parts::{fetch_running, note};
use super::warnings::{Warning, check_warnings, plan_warnings};
use crate::theme::AppTheme;
use crate::view::components;
use crate::view::{PopoverKind, RepoPopoverKind};
use gitcomet_core::git_flow::plan::{FlowCommand, FlowPlan};
use gitcomet_core::git_flow::preflight::plan_checks;
use gitcomet_state::model::{FlowFetchState, FlowPreflight, Loadable, RepoId, RepoState};
use gitcomet_state::msg::{GitFlowMsg, Msg};
use gitcomet_ui_kit::focus_order;
use gpui::{FocusHandle, ScrollHandle, Window};

pub(super) enum Review {
    Waiting(&'static str),
    Checking,
    Ready(Vec<Warning>),
}

impl Review {
    pub(super) fn for_plan(host: &PopoverHost, repo: &RepoState, plan: Option<&FlowPlan>) -> Self {
        let Some(config) = flow_config(repo) else {
            return Self::Waiting(NOT_SET_UP);
        };
        let Some(asked) = &repo.git_flow_facts else {
            return Self::Waiting("Wait for branch information to load.");
        };
        let facts = match &asked.facts {
            Loadable::Ready(facts) => facts,
            Loadable::Error(_) => return Self::Waiting("Branch information could not be loaded."),
            Loadable::NotLoaded | Loadable::Loading => {
                return Self::Waiting("Wait for branch information to load.");
            }
        };
        if repo.git_flow_facts_rev == host.git_flow.opened_revision || fetch_running(repo) {
            return Self::Waiting("Wait for branch information to refresh.");
        }
        let Some(plan) = plan else {
            return Self::Waiting(if git_flow_paused(repo) {
                COMMAND_PAUSED
            } else {
                "Resolve the issues shown in the Git Flow dialog first."
            });
        };
        let checks = plan_checks(plan);
        let mut warnings = Vec::new();
        if matches!(asked.fetch, FlowFetchState::Failed) {
            warnings.push(Warning::fetch(&config.remote));
        }
        warnings.extend(plan_warnings(plan, facts, &config.remote));
        if !checks.is_empty() {
            match &repo.git_flow_preflight {
                FlowPreflight::Ready {
                    checks: checked,
                    result,
                } if checked.as_ref() == checks => match result {
                    Ok(predictions) => warnings.extend(check_warnings(plan, &checks, predictions)),
                    Err(error) => warnings.push(Warning::unavailable(error)),
                },
                FlowPreflight::Checking {
                    checks: pending, ..
                } if pending.as_ref() == checks => return Self::Checking,
                _ => {
                    host.store.dispatch(Msg::GitFlow(GitFlowMsg::CheckPlan {
                        repo_id: repo.id,
                        revision: repo.git_flow_facts_rev,
                        checks: checks.into(),
                    }));
                    return Self::Checking;
                }
            }
        }
        Self::Ready(warnings)
    }

    pub(super) fn disabled_reason(&self) -> Option<&'static str> {
        match self {
            Self::Waiting(reason) => Some(reason),
            Self::Checking => Some("Wait for Git Flow to check the steps."),
            Self::Ready(_) => None,
        }
    }

    pub(super) fn warning(&self) -> Option<&str> {
        match self {
            Self::Ready(warnings) => warnings.first().map(|w| w.title.as_str()),
            _ => None,
        }
    }

    pub(super) fn label(&self, action: &'static str) -> &'static str {
        if self.warning().is_some() {
            "Review warnings"
        } else {
            action
        }
    }
}

pub(super) struct Confirmation {
    repo_id: RepoId,
    revision: u64,
    flow_revision: u64,
    action: GitFlowMsg,
    title: String,
    warnings: Vec<Warning>,
    scroll: ScrollHandle,
    proceed: FocusHandle,
}

impl Confirmation {
    fn current(&self, host: &PopoverHost) -> bool {
        host.state.repos.iter().any(|repo| {
            repo.id == self.repo_id
                && repo.git_flow_facts_rev == self.revision
                && repo.git_flow_rev == self.flow_revision
                && !git_flow_paused(repo)
        })
    }
}

impl PopoverHost {
    pub(in crate::view::panels::popover) fn dismiss_git_flow_dialog(&mut self) {
        if let Some(PopoverKind::Repo {
            repo_id,
            kind: RepoPopoverKind::GitFlow(_),
        }) = &self.popover
        {
            self.store
                .dispatch(Msg::GitFlow(GitFlowMsg::CancelCheck { repo_id: *repo_id }));
            self.git_flow = super::GitFlowForms::default();
        }
    }

    pub(super) fn submit_git_flow_plan(
        &mut self,
        action: GitFlowMsg,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let (repo_id, plan) = match &action {
            GitFlowMsg::Start { repo_id, plan, .. }
            | GitFlowMsg::Finish { repo_id, plan, .. }
            | GitFlowMsg::Update { repo_id, plan, .. }
            | GitFlowMsg::Integrate { repo_id, plan, .. } => (*repo_id, plan),
            _ => return,
        };
        let Some(repo) = self.state.repos.iter().find(|repo| repo.id == repo_id) else {
            return;
        };
        let Review::Ready(warnings) = Review::for_plan(self, repo, Some(plan)) else {
            return;
        };
        if warnings.is_empty() {
            self.store.dispatch(Msg::GitFlow(action));
            self.close_popover_and_restore_focus(window, cx);
            return;
        }
        let verb = match plan.command {
            FlowCommand::Start { .. } => "starting",
            FlowCommand::Finish { .. } => "finishing",
            FlowCommand::Update { .. } => "updating",
            FlowCommand::Integrate { .. } => "integrating",
        };
        let title = format!("Before {verb} {}", plan.command.branch());
        self.git_flow.confirmation = Some(Box::new(Confirmation {
            repo_id,
            revision: repo.git_flow_facts_rev,
            flow_revision: repo.git_flow_rev,
            action,
            title,
            warnings,
            scroll: ScrollHandle::new(),
            proceed: focus_order::field(cx),
        }));
        window.focus(self.tab_scope.container(), cx);
        cx.notify();
    }

    fn proceed_with_git_flow(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if let Some(confirmation) = self.git_flow.confirmation.take()
            && confirmation.current(self)
        {
            self.store.dispatch(Msg::GitFlow(confirmation.action));
            self.close_popover_and_restore_focus(window, cx);
        } else {
            cx.notify();
        }
    }
}

pub(super) fn confirmation_panel(
    host: &mut PopoverHost,
    repo_id: RepoId,
    cx: &mut gpui::Context<PopoverHost>,
) -> Option<gpui::Div> {
    let confirmation = host.git_flow.confirmation.as_ref()?;
    if repo_id != confirmation.repo_id || !confirmation.current(host) {
        host.git_flow.confirmation = None;
        return None;
    }
    let theme = AppTheme::current(cx);
    let width = if matches!(confirmation.action, GitFlowMsg::Finish { .. }) {
        DIALOG_640_WIDTH
    } else {
        DIALOG_540_WIDTH
    };
    let mut dialog = ConfirmDialog::new(confirmation.title.clone(), width);
    for warning in &confirmation.warnings {
        dialog = dialog
            .section(note(
                theme,
                theme.colors.status.warning.foreground,
                warning.title.clone(),
            ))
            .text(theme, warning.detail.clone());
    }
    let dialog = dialog
        .divider(theme)
        .note(theme, "No workflow steps have run. Cancel to fix these issues first, or proceed with the plan.")
        .scrollable_body(theme, confirmation.scroll.clone());
    Some(
        dialog.render(
            theme,
            dialog_cancel_button(
                "git_flow_preflight_cancel",
                "git_flow_preflight_cancel_hint",
                theme,
                cx,
            ),
            components::Button::new("git_flow_preflight_proceed", "Proceed anyway")
                .focus_handle(confirmation.proceed.clone())
                .style(components::ButtonStyle::Filled)
                .on_click(theme, cx, |this, _e, window, cx| {
                    this.proceed_with_git_flow(window, cx);
                }),
            cx,
        ),
    )
}
