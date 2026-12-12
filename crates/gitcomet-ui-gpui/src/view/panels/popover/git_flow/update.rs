//! The Update dialog: merge the parent into a topic branch or rebase onto it,
//! the warning before rebasing a published branch, the fast-forward of a
//! stale parent, what stops it, and the steps it will take.

use super::super::{
    ConfirmDialog, DIALOG_540_WIDTH, PopoverHost, checkbox_row, dialog_cancel_button, hotkey_hint,
    input_label, popover_detail, segment_button, segmented_row,
};
use super::availability::{finishable_topic, flow_config};
use super::dialog_parts::{fetch_note, note, planned_sections, published_branches, runnable_plan};
use crate::kit::interaction::ControlActivation;
use crate::theme::AppTheme;
use crate::view::components::{self, ControlInteractionExt as _};
use gitcomet_core::git_flow::config::FlowConfig;
use gitcomet_core::git_flow::facts::FlowFacts;
use gitcomet_core::git_flow::finish::finish_target;
use gitcomet_core::git_flow::plan::FlowPlan;
use gitcomet_core::git_flow::update::{
    UpdateMethod, UpdateOptions, rewrites_published, stale_update_parent, update_fetch, update_plan,
};
use gitcomet_state::model::{RepoId, RepoState};
use gitcomet_state::msg::{GitFlowMsg, Msg};
use gitcomet_ui_kit::focus_order;
use gpui::prelude::*;
use gpui::{ClickEvent, FocusHandle, Window, div};

const METHODS: [(UpdateMethod, &str, &str); 2] = [
    (UpdateMethod::Merge, "git_flow_update_method_merge", "Merge"),
    (
        UpdateMethod::Rebase,
        "git_flow_update_method_rebase",
        "Rebase",
    ),
];

pub(in crate::view) struct UpdateForm {
    pub(in crate::view::panels::popover) repo_id: RepoId,
    pub(in crate::view::panels::popover) options: UpdateOptions,
    submit_focus: FocusHandle,
    pub(in crate::view::panels::popover) fast_forward_focus: FocusHandle,
}

/// The plan Update runs, the previewed one while nothing is paused here.
fn runnable(form: &UpdateForm, repo: &RepoState, config: &FlowConfig) -> Option<FlowPlan> {
    runnable_plan(repo, &form.options.facts_request(), |facts| {
        update_plan(config, facts, &form.options)
    })
}

impl PopoverHost {
    fn git_flow_update_repo(&self) -> Option<(&UpdateForm, &RepoState, &FlowConfig)> {
        let form = self.git_flow.update.as_ref()?;
        let repo = self
            .state
            .repos
            .iter()
            .find(|repo| repo.id == form.repo_id)?;
        Some((form, repo, flow_config(repo)?))
    }

    pub(in crate::view::panels::popover) fn prepare_git_flow_update(
        &mut self,
        repo_id: RepoId,
        branch: String,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some((topic, config)) = self
            .state
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .and_then(flow_config)
            .and_then(|config| Some((finishable_topic(config, &branch)?.0, config)))
        else {
            self.git_flow.update = None;
            return;
        };
        let options = UpdateOptions::defaults(config, topic, &branch);
        // Enter updates from the start; Tab reaches the box.
        let submit_focus = focus_order::field(cx);
        window.focus(&submit_focus, cx);
        self.git_flow.update = Some(UpdateForm {
            repo_id,
            options,
            submit_focus,
            fast_forward_focus: focus_order::field(cx),
        });
        self.request_git_flow_update_facts();
    }

    /// The one fetch and the facts the dialog plans from. The fetch asks for
    /// the type's parent; a branch started from another base reads that
    /// base's remote copy as last fetched.
    fn request_git_flow_update_facts(&self) {
        let Some((form, repo, config)) = self.git_flow_update_repo() else {
            return;
        };
        let branch = &form.options.branch;
        let fetch = finishable_topic(config, branch).and_then(|(topic, _)| {
            update_fetch(
                config,
                topic,
                branch,
                &topic.parent,
                published_branches(repo, config).as_deref(),
            )
        });
        self.store.dispatch(Msg::GitFlow(GitFlowMsg::LoadFacts {
            repo_id: form.repo_id,
            request: form.options.facts_request(),
            fetch,
        }));
    }

    fn edit_git_flow_update(
        &mut self,
        cx: &mut gpui::Context<Self>,
        edit: impl FnOnce(&mut UpdateOptions),
    ) {
        if let Some(form) = self.git_flow.update.as_mut() {
            edit(&mut form.options);
        }
        cx.notify();
    }

    pub(in crate::view::panels::popover) fn submit_git_flow_update(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some((form, repo, config)) = self.git_flow_update_repo() else {
            return;
        };
        let Some(plan) = runnable(form, repo, config) else {
            return;
        };
        self.store.dispatch(Msg::GitFlow(GitFlowMsg::Update {
            repo_id: form.repo_id,
            options: form.options.clone(),
            plan,
        }));
        self.close_popover_and_restore_focus(window, cx);
    }
}

fn method_pills(
    selected: UpdateMethod,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let pills: Vec<_> = METHODS
        .into_iter()
        .map(|(method, id, label)| {
            segment_button(id, label, method == selected, theme).on_click(
                theme,
                cx,
                move |this, _e, _w, cx| {
                    this.edit_git_flow_update(cx, |options| options.method = method);
                },
            )
        })
        .collect();
    div()
        .px_2()
        .pb_1()
        .flex()
        .child(segmented_row("git_flow_update_method", theme, pills))
}

/// Where the branch updates from, the method, the force-push warning and
/// the fast-forward of a stale parent.
fn option_sections(
    form: &UpdateForm,
    config: &FlowConfig,
    facts: &FlowFacts,
    cx: &mut gpui::Context<PopoverHost>,
) -> Vec<gpui::AnyElement> {
    let theme = AppTheme::current(cx);
    let options = &form.options;
    let mut sections = Vec::new();
    if let Some((topic, _)) = finishable_topic(config, &options.branch) {
        let parent = finish_target(topic, &options.branch, facts);
        sections.push(popover_detail(theme, format!("From {parent}")).into_any_element());
    }
    sections.push(input_label(theme, "Method").into_any_element());
    sections.push(method_pills(options.method, theme, cx).into_any_element());
    if rewrites_published(facts, options) {
        sections.push(
            note(
                theme,
                theme.colors.status.warning.foreground,
                format!(
                    "{} is on {}. After the rebase, its next push must force.",
                    options.branch, config.remote
                ),
            )
            .debug_selector(|| "git_flow_update_force_warning".to_owned())
            .into_any_element(),
        );
    }
    if let Some(parent) = stale_update_parent(config, facts, options) {
        sections.push(
            checkbox_row(
                "git_flow_update_fast_forward",
                "git_flow_update_fast_forward",
                format!("Fast-forward {parent}, then update"),
                options.fast_forward_stale,
                &form.fast_forward_focus,
                theme,
                cx,
            )
            .on_activate(
                false,
                ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _w, cx| {
                    this.edit_git_flow_update(cx, |options| {
                        options.fast_forward_stale = !options.fast_forward_stale;
                    });
                }),
            )
            .into_any_element(),
        );
    }
    sections
}

pub(in crate::view::panels::popover) fn panel(
    this: &mut PopoverHost,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let Some((form, repo, config)) = this.git_flow_update_repo() else {
        return div();
    };
    let mut dialog =
        ConfirmDialog::new(format!("Update {}", form.options.branch), DIALOG_540_WIDTH);
    if let Some(fetch) = fetch_note(repo, config, theme) {
        dialog = dialog.section(fetch);
    }
    let can_update = runnable(form, repo, config).is_some();
    let dialog = planned_sections(
        dialog,
        repo,
        &form.options.facts_request(),
        "git_flow_update_steps",
        |facts, cx| option_sections(form, config, facts, cx),
        |facts| update_plan(config, facts, &form.options),
        cx,
    );
    dialog.render(
        theme,
        dialog_cancel_button(
            "git_flow_update_cancel",
            "git_flow_update_cancel_hint",
            theme,
            cx,
        ),
        components::Button::new("git_flow_update_submit", "Update")
            .focus_handle(form.submit_focus.clone())
            .separated_end_slot(hotkey_hint(theme, "git_flow_update_submit_hint", "Enter"))
            .style(components::ButtonStyle::Filled)
            .disabled(!can_update)
            .on_click(theme, cx, |this, _e, window, cx| {
                this.submit_git_flow_update(window, cx);
            }),
        cx,
    )
}
