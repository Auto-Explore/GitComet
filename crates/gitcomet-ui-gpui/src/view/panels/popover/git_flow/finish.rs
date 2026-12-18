//! The Finish dialog: how the branch merges, its tag, the branches it
//! updates, what it deletes and pushes, what stops it, and the steps it will
//! take, rendered from the plan that runs.

use super::super::host::single_line_input;
use super::super::{
    ConfirmDialog, DIALOG_640_WIDTH, PopoverHost, checkbox_row, dialog_cancel_button, hotkey_hint,
    input_label, popover_detail, popover_scaled_px_fn, segment_button, segmented_row,
};
use super::availability::{
    COMMAND_PAUSED, finishable_topic, flow_config, git_flow_paused, topic_target,
};
use super::dialog_parts::{
    CHECKING, FactsStatus, Steps, blocker_row, facts_status, fetch_running, fetch_slot, field,
    has_remote, note, published_branches, steps_section,
};
use super::preflight::Review;
use crate::kit::interaction::ControlActivation;
use crate::theme::AppTheme;
use crate::view::components::{self, ControlInteractionExt as _, TextInput};
use crate::view::icons::svg_icon;
use crate::view::{GitFlowPopoverKind, PopoverKind, RepoPopoverKind};
use gitcomet_core::git_flow::config::{FlowConfig, TopicType};
use gitcomet_core::git_flow::facts::{FactsRequest, FlowFacts};
use gitcomet_core::git_flow::finish::{
    FinishOptions, FinishTag, MergeMethod, branch_worktree, finish_fetch, finish_plan,
    finish_target, finish_worktree, stale_finish_branches, update_candidates,
};
use gitcomet_core::git_flow::messages::default_merge_message;
use gitcomet_core::git_flow::plan::{FlowPlan, PlanResult};
use gitcomet_core::services::{GitHooks, TagSigning};
use gitcomet_state::model::{RepoId, RepoState};
use gitcomet_state::msg::{GitFlowMsg, Msg};
use gitcomet_ui_kit::focus_order;
use gpui::prelude::*;
use gpui::{App, ClickEvent, Entity, FocusHandle, SharedString, Subscription, Window, div};

/// How Git's squash message starts, before its list of the squashed
/// commits: what an empty squash message field commits.
const GIT_SQUASH_MESSAGE: &str = "Squashed commit of the following: …";

const METHODS: [(MergeMethod, &str, &str); 5] = [
    (
        MergeMethod::MergeCommit,
        "git_flow_finish_method_merge",
        "Merge commit",
    ),
    (
        MergeMethod::MergeCommitUnlessSingle,
        "git_flow_finish_method_unless_single",
        "Merge unless single commit",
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
    RemoveWorktree,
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
    pub(in crate::view::panels::popover) squash_message: Entity<TextInput>,
    pub(in crate::view::panels::popover) update_message: Entity<TextInput>,
    pub(in crate::view::panels::popover) more_options: bool,
    /// The signing key the settings name, kept while the box is unticked.
    signing_key: Option<String>,
    pub(in crate::view::panels::popover) scroll: gpui::ScrollHandle,
    submit_focus: FocusHandle,
    focus: Vec<(FinishBox, FocusHandle)>,
    update_focus: Vec<(String, FocusHandle)>,
    adopted_revision: Option<u64>,
    _subscriptions: [Subscription; 5],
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
        options.squash_message = text(&self.squash_message);
        options.update_message = text(&self.update_message);
        Some(options)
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

/// What the dialog reads: the facts and, for a type of the settings, the tag
/// defaults its filters and message file give.
fn dialog_facts_request(config: &FlowConfig, branch: &str) -> FactsRequest {
    match finish_topic(config, branch) {
        Some(topic) => FinishOptions::dialog_facts_request(&topic.id, branch),
        None => FactsRequest::for_branch(branch),
    }
}

pub(in crate::view) fn finish_status<'a>(
    repo: &'a RepoState,
    config: &FlowConfig,
    branch: &str,
    options: Option<&FinishOptions>,
) -> FinishStatus<'a> {
    match (
        facts_status(repo, &dialog_facts_request(config, branch)),
        options,
    ) {
        (FactsStatus::Ready(facts), Some(options)) => FinishStatus::Planned {
            facts,
            plan: finish_plan(config, facts, options),
        },
        (FactsStatus::Unreadable(message), _) => FinishStatus::Unreadable(message),
        (FactsStatus::Ready(_) | FactsStatus::Checking, _) => FinishStatus::Checking,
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
    if git_flow_paused(repo) || fetch_running(repo) {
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
        let inputs = ["tag name", "tag message", "", GIT_SQUASH_MESSAGE, ""].map(|placeholder| {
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
            (squash_message, squash_sub),
            (update_message, update_sub),
        ] = inputs;
        let boxes = [
            FinishBox::RebaseFirst,
            FinishBox::Tag,
            FinishBox::Sign,
            FinishBox::DeleteBranch,
            FinishBox::RemoveWorktree,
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
            squash_message,
            update_message,
            more_options: false,
            signing_key: None,
            scroll: gpui::ScrollHandle::new(),
            submit_focus,
            focus: boxes
                .into_iter()
                .map(|which| (which, focus_order::field(cx)))
                .collect(),
            update_focus: Vec::new(),
            adopted_revision: None,
            _subscriptions: [
                tag_name_sub,
                tag_message_sub,
                merge_sub,
                squash_sub,
                update_sub,
            ],
        });
        self.request_git_flow_finish_facts();
    }

    /// The one fetch and the facts the dialog plans from.
    fn request_git_flow_finish_facts(&self) {
        let Some((form, repo, config)) = self.git_flow_finish_repo() else {
            return;
        };
        let fetch = finish_topic(config, &form.branch).and_then(|topic| {
            let published = published_branches(repo, config);
            let mut fetch = finish_fetch(config, topic, &form.branch, Some(&published))?;
            fetch.include_branch(topic_target(repo, topic, &form.branch), &published);
            Some(fetch)
        });
        self.store.dispatch(Msg::GitFlow(GitFlowMsg::LoadFacts {
            repo_id: form.repo_id,
            request: dialog_facts_request(config, &form.branch),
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
        let revision = repo.git_flow_facts_rev;
        if revision == self.git_flow.opened_revision || form.adopted_revision == Some(revision) {
            return;
        }
        let FactsStatus::Ready(facts) =
            facts_status(repo, &dialog_facts_request(config, &form.branch))
        else {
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
        form.adopted_revision = Some(revision);
        let mut previous = std::mem::take(&mut form.update_focus);
        let mut selected = Vec::new();
        for branch in candidates.bases.into_iter().chain(candidates.open) {
            let existing = previous.iter().position(|(name, _)| *name == branch);
            let choices = existing.and(form.options.as_ref()).unwrap_or(&options);
            if choices.update.contains(&branch) {
                selected.push(branch.clone());
            }
            let focus = existing
                .map(|index| previous.swap_remove(index).1)
                .unwrap_or_else(|| focus_order::field(cx));
            form.update_focus.push((branch, focus));
        }
        if let Some(current) = &mut form.options {
            current.update = selected;
            return;
        }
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
        let merge_placeholder = default_merge_message(&form.branch, &target);
        form.merge_message
            .update(cx, |input, cx| input.set_placeholder(merge_placeholder, cx));
        form.options = Some(options);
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
            FinishBox::RemoveWorktree => options.remove_worktree = !options.remove_worktree,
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
        self.submit_git_flow_plan(
            GitFlowMsg::Finish {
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
    let padding = popover_scaled_px_fn(cx)(8.0);
    let pills: Vec<_> = METHODS
        .into_iter()
        .map(|(method, id, label)| {
            segment_button(id, label, method == selected, theme)
                .on_click(theme, cx, move |this, _e, _w, cx| {
                    this.edit_git_flow_finish(cx, |options| options.method = method);
                })
                .px(padding)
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
        "Create a tag",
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

/// The merge or squash message, the update message and the commit hooks,
/// behind More options.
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
    .start_slot(svg_icon(
        if form.more_options {
            "icons/chevron_down.svg"
        } else {
            "icons/chevron_right.svg"
        },
        theme.colors.foreground.secondary,
        popover_scaled_px_fn(cx)(12.0),
    ))
    .on_click(theme, cx, |this, _e, _w, cx| {
        if let Some(form) = this.git_flow.finish.as_mut() {
            form.more_options = !form.more_options;
        }
        cx.notify();
    });
    // The button's own inset puts its chevron on the dialog's edge.
    let mut rows = vec![div().flex().child(toggle).into_any_element()];
    if !form.more_options {
        return rows;
    }
    let (label, message) = if options.method == MergeMethod::Squash {
        ("Squash message", &form.squash_message)
    } else {
        ("Merge message", &form.merge_message)
    };
    rows.push(input_label(theme, label).into_any_element());
    rows.push(field(message).into_any_element());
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
    let destination = match finish_worktree(facts, &form.branch, &target) {
        Some(path) if path != &repo.spec.workdir => format!("Into {target} in {}", path.display()),
        _ => format!("Into {target}"),
    };
    sections.push(popover_detail(theme, destination).into_any_element());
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
        format!("Delete local branch {}", form.branch),
        options.delete_branch,
        theme,
        cx,
    ));
    if let Some(tree) = branch_worktree(facts, &form.branch) {
        if tree.removable(&facts.main_worktree) {
            sections.push(check(
                form,
                FinishBox::RemoveWorktree,
                "git_flow_finish_remove_worktree",
                format!("Remove worktree at {}", tree.path.display()),
                options.remove_worktree,
                theme,
                cx,
            ));
        } else if tree.untracked && tree.path != facts.main_worktree {
            sections.push(
                note(
                    theme,
                    theme.colors.foreground.secondary,
                    format!(
                        "Keeping {} because it contains untracked files.",
                        tree.path.display()
                    ),
                )
                .into_any_element(),
            );
        }
    }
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
    let Some((form, repo, config)) = this.git_flow_finish_repo() else {
        return div();
    };
    let options = form.current_options(cx);
    let status = finish_status(repo, config, &form.branch, options.as_ref());
    let mut dialog = ConfirmDialog::new(format!("Finish {}", form.branch), DIALOG_640_WIDTH);
    let review = Review::for_plan(
        this,
        repo,
        runnable(form, repo, config, cx)
            .as_ref()
            .map(|(_, plan)| plan),
    );
    let fetch = fetch_slot(repo, config, &review, theme);
    let paused = git_flow_paused(repo);
    match (
        &status,
        options.as_ref(),
        finish_topic(config, &form.branch),
    ) {
        (FinishStatus::Planned { facts, plan }, Some(options), Some(topic)) => {
            for section in option_sections(form, repo, config, facts, options, topic, cx) {
                dialog = dialog.section(section);
            }
            dialog = dialog.divider(theme).section(fetch);
            match plan {
                Ok(_) if paused => {
                    dialog = dialog.section(note(
                        theme,
                        theme.colors.status.danger.foreground,
                        COMMAND_PAUSED,
                    ));
                }
                Ok(plan) => {
                    dialog = dialog.section(steps_section(
                        "git_flow_finish_steps",
                        Steps::Plan(plan),
                        theme,
                    ));
                }
                Err(blockers) => {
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
            dialog = dialog.section(fetch);
            for blocker in blockers {
                dialog = dialog.section(blocker_row(blocker, repo, theme, cx));
            }
        }
        (FinishStatus::Unreadable(message), _, _) => {
            dialog = dialog.section(fetch).section(note(
                theme,
                theme.colors.status.danger.foreground,
                (*message).to_owned(),
            ));
        }
        _ => {
            dialog = dialog.section(fetch).section(steps_section(
                "git_flow_finish_steps",
                Steps::Note(CHECKING),
                theme,
            ));
        }
    }
    dialog.scrollable_body(theme, form.scroll.clone()).render(
        theme,
        dialog_cancel_button(
            "git_flow_finish_cancel",
            "git_flow_finish_cancel_hint",
            theme,
            cx,
        ),
        components::Button::new("git_flow_finish_submit", review.label("Finish"))
            .focus_handle(form.submit_focus.clone())
            .separated_end_slot(hotkey_hint(theme, "git_flow_finish_submit_hint", "Enter"))
            .style(components::ButtonStyle::Filled)
            .disabled_reason(review.disabled_reason())
            .on_click(theme, cx, |this, _e, window, cx| {
                this.submit_git_flow_finish(window, cx);
            }),
        cx,
    )
}
