//! The Integrate dialog: merge a base branch into its parent, an optional
//! tag, the push, the fast-forward of stale branches, what stops it, and
//! the steps it will take.

use super::super::host::single_line_input;
use super::super::{
    ConfirmDialog, DIALOG_540_WIDTH, PopoverHost, checkbox_row, dialog_cancel_button, hotkey_hint,
    input_label, popover_detail,
};
use super::availability::flow_config;
use super::dialog_parts::{field, has_remote, planned_sections, published_branches, runnable_plan};
use super::preflight::Review;
use crate::kit::interaction::ControlActivation;
use crate::theme::AppTheme;
use crate::view::components::{self, ControlInteractionExt as _, TextInput};
use gitcomet_core::git_flow::config::FlowConfig;
use gitcomet_core::git_flow::facts::FlowFacts;
use gitcomet_core::git_flow::integrate::{
    IntegrateOptions, integrate_fetch, integrate_parent, integrate_plan, stale_integrate_branches,
};
use gitcomet_core::git_flow::plan::FlowPlan;
use gitcomet_state::model::{RepoId, RepoState};
use gitcomet_state::msg::{GitFlowMsg, Msg};
use gitcomet_ui_kit::focus_order;
use gpui::prelude::*;
use gpui::{App, ClickEvent, Entity, FocusHandle, Subscription, Window, div};

/// One box the dialog shows, each with its own Tab stop.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum IntegrateBox {
    Push,
    FastForward,
}

pub(in crate::view) struct IntegrateForm {
    pub(in crate::view::panels::popover) repo_id: RepoId,
    /// The boxes' choices; the tag comes from `tag_name`.
    options: IntegrateOptions,
    pub(in crate::view::panels::popover) tag_name: Entity<TextInput>,
    submit_focus: FocusHandle,
    push_focus: FocusHandle,
    fast_forward_focus: FocusHandle,
    _subscription: Subscription,
}

impl IntegrateForm {
    /// The options as the dialog shows them, with the typed tag.
    pub(in crate::view) fn current_options(&self, cx: &App) -> IntegrateOptions {
        let tag = self.tag_name.read(cx).text().trim().to_owned();
        IntegrateOptions {
            tag: (!tag.is_empty()).then_some(tag),
            ..self.options.clone()
        }
    }

    pub(in crate::view::panels::popover) fn focus_of(&self, which: IntegrateBox) -> &FocusHandle {
        match which {
            IntegrateBox::Push => &self.push_focus,
            IntegrateBox::FastForward => &self.fast_forward_focus,
        }
    }
}

/// The plan Integrate runs, the previewed one while nothing is paused here.
fn runnable(options: &IntegrateOptions, repo: &RepoState, config: &FlowConfig) -> Option<FlowPlan> {
    runnable_plan(repo, &options.facts_request(), |facts| {
        integrate_plan(config, facts, options)
    })
}

impl PopoverHost {
    fn git_flow_integrate_repo(&self) -> Option<(&IntegrateForm, &RepoState, &FlowConfig)> {
        let form = self.git_flow.integrate.as_ref()?;
        let repo = self
            .state
            .repos
            .iter()
            .find(|repo| repo.id == form.repo_id)?;
        Some((form, repo, flow_config(repo)?))
    }

    pub(in crate::view::panels::popover) fn prepare_git_flow_integrate(
        &mut self,
        repo_id: RepoId,
        branch: String,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let tag_name = single_line_input("No tag", window, cx);
        let subscription = cx.observe_in(&tag_name, window, |this, input, window, cx| {
            if input.update(cx, |input, _| input.take_enter_pressed()) {
                this.submit_git_flow_integrate(window, cx);
                return;
            }
            cx.notify();
        });
        // Enter integrates from the start; Tab reaches the tag and the boxes.
        let submit_focus = focus_order::field(cx);
        window.focus(&submit_focus, cx);
        self.git_flow.integrate = Some(IntegrateForm {
            repo_id,
            options: IntegrateOptions::new(branch),
            tag_name,
            submit_focus,
            push_focus: focus_order::field(cx),
            fast_forward_focus: focus_order::field(cx),
            _subscription: subscription,
        });
        self.request_git_flow_integrate_facts();
    }

    /// The one fetch and the facts the dialog plans from.
    fn request_git_flow_integrate_facts(&self) {
        let Some((form, repo, config)) = self.git_flow_integrate_repo() else {
            return;
        };
        let branch = &form.options.branch;
        self.store.dispatch(Msg::GitFlow(GitFlowMsg::LoadFacts {
            repo_id: form.repo_id,
            request: form.options.facts_request(),
            fetch: integrate_fetch(config, branch, Some(&published_branches(repo, config))),
        }));
    }

    fn toggle_git_flow_integrate(&mut self, which: IntegrateBox, cx: &mut gpui::Context<Self>) {
        if let Some(form) = self.git_flow.integrate.as_mut() {
            let options = &mut form.options;
            match which {
                IntegrateBox::Push => options.push = !options.push,
                IntegrateBox::FastForward => {
                    options.fast_forward_stale = !options.fast_forward_stale;
                }
            }
        }
        cx.notify();
    }

    pub(in crate::view::panels::popover) fn submit_git_flow_integrate(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some((form, repo, config)) = self.git_flow_integrate_repo() else {
            return;
        };
        let options = form.current_options(cx);
        let Some(plan) = runnable(&options, repo, config) else {
            return;
        };
        self.submit_git_flow_plan(
            GitFlowMsg::Integrate {
                repo_id: form.repo_id,
                options,
                plan,
            },
            window,
            cx,
        );
    }
}

fn check(
    form: &IntegrateForm,
    which: IntegrateBox,
    selector: &'static str,
    label: String,
    checked: bool,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::AnyElement {
    checkbox_row(
        selector,
        selector,
        label,
        checked,
        form.focus_of(which),
        theme,
        cx,
    )
    .on_activate(
        false,
        ControlActivation::Action,
        cx.listener(move |this, _e: &ClickEvent, _w, cx| {
            this.toggle_git_flow_integrate(which, cx);
        }),
    )
    .into_any_element()
}

/// The tag, the push and the fast-forward of stale branches.
fn option_sections(
    form: &IntegrateForm,
    options: &IntegrateOptions,
    repo: &RepoState,
    config: &FlowConfig,
    facts: &FlowFacts,
    cx: &mut gpui::Context<PopoverHost>,
) -> Vec<gpui::AnyElement> {
    let theme = AppTheme::current(cx);
    let mut sections = Vec::new();
    if let Some(parent) = integrate_parent(config, &options.branch) {
        sections.push(popover_detail(theme, format!("Into {}", parent.name)).into_any_element());
    }
    sections.extend([
        input_label(theme, "Tag name").into_any_element(),
        field(&form.tag_name).into_any_element(),
    ]);
    if has_remote(repo, config) {
        sections.push(check(
            form,
            IntegrateBox::Push,
            "git_flow_integrate_push",
            format!("Push to {} afterwards", config.remote),
            options.push,
            theme,
            cx,
        ));
    }
    let stale = stale_integrate_branches(config, facts, options);
    if !stale.is_empty() {
        sections.push(check(
            form,
            IntegrateBox::FastForward,
            "git_flow_integrate_fast_forward",
            format!("Fast-forward {}, then integrate", stale.join(" and ")),
            options.fast_forward_stale,
            theme,
            cx,
        ));
    }
    sections
}

pub(in crate::view::panels::popover) fn panel(
    this: &mut PopoverHost,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let Some((form, repo, config)) = this.git_flow_integrate_repo() else {
        return div();
    };
    let options = form.current_options(cx);
    let dialog = ConfirmDialog::new(format!("Integrate {}", options.branch), DIALOG_540_WIDTH);
    let review = Review::for_plan(this, repo, runnable(&options, repo, config).as_ref());
    let dialog = planned_sections(
        dialog,
        &review,
        repo,
        config,
        &options.facts_request(),
        "git_flow_integrate_steps",
        |facts, cx| option_sections(form, &options, repo, config, facts, cx),
        |facts| integrate_plan(config, facts, &options),
        cx,
    );
    dialog.render(
        theme,
        dialog_cancel_button(
            "git_flow_integrate_cancel",
            "git_flow_integrate_cancel_hint",
            theme,
            cx,
        ),
        components::Button::new("git_flow_integrate_submit", review.label("Integrate"))
            .focus_handle(form.submit_focus.clone())
            .separated_end_slot(hotkey_hint(
                theme,
                "git_flow_integrate_submit_hint",
                "Enter",
            ))
            .style(components::ButtonStyle::Filled)
            .disabled_reason(review.disabled_reason())
            .on_click(theme, cx, |this, _e, window, cx| {
                this.submit_git_flow_integrate(window, cx);
            }),
        cx,
    )
}
