//! The Finish dialog: how the branch merges, its tag, the branches it
//! updates, what it deletes and pushes, what stops it, and the steps it will
//! take, rendered from the plan that runs.

use super::super::host::single_line_input;
use super::super::{
    ConfirmDialog, DIALOG_640_WIDTH, PopoverHost, checkbox_row, dialog_cancel_button, hotkey_hint,
    input_label, popover_detail, popover_scaled_px_fn, segment_button, segmented_row,
};
use super::availability::{
    FINISH_PAUSED, branch_names, checked_out_branch, finish_paused, finishable_topic, flow_config,
};
use super::dialog_parts::{fetch_note, field, has_remote, note, steps_section};
use crate::kit::interaction::ControlActivation;
use crate::theme::AppTheme;
use crate::view::components::{self, ControlInteractionExt as _, TextInput};
use crate::view::{GitFlowPopoverKind, PopoverKind, RepoPopoverKind};
use gitcomet_core::git_flow::config::{FlowConfig, TopicType};
use gitcomet_core::git_flow::facts::FlowFacts;
use gitcomet_core::git_flow::finish::{
    FinishOptions, FinishTag, MergeMethod, finish_facts_request, finish_fetch, finish_plan,
    finish_target, stale_finish_branches, update_candidates,
};
use gitcomet_core::git_flow::messages::{default_merge_message, default_squash_message};
use gitcomet_core::git_flow::plan::{FlowBlocker, FlowPlan, PlanResult};
use gitcomet_core::services::{GitHooks, PullMode, TagSigning};
use gitcomet_state::model::{Loadable, RepoId, RepoState};
use gitcomet_state::msg::{GitFlowMsg, Msg};
use gitcomet_ui_kit::focus_order;
use gpui::prelude::*;
use gpui::{App, ClickEvent, Entity, FocusHandle, SharedString, Subscription, Window, div};

const METHODS: [(MergeMethod, &str, &str); 5] = [
    (
        MergeMethod::MergeCommit,
        "git_flow_finish_method_merge",
        "Merge commit",
    ),
    (
        MergeMethod::MergeCommitUnlessSingle,
        "git_flow_finish_method_unless_single",
        "Merge commit unless one",
    ),
    (
        MergeMethod::FastForward,
        "git_flow_finish_method_ff",
        "Fast-forward",
    ),
    (
        MergeMethod::FastForwardOnly,
        "git_flow_finish_method_ff_only",
        "Fast-forward only",
    ),
    (
        MergeMethod::Squash,
        "git_flow_finish_method_squash",
        "Squash",
    ),
];

/// One box the dialog shows, each with its own Tab stop.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(in crate::view) enum FinishBox {
    RebaseFirst,
    Tag,
    Sign,
    DeleteBranch,
    DeleteRemote,
    Push,
    FastForward,
    SkipHooks,
}

pub(in crate::view) struct FinishForm {
    pub(in crate::view::panels::popover) repo_id: RepoId,
    pub(in crate::view::panels::popover) branch: String,
    /// The settings' defaults once the facts arrive, as the boxes changed
    /// them. The text fields hold the tag and messages.
    pub(in crate::view::panels::popover) options: Option<FinishOptions>,
    pub(in crate::view::panels::popover) tag_name: Entity<TextInput>,
    pub(in crate::view::panels::popover) tag_message: Entity<TextInput>,
    pub(in crate::view::panels::popover) merge_message: Entity<TextInput>,
    pub(in crate::view::panels::popover) update_message: Entity<TextInput>,
    pub(in crate::view::panels::popover) more_options: bool,
    /// The signing key the settings name, kept while the box is unticked.
    signing_key: Option<String>,
    /// Where the branch merges, once the facts arrive.
    target: Option<String>,
    submit_focus: FocusHandle,
    focus: Vec<(FinishBox, FocusHandle)>,
    update_focus: Vec<(String, FocusHandle)>,
    _subscriptions: [Subscription; 4],
}

impl FinishForm {
    /// The options as the dialog shows them; `None` before the facts.
    pub(in crate::view) fn current_options(&self, cx: &App) -> Option<FinishOptions> {
        let mut options = self.options.clone()?;
        let text = |input: &Entity<TextInput>| {
            let text = input.read(cx).text().trim().to_owned();
            (!text.is_empty()).then_some(text)
        };
        if let Some(tag) = options.tag.as_mut() {
            tag.name = self.tag_name.read(cx).text().trim().to_owned();
            tag.message = self.tag_message.read(cx).text().to_owned();
        }
        options.merge_message = text(&self.merge_message);
        options.update_message = text(&self.update_message);
        Some(options)
    }

    /// The message Git will use when the field is left empty.
    fn show_merge_placeholder(&self, cx: &mut App) {
        let (Some(options), Some(target)) = (&self.options, &self.target) else {
            return;
        };
        let placeholder = if options.method == MergeMethod::Squash {
            default_squash_message(&self.branch, target)
        } else {
            default_merge_message(&self.branch, target)
        };
        self.merge_message
            .update(cx, |input, cx| input.set_placeholder(placeholder, cx));
    }

    pub(in crate::view::panels::popover) fn focus_of(&self, which: FinishBox) -> &FocusHandle {
        self.focus
            .iter()
            .find(|(known, _)| *known == which)
            .map(|(_, handle)| handle)
            .expect("every box has a focus handle")
    }
}

/// What the dialog can say about the branch.
#[derive(Debug, Eq, PartialEq)]
pub(in crate::view) enum FinishStatus<'a> {
    /// The facts have not arrived yet.
    Checking,
    Unreadable(&'a str),
    Planned {
        facts: &'a FlowFacts,
        plan: PlanResult,
    },
}

pub(in crate::view) fn finish_status<'a>(
    repo: &'a RepoState,
    config: &FlowConfig,
    branch: &str,
    options: Option<&FinishOptions>,
) -> FinishStatus<'a> {
    let Some(asked) = repo.git_flow_facts.as_ref() else {
        return FinishStatus::Checking;
    };
    if asked.request != finish_facts_request(branch) {
        return FinishStatus::Checking;
    }
    match (&asked.facts, options) {
        (Loadable::Ready(facts), Some(options)) => FinishStatus::Planned {
            facts,
            plan: finish_plan(config, facts, options),
        },
        (Loadable::Error(message), _) => FinishStatus::Unreadable(message),
        _ => FinishStatus::Checking,
    }
}

/// The branch's type, when the branch is one Git Flow finishes.
pub(in crate::view) fn finish_topic<'a>(
    config: &'a FlowConfig,
    branch: &'a str,
) -> Option<&'a TopicType> {
    finishable_topic(config, branch).map(|(topic, _)| topic)
}

/// The options and the plan Finish runs: the previewed plan, while no finish
/// is paused here. The button and Enter both go by it.
fn runnable(
    form: &FinishForm,
    repo: &RepoState,
    config: &FlowConfig,
    cx: &App,
) -> Option<(FinishOptions, FlowPlan)> {
    if finish_paused(repo) {
        return None;
    }
    let options = form.current_options(cx)?;
    match finish_status(repo, config, &form.branch, Some(&options)) {
        FinishStatus::Planned { plan: Ok(plan), .. } => Some((options, plan)),
        FinishStatus::Planned { plan: Err(_), .. }
        | FinishStatus::Unreadable(_)
        | FinishStatus::Checking => None,
    }
}

impl PopoverHost {
    fn git_flow_finish_repo(&self) -> Option<(&FinishForm, &RepoState, &FlowConfig)> {
        let form = self.git_flow.finish.as_ref()?;
        let repo = self
            .state
            .repos
            .iter()
            .find(|repo| repo.id == form.repo_id)?;
        Some((form, repo, flow_config(repo)?))
    }

    pub(in crate::view::panels::popover) fn prepare_git_flow_finish(
        &mut self,
        repo_id: RepoId,
        branch: String,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let inputs = ["tag name", "tag message", "", ""].map(|placeholder| {
            let input = single_line_input(placeholder, window, cx);
            let subscription = cx.observe_in(&input, window, |this, input, window, cx| {
                if input.update(cx, |input, _| input.take_enter_pressed()) {
                    this.submit_git_flow_finish(window, cx);
                    return;
                }
                cx.notify();
            });
            (input, subscription)
        });
        let [
            (tag_name, tag_name_sub),
            (tag_message, tag_message_sub),
            (merge_message, merge_sub),
            (update_message, update_sub),
        ] = inputs;
        let boxes = [
            FinishBox::RebaseFirst,
            FinishBox::Tag,
            FinishBox::Sign,
            FinishBox::DeleteBranch,
            FinishBox::DeleteRemote,
            FinishBox::Push,
            FinishBox::FastForward,
            FinishBox::SkipHooks,
        ];
        // Enter finishes from the start; Tab reaches the boxes and fields.
        let submit_focus = focus_order::field(cx);
        window.focus(&submit_focus, cx);
        self.git_flow.finish = Some(FinishForm {
            repo_id,
            branch,
            options: None,
            tag_name,
            tag_message,
            merge_message,
            update_message,
            more_options: false,
            signing_key: None,
            target: None,
            submit_focus,
            focus: boxes
                .into_iter()
                .map(|which| (which, focus_order::field(cx)))
                .collect(),
            update_focus: Vec::new(),
            _subscriptions: [tag_name_sub, tag_message_sub, merge_sub, update_sub],
        });
        self.request_git_flow_finish_facts();
        self.adopt_git_flow_finish_defaults(cx);
    }

    /// The one fetch and the facts the dialog plans from.
    fn request_git_flow_finish_facts(&self) {
        let Some((form, repo, config)) = self.git_flow_finish_repo() else {
            return;
        };
        let published: Option<Vec<&str>> =
            has_remote(repo, config).then(|| branch_names(repo, &config.remote).1.collect());
        let fetch = finish_topic(config, &form.branch)
            .and_then(|topic| finish_fetch(config, topic, &form.branch, published.as_deref()));
        self.store.dispatch(Msg::GitFlow(GitFlowMsg::LoadFacts {
            repo_id: form.repo_id,
            request: finish_facts_request(&form.branch),
            fetch,
        }));
    }

    /// After new state: the open dialog takes the defaults once the facts
    /// arrive.
    pub(in crate::view::panels::popover) fn sync_git_flow_finish(&mut self, cx: &mut App) {
        let finish_open = matches!(
            &self.popover,
            Some(PopoverKind::Repo {
                kind: RepoPopoverKind::GitFlow(GitFlowPopoverKind::Finish { .. }),
                ..
            })
        );
        if finish_open {
            self.adopt_git_flow_finish_defaults(cx);
        }
    }

    /// Takes the settings' defaults once the facts for the branch are in.
    fn adopt_git_flow_finish_defaults(&mut self, cx: &mut App) {
        let Some((form, repo, config)) = self.git_flow_finish_repo() else {
            return;
        };
        if form.options.is_some() {
            return;
        }
        let Some(asked) = repo.git_flow_facts.as_ref() else {
            return;
        };
        let (Loadable::Ready(facts), true) = (
            &asked.facts,
            asked.request == finish_facts_request(&form.branch),
        ) else {
            return;
        };
        let Some(topic) = finish_topic(config, &form.branch) else {
            return;
        };
        let remembered = repo.flow_delete_remote(&topic.id);
        let options = FinishOptions::defaults(config, topic, &form.branch, facts, remembered);
        let target = finish_target(topic, &form.branch, facts);
        let candidates = update_candidates(config, topic, &target, facts);
        let Some(form) = self.git_flow.finish.as_mut() else {
            return;
        };
        form.update_focus = candidates
            .bases
            .into_iter()
            .chain(candidates.open)
            .map(|branch| (branch, focus_order::field(cx)))
            .collect();
        form.signing_key = match options.tag.as_ref().map(|tag| &tag.signing) {
            Some(TagSigning::Sign { key }) => key.clone(),
            _ => None,
        };
        let fill = |input: &Entity<TextInput>, text: String, cx: &mut App| {
            input.update(cx, |input, cx| input.set_text(text, cx));
        };
        if let Some(tag) = &options.tag {
            fill(&form.tag_name, tag.name.clone(), cx);
            fill(&form.tag_message, tag.message.clone(), cx);
        }
        fill(
            &form.merge_message,
            options.merge_message.clone().unwrap_or_default(),
            cx,
        );
        fill(
            &form.update_message,
            options.update_message.clone().unwrap_or_default(),
            cx,
        );
        form.target = Some(target);
        form.options = Some(options);
        form.show_merge_placeholder(cx);
    }

    fn edit_git_flow_finish(
        &mut self,
        cx: &mut gpui::Context<Self>,
        edit: impl FnOnce(&mut FinishOptions),
    ) {
        if let Some(options) = self
            .git_flow
            .finish
            .as_mut()
            .and_then(|form| form.options.as_mut())
        {
            edit(options);
        }
        cx.notify();
    }

    fn toggle_git_flow_finish(&mut self, which: FinishBox, cx: &mut gpui::Context<Self>) {
        let Some(form) = self.git_flow.finish.as_ref() else {
            return;
        };
        let tag_name = form.tag_name.read(cx).text().to_owned();
        let signing_key = form.signing_key.clone();
        self.edit_git_flow_finish(cx, |options| match which {
            FinishBox::RebaseFirst => options.rebase_first = !options.rebase_first,
            FinishBox::Tag => {
                options.tag = match options.tag.take() {
                    Some(_) => None,
                    None => {
                        let name = tag_name;
                        Some(FinishTag {
                            message: name.clone(),
                            name,
                            signing: TagSigning::FromConfig,
                        })
                    }
                }
            }
            FinishBox::Sign => {
                if let Some(tag) = options.tag.as_mut() {
                    tag.signing = match tag.signing {
                        TagSigning::Sign { .. } => TagSigning::FromConfig,
                        TagSigning::FromConfig | TagSigning::Unsigned => {
                            TagSigning::Sign { key: signing_key }
                        }
                    };
                }
            }
            FinishBox::DeleteBranch => options.delete_branch = !options.delete_branch,
            FinishBox::DeleteRemote => options.delete_remote = !options.delete_remote,
            FinishBox::Push => options.push = !options.push,
            FinishBox::FastForward => options.fast_forward_stale = !options.fast_forward_stale,
            FinishBox::SkipHooks => {
                options.hooks = GitHooks::from_skip(!options.hooks.skipped());
            }
        });
    }

    fn toggle_git_flow_finish_update(&mut self, branch: String, cx: &mut gpui::Context<Self>) {
        self.edit_git_flow_finish(cx, |options| {
            if let Some(ix) = options.update.iter().position(|known| *known == branch) {
                options.update.remove(ix);
            } else {
                options.update.push(branch);
            }
        });
    }

    pub(in crate::view::panels::popover) fn submit_git_flow_finish(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some((form, repo, config)) = self.git_flow_finish_repo() else {
            return;
        };
        let Some((options, plan)) = runnable(form, repo, config, cx) else {
            return;
        };
        self.store.dispatch(Msg::GitFlow(GitFlowMsg::Finish {
            repo_id: form.repo_id,
            options,
            plan,
        }));
        self.close_popover_and_restore_focus(window, cx);
    }

    fn pull_git_flow_finish_branch(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let Some(repo_id) = self.git_flow.finish.as_ref().map(|form| form.repo_id) else {
            return;
        };
        self.store.dispatch(Msg::Pull {
            repo_id,
            mode: PullMode::Default,
        });
        self.close_popover_and_restore_focus(window, cx);
    }
}

fn check(
    form: &FinishForm,
    which: FinishBox,
    selector: &'static str,
    label: impl Into<SharedString>,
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
            this.toggle_git_flow_finish(which, cx);
        }),
    )
    .into_any_element()
}

fn method_pills(
    selected: MergeMethod,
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
                    this.edit_git_flow_finish(cx, |options| options.method = method);
                    if let Some(form) = this.git_flow.finish.as_ref() {
                        form.show_merge_placeholder(cx);
                    }
                },
            )
        })
        .collect();
    div()
        .px_2()
        .pb_1()
        .flex()
        .child(segmented_row("git_flow_finish_method", theme, pills))
}

/// The tag's box, its name and message, and whether it is signed.
fn tag_rows(
    form: &FinishForm,
    options: &FinishOptions,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> Vec<gpui::AnyElement> {
    let tagged = options.tag.is_some();
    let mut rows = vec![check(
        form,
        FinishBox::Tag,
        "git_flow_finish_tag",
        "Tag the release",
        tagged,
        theme,
        cx,
    )];
    if let Some(tag) = &options.tag {
        rows.push(input_label(theme, "Tag name").into_any_element());
        rows.push(field(&form.tag_name).into_any_element());
        rows.push(input_label(theme, "Tag message").into_any_element());
        rows.push(field(&form.tag_message).into_any_element());
        let signed = matches!(tag.signing, TagSigning::Sign { .. });
        rows.push(check(
            form,
            FinishBox::Sign,
            "git_flow_finish_sign",
            "Sign the tag",
            signed,
            theme,
            cx,
        ));
    }
    rows
}

/// One box per branch steps 5 and 6 can merge into.
fn update_rows(
    form: &FinishForm,
    options: &FinishOptions,
    bases: &[String],
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> Vec<gpui::AnyElement> {
    form.update_focus
        .iter()
        .enumerate()
        .map(|(ix, (branch, focus))| {
            let label = if bases.contains(branch) {
                format!("Merge into {branch}")
            } else {
                format!("Also merge into {branch}")
            };
            let chosen = options.update.contains(branch);
            let target = branch.clone();
            checkbox_row(
                ("git_flow_finish_update", ix),
                format!("git_flow_finish_update_{ix}"),
                label,
                chosen,
                focus,
                theme,
                cx,
            )
            .on_activate(
                false,
                ControlActivation::Action,
                cx.listener(move |this, _e: &ClickEvent, _w, cx| {
                    this.toggle_git_flow_finish_update(target.clone(), cx);
                }),
            )
            .into_any_element()
        })
        .collect()
}

/// The merge and update messages and the commit hooks, behind More options.
fn more_rows(
    form: &FinishForm,
    options: &FinishOptions,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> Vec<gpui::AnyElement> {
    let toggle = components::Button::new(
        "git_flow_finish_more",
        if form.more_options {
            "Fewer options"
        } else {
            "More options"
        },
    )
    .style(components::ButtonStyle::Transparent)
    .on_click(theme, cx, |this, _e, _w, cx| {
        if let Some(form) = this.git_flow.finish.as_mut() {
            form.more_options = !form.more_options;
        }
        cx.notify();
    });
    let mut rows = vec![div().px_1().flex().child(toggle).into_any_element()];
    if !form.more_options {
        return rows;
    }
    let merge_label = if options.method == MergeMethod::Squash {
        "Squash message"
    } else {
        "Merge message"
    };
    rows.push(input_label(theme, merge_label).into_any_element());
    rows.push(field(&form.merge_message).into_any_element());
    if !form.update_focus.is_empty() {
        rows.push(input_label(theme, "Update message").into_any_element());
        rows.push(field(&form.update_message).into_any_element());
    }
    rows.push(check(
        form,
        FinishBox::SkipHooks,
        "git_flow_finish_skip_hooks",
        "Skip commit hooks",
        options.hooks.skipped(),
        theme,
        cx,
    ));
    rows
}

/// A blocker with its fix: Pull for the checked-out branch behind its copy.
fn blocker_row(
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
    div().flex().items_center().gap_2().child(text).child(
        components::Button::new("git_flow_finish_pull", "Pull").on_click(
            theme,
            cx,
            |this, _e, window, cx| this.pull_git_flow_finish_branch(window, cx),
        ),
    )
}

/// The options the facts call for: method, rebase, tag, updates, deletes,
/// push, the fast-forward of stale branches, and More options.
fn option_sections(
    form: &FinishForm,
    repo: &RepoState,
    config: &FlowConfig,
    facts: &FlowFacts,
    options: &FinishOptions,
    topic: &TopicType,
    cx: &mut gpui::Context<PopoverHost>,
) -> Vec<gpui::AnyElement> {
    let theme = AppTheme::current(cx);
    let mut sections = Vec::new();
    let target = finish_target(topic, &form.branch, facts);
    let bases = update_candidates(config, topic, &target, facts).bases;
    sections.push(popover_detail(theme, format!("Into {target}")).into_any_element());
    sections.push(input_label(theme, "Merge method").into_any_element());
    sections.push(method_pills(options.method, theme, cx).into_any_element());
    sections.push(check(
        form,
        FinishBox::RebaseFirst,
        "git_flow_finish_rebase",
        format!("Rebase onto {target} first"),
        options.rebase_first,
        theme,
        cx,
    ));
    if topic.tag {
        for row in tag_rows(form, options, theme, cx) {
            sections.push(row);
        }
    }
    for row in update_rows(form, options, &bases, theme, cx) {
        sections.push(row);
    }
    sections.push(check(
        form,
        FinishBox::DeleteBranch,
        "git_flow_finish_delete",
        format!("Delete {}", form.branch),
        options.delete_branch,
        theme,
        cx,
    ));
    if facts.remote_branch(&form.branch).is_some() {
        sections.push(check(
            form,
            FinishBox::DeleteRemote,
            "git_flow_finish_delete_remote",
            format!("Also delete {}/{}", config.remote, form.branch),
            options.delete_remote,
            theme,
            cx,
        ));
    }
    if has_remote(repo, config) {
        sections.push(check(
            form,
            FinishBox::Push,
            "git_flow_finish_push",
            format!("Push to {} afterwards", config.remote),
            options.push,
            theme,
            cx,
        ));
    }
    let stale = stale_finish_branches(config, facts, options);
    if !stale.is_empty() {
        sections.push(check(
            form,
            FinishBox::FastForward,
            "git_flow_finish_fast_forward",
            format!("Fast-forward {}, then finish", stale.join(" and ")),
            options.fast_forward_stale,
            theme,
            cx,
        ));
    }
    for row in more_rows(form, options, theme, cx) {
        sections.push(row);
    }
    sections
}

pub(in crate::view::panels::popover) fn panel(
    this: &mut PopoverHost,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let scaled_px = popover_scaled_px_fn(cx);
    let Some((form, repo, config)) = this.git_flow_finish_repo() else {
        return div();
    };
    let options = form.current_options(cx);
    let status = finish_status(repo, config, &form.branch, options.as_ref());
    let mut dialog = ConfirmDialog::new(format!("Finish {}", form.branch), DIALOG_640_WIDTH);
    if let Some(fetch) = fetch_note(repo, config, theme) {
        dialog = dialog.section(fetch);
    }
    let can_finish = runnable(form, repo, config, cx).is_some();
    let paused = finish_paused(repo);
    match (
        &status,
        options.as_ref(),
        finish_topic(config, &form.branch),
    ) {
        (FinishStatus::Planned { facts, plan }, Some(options), Some(topic)) => {
            for section in option_sections(form, repo, config, facts, options, topic, cx) {
                dialog = dialog.section(section);
            }
            match plan {
                Ok(_) if paused => {
                    dialog = dialog.divider(theme).section(note(
                        theme,
                        theme.colors.status.danger.foreground,
                        FINISH_PAUSED,
                    ));
                }
                Ok(plan) => {
                    dialog = dialog.divider(theme).section(steps_section(
                        "git_flow_finish_steps",
                        plan,
                        theme,
                        scaled_px(20.0),
                    ));
                }
                Err(blockers) => {
                    dialog = dialog.divider(theme);
                    for blocker in blockers {
                        dialog = dialog.section(blocker_row(blocker, repo, theme, cx));
                    }
                }
            }
        }
        (
            FinishStatus::Planned {
                plan: Err(blockers),
                ..
            },
            _,
            _,
        ) => {
            for blocker in blockers {
                dialog = dialog.section(blocker_row(blocker, repo, theme, cx));
            }
        }
        (FinishStatus::Unreadable(message), _, _) => {
            dialog = dialog.section(note(
                theme,
                theme.colors.status.danger.foreground,
                (*message).to_owned(),
            ));
        }
        _ => {
            dialog = dialog.section(note(theme, theme.colors.foreground.secondary, "Checking…"));
        }
    }
    dialog.render(
        theme,
        dialog_cancel_button(
            "git_flow_finish_cancel",
            "git_flow_finish_cancel_hint",
            theme,
            cx,
        ),
        components::Button::new("git_flow_finish_submit", "Finish")
            .focus_handle(form.submit_focus.clone())
            .separated_end_slot(hotkey_hint(theme, "git_flow_finish_submit_hint", "Enter"))
            .style(components::ButtonStyle::Filled)
            .disabled(!can_finish)
            .on_click(theme, cx, |this, _e, window, cx| {
                this.submit_git_flow_finish(window, cx);
            }),
        cx,
    )
}
